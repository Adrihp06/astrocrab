//! Each exposure: when it was taken (UTC, the middle of the exposure), where it looked, and what is in it.
use crate::detect::{self, Frame as Pixels, Settings};
use crate::fits;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use crabfits::Header;
use std::collections::HashMap;
use std::path::Path;

/// When an exposure was taken, and where the time comes from.
#[derive(Debug, Clone)]
pub struct Time {
    /// The middle of the exposure
    pub utc: DateTime<Utc>,
    /// The keyword, or the file that supplied it
    pub source: &'static str,
    /// Given by the user, not read from the file
    pub supplied: bool,
    pub exposure_s: Option<f64>,
    /// How the middle of the exposure was got
    pub how: String,
}

/// What a source of an exposure is, once the other exposures have been looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Free,
    /// Fixed in the sky
    Static,
    /// Fixed on the sensor
    Defect(&'static str),
    Track(usize),
}

#[derive(Debug, Clone)]
pub struct Det {
    pub frame: usize,
    /// Pixel of the file, as in FITS: the centre of the first one is (1, 1)
    pub x: f64,
    pub y: f64,
    pub error_arcsec: f64,
    pub ra: f64,
    pub dec: f64,
    /// East and north on the tangent plane of the whole set, in arcseconds
    pub xi: f64,
    pub eta: f64,
    pub snr: f64,
    pub flux: f64,
    pub fwhm_px: f64,
    pub ellipticity: f64,
    pub angle: f64,
    pub flags: Vec<&'static str>,
    pub fate: Fate,
}

pub struct Exposure {
    pub index: usize,
    pub file: String,
    pub sha256: String,
    pub image: fits::Image,
    pub time: Option<Time>,
    /// Why the exposure has no time, if so
    pub time_problem: Option<String>,
    /// Arcseconds per pixel at the middle
    pub scale: f64,
    pub centre: (f64, f64),
    pub noise: f32,
    pub sky_level: f32,
    pub fwhm_px: f64,
    pub saturation: Option<f32>,
    pub dets: Vec<Det>,
    pub notes: Vec<String>,
    /// Seconds after the first dated exposure
    pub t: f64,
}

impl Exposure {
    /// Does the sky position fall on the pixels of this exposure (with a margin in pixels)?
    pub fn covers(&self, ra: f64, dec: f64, margin: f64) -> bool {
        self.image.sky().to_pixel(ra, dec).is_some_and(|(x, y)| {
            x >= 0.5 + margin
                && y >= 0.5 + margin
                && x <= self.image.width + 0.5 - margin
                && y <= self.image.height + 0.5 - margin
        })
    }
}

/// Times that the user gives, because the files do not have them or to simulate a sequence.
#[derive(Debug, Default)]
pub struct Supplied(HashMap<String, (DateTime<Utc>, Option<f64>)>);

fn parse_utc(s: &str) -> Result<DateTime<Utc>, String> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.with_timezone(&Utc));
    }
    let bare = s.trim_end_matches('Z');
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(bare, f) {
            return Ok(t.and_utc());
        }
    }
    Err(format!("{s:?} is not a UTC date and time like 2026-12-26T01:02:03Z"))
}

pub fn parse_date(s: &str) -> Result<DateTime<Utc>, String> {
    parse_utc(s)
}

impl Supplied {
    /// A CSV with the columns `file`, `utc` and, if wanted, `exposure_s`. `utc` is the middle of the exposure.
    pub fn read(path: &Path) -> Result<Self, String> {
        let name = path.display();
        let mut r = csv::ReaderBuilder::new()
            .comment(Some(b'#'))
            .trim(csv::Trim::All)
            .from_path(path)
            .map_err(|e| format!("--times {name}: {e}"))?;
        let head = r.headers().map_err(|e| format!("--times {name}: {e}"))?.clone();
        let col = |n: &str| head.iter().position(|h| h.eq_ignore_ascii_case(n));
        let (file, utc) = (col("file").ok_or(format!("--times {name}: no column named file"))?, col("utc"));
        let utc = utc.ok_or(format!("--times {name}: no column named utc"))?;
        let exp = col("exposure_s");
        let mut out = HashMap::new();
        for (n, row) in r.records().enumerate() {
            let row = row.map_err(|e| format!("--times {name}: row {}: {e}", n + 1))?;
            let t = parse_utc(&row[utc]).map_err(|e| format!("--times {name}: row {}: {e}", n + 1))?;
            let e = match exp.and_then(|c| row.get(c)).filter(|s| !s.is_empty()) {
                None => None,
                Some(s) => Some(
                    s.parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && (0.0..=86_400.0).contains(v))
                        .ok_or(format!("--times {name}: row {}: exposure_s {s:?} is not a number of seconds", n + 1))?,
                ),
            };
            if out.insert(row[file].to_string(), (t, e)).is_some() {
                return Err(format!("--times {name}: {} appears twice", &row[file]));
            }
        }
        Ok(Self(out))
    }

    /// The row of a file: by the name as it was typed, or by its file name alone.
    fn of(&self, typed: &str) -> Option<&(DateTime<Utc>, Option<f64>)> {
        let base = Path::new(typed).file_name().map(|b| b.to_string_lossy().into_owned());
        self.0.get(typed).or_else(|| base.and_then(|b| self.0.get(&b)))
    }

    /// The names in the file that no input answers to: a typo there would silently leave an exposure without a date.
    pub fn unused(&self, typed: &[String]) -> Vec<String> {
        let mut v: Vec<String> = self
            .0
            .keys()
            .filter(|k| {
                !typed.iter().any(|t| t == *k || Path::new(t).file_name().is_some_and(|b| b.to_string_lossy() == **k))
            })
            .cloned()
            .collect();
        v.sort();
        v
    }
}

