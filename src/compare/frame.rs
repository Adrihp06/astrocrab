//! One image of the comparison, read, cleaned of what cannot be trusted and measured: sources, sky, noise and the width
//! of its stars.
use crate::detect::{self, Found, Frame as Pixels, Settings};
use crate::fits;
use chrono::{DateTime, Utc};
use crabfits::{Header, Sky};

/// Bits of the mask of an image: why a pixel is not used.
pub mod bit {
    /// The file has no value there (blank, NaN, infinite)
    pub const NO_DATA: u8 = 1;
    /// At or over the saturation level of the header
    pub const SATURATED: u8 = 2;
    /// Around a star that the detector says is saturated or has bad pixels
    pub const STAR_CORE: u8 = 4;
}

pub struct Frame {
    pub role: &'static str,
    /// File name, or the survey and band
    pub name: String,
    pub sha256: Option<String>,
    pub part: Option<usize>,
    pub plane: Option<usize>,
    pub w: usize,
    pub h: usize,
    /// With NaN where the pixel cannot be used
    pub px: Vec<f32>,
    /// Why, by `bit`
    pub mask: Vec<u8>,
    pub sky: Sky,
    pub header: Option<Header>,
    /// Arcseconds per pixel at the middle
    pub scale: f64,
    pub filter: Option<String>,
    pub wave: Option<f64>,
    pub date: Option<DateTime<Utc>>,
    pub date_key: Option<&'static str>,
    pub exposure_s: Option<f64>,
    pub unit: Option<String>,
    pub gain: Option<f64>,
    pub saturation: Option<f32>,
    pub zero: Option<(f64, &'static str)>,
    pub notes: Vec<String>,
    pub found: Found,
    pub counts: Counts,
    /// Survey credit, if the image came from one
    pub credit: Option<String>,
}

/// Mean wavelength in nanometres of the WISE bands (W1 to W4) when the header names one of them.
fn infrared_band(filter: &str) -> Option<f64> {
    match filter.trim().to_uppercase().as_str() {
        "W1" => Some(3368.0),
        "W2" => Some(4618.0),
        "W3" => Some(12082.0),
        "W4" => Some(22194.0),
        _ => None,
    }
}

#[derive(Debug, Default, Clone)]
pub struct Counts {
    pub no_data: usize,
    pub saturated: usize,
    pub star_cores: usize,
}

pub struct Load {
    pub threshold: f32,
    pub min_size: usize,
    pub threads: usize,
    pub part: Option<usize>,
    pub plane: usize,
}

/// WISE and NEOWISE say the band by a number (BAND = 2 is W2).
fn band_number(h: &Header) -> Option<String> {
    let wise =
        ["TELESCOP", "INSTRUME", "ORIGIN"].iter().filter_map(|k| h.text(k)).any(|t| t.to_uppercase().contains("WISE"));
    let band = h.int("BAND").ok().flatten().filter(|b| (1..=4).contains(b))?;
    wise.then(|| format!("W{band}"))
}

fn clean(t: &str) -> String {
    crate::model::clean(t)
}

/// From a file: pixels, the place in the sky and the facts of the header.
/// `before` may change the pixels (the injection of fake sources) before anything is measured.
pub fn from_file(
    role: &'static str,
    path: &str,
    o: &Load,
    before: Option<&dyn Fn(&mut [f32], usize, usize)>,
) -> Result<Frame, String> {
    let (input, image) = fits::open_at(path, o.part, o.plane)?;
    fits::require_science(&image.header, path)?;
    let h = image.header.clone();
    let ctype = h.text("CTYPE1").unwrap_or_default();
    if !ctype.trim().to_uppercase().starts_with("RA--") {
        return Err(format!(
            "{path}: the first axis is {:?}, not a right ascension: only equatorial WCS is used",
            ctype.trim()
        ));
    }
    let mut file = detect::read_plane(input, Some(image.part), image.plane, o.threads, Vec::new())
        .map_err(|e| format!("{path}: {e}"))?;
    if let Some(f) = before {
        f(&mut file.pixels, file.width, file.height);
    }
    let bunit = h.text("BUNIT").map(|u| clean(&u)).filter(|u| !u.is_empty());
    let exposure_s = h.float("EXPTIME").ok().flatten().or(h.float("EXPOSURE").ok().flatten()).filter(|e| *e >= 0.0);
    let name = std::path::Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
    let time = crate::moving::frames::header_time(&h, image.date);
    if let Err(reason) = &time
        && (h.has("MJD_OBS") || h.has("DATE_OBS"))
    {
        file.notes.push(format!("Observation time unavailable. {reason}"));
    }
    let time = time.ok();
    build(
        Built {
            role,
            name: clean(&name),
            sha256: Some(crate::identify::sha256(path)?),
            part: Some(image.part),
            plane: Some(image.plane),
            w: file.width,
            h: file.height,
            px: file.pixels,
            sky: image.sky().clone(),
            header: Some(h.clone()),
            filter: crate::cutout::filter(&h).or_else(|| band_number(&h)),
            wave: None,
            date: time.as_ref().map(|t| t.utc),
            date_key: time.map(|t| t.source),
            exposure_s,
            unit: bunit,
            gain: file.units.gain,
            saturation: file.units.saturation,
            zero: file.units.zero,
            notes: file.notes,
            credit: None,
        },
        o,
    )
}

pub struct Built {
    pub role: &'static str,
    pub name: String,
    pub sha256: Option<String>,
    pub part: Option<usize>,
    pub plane: Option<usize>,
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
    pub sky: Sky,
    pub header: Option<Header>,
    pub filter: Option<String>,
    pub wave: Option<f64>,
    pub date: Option<DateTime<Utc>>,
    pub date_key: Option<&'static str>,
    pub exposure_s: Option<f64>,
    pub unit: Option<String>,
    pub gain: Option<f64>,
    pub saturation: Option<f32>,
    pub zero: Option<(f64, &'static str)>,
    pub notes: Vec<String>,
    pub credit: Option<String>,
}

/// Measures an image that is already in memory.
pub fn build(b: Built, o: &Load) -> Result<Frame, String> {
    let Built {
        role,
        name,
        sha256,
        part,
        plane,
        w,
        h,
        mut px,
        sky,
        header,
        filter,
        date,
        date_key,
        exposure_s,
        unit,
        gain,
        saturation,
        zero,
        mut notes,
        credit,
        ..
    } = b;
    let wave = b
        .wave
        .or_else(|| filter.as_deref().and_then(|f| crate::cutout::survey::wavelength(f).or_else(|| infrared_band(f))));
    for v in &mut px {
        if !v.is_finite() {
            *v = f32::NAN;
        }
    }
    let finite = px.iter().filter(|v| v.is_finite()).count();
    if finite < 400 {
        return Err(format!("{name}: fewer than 400 pixels have data"));
    }
    // The detector sees what the file says, with the saturation level only to mark stars.
    let mut frame = Pixels { width: w, height: h, pixels: &mut px, gain, saturation };
    let s = Settings { threshold: o.threshold, pixels: o.min_size, fwhm: None, threads: o.threads };
    let found =
        detect::detect_preserving(&mut frame, &s).map_err(|e| format!("{name}: no sources could be measured: {e}"))?;
    let mut mask = vec![0u8; w * h];
    let mut counts = Counts::default();
    for (i, v) in px.iter_mut().enumerate() {
        if v.is_nan() {
            mask[i] |= bit::NO_DATA;
            counts.no_data += 1;
        } else if saturation.is_some_and(|m| *v >= m) {
            mask[i] |= bit::SATURATED;
            *v = f32::NAN;
            counts.saturated += 1;
        }
    }
    // Saturation spreads: the pixels around a saturated one are not trustworthy (bleeding, non-linearity).
    if counts.saturated > 0 {
        let seed: Vec<usize> = (0..w * h).filter(|i| mask[*i] & bit::SATURATED != 0).collect();
        for i in seed {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for dy in -2..=2i64 {
                for dx in -2..=2i64 {
                    let (a, c) = (x + dx, y + dy);
                    if a >= 0 && c >= 0 && (a as usize) < w && (c as usize) < h {
                        let j = c as usize * w + a as usize;
                        if mask[j] & (bit::NO_DATA | bit::SATURATED) == 0 {
                            mask[j] |= bit::STAR_CORE;
                        }
                    }
                }
            }
        }
    }
    // Stars that the detector calls saturated, and those with bad pixels, have a core that is not to be subtracted.
    let fwhm = found.fwhm.max(1.5);
    for s in found.sources.iter().filter(|s| s.flags.saturated && s.snr > 20.0) {
        let r = (1.5 * fwhm).ceil() as i64;
        let (cx, cy) = (s.x.round() as i64 - 1, s.y.round() as i64 - 1);
        for dy in -r..=r {
            for dx in -r..=r {
                let (a, c) = (cx + dx, cy + dy);
                if a >= 0 && c >= 0 && (a as usize) < w && (c as usize) < h && dx * dx + dy * dy <= r * r {
                    mask[c as usize * w + a as usize] |= bit::STAR_CORE;
                }
            }
        }
    }
    for (v, m) in px.iter_mut().zip(&mask) {
        if m & bit::STAR_CORE != 0 {
            *v = f32::NAN;
        }
    }
    counts.star_cores = mask.iter().filter(|m| **m & bit::STAR_CORE != 0).count();
    if saturation.is_none() {
        notes.push(
            "no saturation level in the header: only stars that the detector sees as saturated are masked".into(),
        );
    }
    let scale = crate::identify::scale(&sky, (w as f64 + 1.0) / 2.0, (h as f64 + 1.0) / 2.0);
    Ok(Frame {
        role,
        name,
        sha256,
        part,
        plane,
        w,
        h,
        px,
        mask,
        sky,
        header,
        scale,
        filter,
        wave,
        date,
        date_key,
        exposure_s,
        unit,
        gain,
        saturation,
        zero,
        notes,
        found,
        counts,
        credit,
    })
}