fn exposure_of(h: &Header) -> Option<f64> {
    h.float("EXPTIME").ok().flatten().or(h.float("EXPOSURE").ok().flatten()).filter(|e| e.is_finite() && *e >= 0.0)
}

fn mjd(days: f64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(((days - 40587.0) * 86_400_000.0).round() as i64)
}

/// Some archives label the midpoint in the comment, not in the keyword.
/// A word such as "midnight" is not a statement about the exposure.
fn archive_time(h: &Header, exposure_s: Option<f64>) -> Result<Time, String> {
    if let Some(scale) = h.text("TIMESYS")
        && !scale.trim().eq_ignore_ascii_case("UTC")
    {
        return Err(format!("TIMESYS = {scale:?} cannot be used as UTC for MJD_OBS or DATE_OBS"));
    }
    let mut chosen: Option<Time> = None;
    for key in ["MJD_OBS", "DATE_OBS"] {
        let Some(card) = h.cards().find(|c| c.key == key && c.valued) else { continue };
        let t = if key == "MJD_OBS" {
            h.float(key).ok().flatten().filter(|d| d.is_finite() && *d > 0.0).and_then(mjd)
        } else {
            h.text(key).and_then(|t| parse_utc(&t).ok())
        }
        .ok_or_else(|| format!("{key} cannot be read as a UTC date and time"))?;
        let comment = card.rest.split_once('/').map_or("", |(_, text)| text);
        let middle = comment
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|s| matches!(s.to_ascii_lowercase().as_str(), "mid" | "midpoint" | "midtime" | "middle"));
        let (utc, how) = if middle {
            (t, format!("{key} says it is the middle of the exposure"))
        } else if let Some(seconds) = exposure_s {
            let half = TimeDelta::milliseconds((seconds.min(86_400.0) * 500.0) as i64);
            let utc = t.checked_add_signed(half).ok_or_else(|| format!("{key} outside the range of dates"))?;
            (utc, format!("{key} assumed to be the start, plus half the exposure time"))
        } else {
            (t, format!("{key} assumed to be the start. Without EXPTIME the middle is unknown"))
        };
        if let Some(first) = &mut chosen {
            if (first.utc - utc).abs() > TimeDelta::seconds(1) {
                return Err(
                    "MJD_OBS and DATE_OBS disagree by more than one second after accounting for the exposure".into()
                );
            }
            first.how.push_str(". DATE_OBS agrees within one second");
        } else {
            chosen = Some(Time { utc, source: key, supplied: false, exposure_s, how });
        }
    }
    chosen.ok_or_else(|| "neither MJD_OBS nor DATE_OBS has a value".to_string())
}

/// The date of the exposure from the header, or why there is none. The standard keywords are the start of the exposure;
/// `DATE_OBS` and `MJD_OBS` (with an underscore: WISE writes them) are taken as the middle only when their comment says so.
pub(crate) fn header_time(h: &Header, standard: Option<DateTime<Utc>>) -> Result<Time, String> {
    let exposure_s = exposure_of(h);
    if let (Some(utc), Some(key)) = (standard, fits::date_key(h)) {
        return Ok(Time {
            utc,
            source: key,
            supplied: false,
            exposure_s,
            how: if exposure_s.is_some() {
                "start of the exposure plus half of EXPTIME, as the FITS standard defines the keyword".into()
            } else {
                "the start of the exposure: there is no EXPTIME, so the middle is not known and the time may be off by half the exposure"
                    .into()
            },
        });
    }
    if h.has("MJD_OBS") || h.has("DATE_OBS") {
        return archive_time(h, exposure_s);
    }
    let day_only = h.text("DATE-OBS").is_some_and(|t| !t.contains('T'));
    Err(if day_only {
        "DATE-OBS has a day but no time of day, and no keyword gives it".into()
    } else if h.has("DATE-OBS") || h.has("MJD-OBS") {
        "the date keyword is there but cannot be read as a UTC date".into()
    } else {
        "the file has no date (no DATE-OBS with a time of day, MJD-OBS, DATE_OBS or MJD_OBS)".into()
    })
}

pub struct Load<'a> {
    pub threshold: f32,
    pub min_size: usize,
    pub threads: usize,
    pub part: Option<usize>,
    pub supplied: Option<&'a Supplied>,
    /// The pixels of the last exposure, kept for the next one of the same size (see `detect::read_open`).
    pub spare: std::cell::Cell<Vec<f32>>,
}

/// Reads one exposure and finds its sources. Errors are about the file; a missing date is not an error here.
pub fn load(path: &str, index: usize, o: &Load) -> Result<Exposure, String> {
    load_slice(path, index, o, 1, |_, _| (), false).map(|(e, ())| e)
}

/// Analyse the unmodified physical pixels before background subtraction changes them.
/// Only callers whose downstream products understand a slice may choose another HDU.
pub(crate) fn load_slice<T>(
    path: &str,
    index: usize,
    o: &Load,
    plane: usize,
    inspect: impl FnOnce(crate::aperture::Raster<'_>, &fits::Image) -> T,
    select_hdu: bool,
) -> Result<(Exposure, T), String> {
    let (file, image) = fits::open_at(path, if select_hdu { o.part } else { None }, plane)?;
    fits::require_science(&image.header, path)?;
    let image = match o.part {
        Some(p) if p != image.part => {
            return Err(format!("{path}: --part {p} is not the part that holds the sky; it is {}", image.part));
        }
        _ => image,
    };
    let h = &image.header;
    let ctype = h.text("CTYPE1").unwrap_or_default();
    if !ctype.trim().to_uppercase().starts_with("RA--") {
        return Err(format!(
            "{path}: the first axis is {:?}, not a right ascension: only equatorial WCS is used",
            ctype.trim()
        ));
    }
    let frame = detect::read_plane(file, Some(image.part), plane, o.threads, o.spare.take())
        .map_err(|e| format!("{path}: {e}"))?;
    let mut notes = frame.notes.clone();
    let mut pixels = frame.pixels;
    let saturation = frame.units.saturation;
    let extra = inspect(
        crate::aperture::Raster {
            pixels: &pixels,
            width: frame.width,
            height: frame.height,
            gain: frame.units.gain,
            saturation,
        },
        &image,
    );
    let mut p =
        Pixels { width: frame.width, height: frame.height, pixels: &mut pixels, gain: frame.units.gain, saturation };
    let s = Settings { threshold: o.threshold, pixels: o.min_size, fwhm: None, threads: o.threads };
    let found = detect::detect(&mut p, &s).map_err(|e| format!("{path}: no sources could be measured: {e}"))?;
    // The next exposure of the same size reads into these same pixels.
    o.spare.set(pixels);
    let (cx, cy) = ((image.width + 1.0) / 2.0, (image.height + 1.0) / 2.0);
    let scale = crate::identify::scale(image.sky(), cx, cy);
    let centre = image.sky().to_sky(cx, cy);
    let (time, time_problem) = match o.supplied.and_then(|s| s.of(path)) {
        Some((t, e)) => {
            let exposure_s = e.or_else(|| exposure_of(h));
            (
                Some(Time {
                    utc: *t,
                    source: "--times",
                    supplied: true,
                    exposure_s,
                    how: "given by the user as the middle of the exposure, not read from the file".into(),
                }),
                None,
            )
        }
        None => match header_time(h, image.date) {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(e)),
        },
    };
    // The WCS reader already refuses anything but ICRS or J2000; this only records what the header says
    if let Some(r) = h.text("RADESYS").map(|r| r.trim().to_uppercase()).filter(|r| r == "FK5") {
        notes.push(format!("RADESYS = {r}: positions are used as ICRS (the difference is below 0.1 arcsec)"));
    }
    let dets = found
        .sources
        .iter()
        .filter(|s| s.x.is_finite() && s.y.is_finite())
        .map(|s| {
            let (ra, dec) = image.sky().to_sky(s.x, s.y);
            Det {
                frame: index,
                x: s.x,
                y: s.y,
                error_arcsec: s.error * scale,
                ra,
                dec,
                xi: 0.0,
                eta: 0.0,
                snr: s.snr,
                flux: s.flux,
                fwhm_px: s.fwhm,
                ellipticity: s.ellipticity,
                angle: s.angle,
                flags: s.flags.words().collect(),
                fate: Fate::Free,
            }
        })
        .collect();
    Ok((
        Exposure {
            index,
            file: path.to_string(),
            sha256: crate::identify::sha256(path)?,
            image,
            time,
            time_problem,
            scale,
            centre,
            noise: found.noise,
            sky_level: found.sky,
            fwhm_px: found.fwhm,
            saturation,
            dets,
            notes,
            t: 0.0,
        },
        extra,
    ))
}
