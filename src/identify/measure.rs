//! The source near a pixel, found and measured by the code of `astrocrab detect` on the part of the image around it.
use crate::detect::{Frame, Settings, Source, detect, from_arcsine, units};
use crate::fits;
use crate::geo::Position;
use serde_json::{Value, json};

/// Half the side of the window that is measured, in pixels. Smaller images are measured whole, and then the numbers
/// are exactly those of `detect`.
const HALF: usize = 256;
/// Detections around the pixel that are listed
const NEIGHBOURS: f64 = 30.0;
const LISTED: usize = 10;

/// The one source that the position of the question comes from.
pub struct Chosen {
    pub position: Position,
    error_pixels: f64,
    fwhm: f64,
    doubtful: bool,
}

impl Chosen {
    /// 1 sigma in the sky: the measured one and that of the WCS together. A source that is cut, blended, saturated
    /// or extended has a centre that depends on the method, and half its width is added.
    pub fn error_arcsec(&self, spp: f64, wcs: f64) -> f64 {
        let measured = self.error_pixels * spp;
        let method = if self.doubtful { 0.5 * self.fwhm * spp } else { 0.0 };
        (measured.powi(2) + method.powi(2) + wcs.powi(2)).sqrt()
    }
}

pub struct Measured {
    pub json: Value,
    pub source: Option<Chosen>,
}

/// A number with `n` significant digits.
fn sig(v: f64, n: i32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let k = 10f64.powi(n - 1 - v.abs().log10().floor() as i32);
    (v * k).round() / k
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

pub fn measure(
    file: &fits::Opened,
    image: &fits::Image,
    x: f64,
    y: f64,
    spp: f64,
    search: f64,
    threads: usize,
) -> Result<Measured, String> {
    let data = file.image(image.part).map_err(|e| e.to_string())?;
    let shape = data.shape().to_vec();
    let [_, _, planes @ ..] = shape.as_slice() else { return Err("the part is not an image".into()) };
    let mut stamp = Stamp::at(image, x, y)?;
    let mut ranges = vec![stamp.x0..stamp.x1, stamp.y0..stamp.y1];
    ranges.extend(fits::plane_ranges(planes, image.plane)?);
    stamp.pixels = data.region(&ranges).map_err(|e| e.to_string())?;
    if let Some((offset, soft)) = units(&image.header).map_err(|e| e.to_string())?.arcsine {
        stamp.pixels.iter_mut().for_each(|v| *v = from_arcsine(*v, offset, soft));
    }
    stamp.measure(image, spp, search, threads)
}

/// The bounded, linearised pixel window used by identify. Never re-use a
/// whole-frame source ordinal as the ordinal within this window.
pub(crate) struct Stamp {
    x: f64,
    y: f64,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    pixels: Vec<f32>,
}

impl Stamp {
    fn at(im: &fits::Image, x: f64, y: f64) -> Result<Self, String> {
        if !(0.5..im.width + 0.5).contains(&x) || !(0.5..im.height + 0.5).contains(&y) {
            return Err("The requested pixel is outside the image".into());
        }
        let (xi, yi) = (x.round() as usize - 1, y.round() as usize - 1);
        Ok(Self {
            x,
            y,
            x0: xi.saturating_sub(HALF),
            x1: xi.saturating_add(HALF + 1).min(im.width as usize),
            y0: yi.saturating_sub(HALF),
            y1: yi.saturating_add(HALF + 1).min(im.height as usize),
            pixels: Vec::new(),
        })
    }

    pub(crate) fn from_pixels(im: &fits::Image, x: f64, y: f64, plane: &[f32]) -> Result<Self, String> {
        let mut stamp = Self::at(im, x, y)?;
        let w = im.width as usize;
        if w.checked_mul(im.height as usize) != Some(plane.len()) {
            return Err("The pixel buffer is not the selected plane".into());
        }
        stamp.pixels.reserve((stamp.x1 - stamp.x0) * (stamp.y1 - stamp.y0));
        for j in stamp.y0..stamp.y1 {
            stamp.pixels.extend_from_slice(&plane[j * w + stamp.x0..j * w + stamp.x1]);
        }
        Ok(stamp)
    }

    pub(crate) fn measure(
        self,
        image: &fits::Image,
        spp: f64,
        search: f64,
        threads: usize,
    ) -> Result<Measured, String> {
        let Self { x, y, x0, x1, y0, y1, mut pixels } = self;
        let units = units(&image.header).map_err(|e| e.to_string())?;
        let (w, h) = (x1 - x0, y1 - y0);
        let mut frame =
            Frame { width: w, height: h, pixels: &mut pixels, gain: units.gain, saturation: units.saturation };
        let settings = Settings { threshold: 5.0, pixels: 3, fwhm: None, threads };
        let found = detect(&mut frame, &settings)?;

        let sky = image.sky();
        let describe = |n: usize, s: &Source| {
            let (sx, sy) = (s.x + x0 as f64, s.y + y0 as f64);
            let (ra, dec) = sky.to_sky(sx, sy);
            let mag = units.zero.filter(|_| s.flux > 0.0).map(|(z, _)| z - 2.5 * s.flux.log10());
            let distance = (sx - x).hypot(sy - y);
            json!({
                "name": format!("d{n}"), "x": round(sx, 3), "y": round(sy, 3), "ra": round(ra, 7), "dec": round(dec, 7),
                "error_pixels": round(s.error, 3), "error_arcsec": round(s.error * spp, 4),
                "flux": sig(s.flux, 7), "flux_error": sig(s.flux_error, 4),
                "mag": mag.map(|m| round(m, 4)), "mag_error": mag.map(|_| round(1.085_736 * s.flux_error / s.flux, 4)),
                "snr": round(s.snr, 2), "fwhm_pixels": round(s.fwhm, 2), "ellipticity": round(s.ellipticity, 3),
                "angle": round(s.angle, 1), "flags": s.flags.words().collect::<Vec<_>>(),
                "distance_pixels": round(distance, 3), "distance_arcsec": round(distance * spp, 3),
                "offset_pixels": round(distance, 3), "offset_arcsec": round(distance * spp, 3),
            })
        };
        // The names are those of `detect` only if the whole image was measured: in a window they are counted again.
        let whole = (w, h) == (image.width as usize, image.height as usize);
        let all: Vec<(usize, &Source, Value)> =
            found.sources.iter().enumerate().map(|(n, s)| (n + 1, s, describe(n + 1, s))).collect();
        let near = |d: &Value, r: f64| d["distance_pixels"].as_f64().is_some_and(|d| d <= r);
        let mut candidates: Vec<&(usize, &Source, Value)> = all.iter().filter(|c| near(&c.2, search)).collect();
        candidates.sort_by(|a, b| away(&a.2).total_cmp(&away(&b.2)));
        let mut neighbours: Vec<&(usize, &Source, Value)> =
            all.iter().filter(|c| !near(&c.2, search) && near(&c.2, NEIGHBOURS)).collect();
        neighbours.sort_by(|a, b| away(&a.2).total_cmp(&away(&b.2)));
        neighbours.truncate(LISTED);

        let mut notes = vec![format!(
            "Detection is that of `astrocrab detect` at 5 sigma, on a window of {w} x {h} pixels{}.",
            if whole {
                " (the whole image, so the names and numbers are those of `detect`)"
            } else {
                " around the pixel"
            }
        )];
        if !whole {
            notes.push(
                "The names d1, d2... count the sources of this window, not those of `detect` on the whole image."
                    .into(),
            );
        }
        notes.push(format!(
            "Sky level {:.6}, noise {:.6}; stars are {:.2} pixels wide at half height{}.",
            found.sky,
            found.noise,
            found.fwhm,
            if found.stars == 0 { " (a guess: too few bright stars to measure it)" } else { "" }
        ));
        if units.zero.is_none() {
            notes.push("No zero point in the header, so no magnitudes.".into());
        }
        let mut chosen = None;
        let (status, summary) = match candidates.as_slice() {
            [] => (
                "none",
                format!(
                    "No source of 5 sigma or more within {search} pixels of the pixel. This says that this image shows \
                 nothing there at this depth, not that nothing exists there."
                ),
            ),
            [one] => {
                let s = one.1;
                let flags: Vec<&str> = s.flags.words().collect();
                chosen = Some(Chosen {
                    position: Position::new(
                        one.2["ra"].as_f64().unwrap_or(f64::NAN),
                        one.2["dec"].as_f64().unwrap_or(f64::NAN),
                    )
                    .map_err(|e| format!("the WCS gives no position for the source: {e}"))?,
                    error_pixels: s.error,
                    fwhm: s.fwhm,
                    doubtful: !flags.is_empty(),
                });
                if !flags.is_empty() {
                    notes.push(format!(
                    "The source is flagged ({}): half its width is added to the position error, because its centre depends on the method.",
                    flags.join(", ")
                ));
                }
                (
                    "single",
                    format!(
                        "One source ({}) {:.2} pixels ({:.2}\") from the pixel: S/N {:.1}, width {:.2} pixels.",
                        if whole { one.2["name"].as_str().unwrap_or("") } else { "in this window" },
                        one.2["distance_pixels"].as_f64().unwrap_or(f64::NAN),
                        one.2["distance_arcsec"].as_f64().unwrap_or(f64::NAN),
                        s.snr,
                        s.fwhm
                    ),
                )
            }
            many => {
                notes.push("No source was chosen. The question goes to the services at the pixel itself.".into());
                (
                    "multiple",
                    format!(
                        "{} sources within {search} pixels of the pixel: it is ambiguous, none was chosen.",
                        many.len()
                    ),
                )
            }
        };
        let json = json!({
            "status": status, "summary": summary, "search_radius_pixels": search, "detection_threshold_sigma": 5.0,
            "window": {"x": [x0 + 1, x1], "y": [y0 + 1, y1], "whole_image": whole},
            "source": candidates.first().filter(|_| status == "single").map(|c| c.2.clone()),
            "candidates": candidates.iter().map(|c| c.2.clone()).collect::<Vec<_>>(),
            "neighbours": neighbours.iter().map(|c| c.2.clone()).collect::<Vec<_>>(),
            "background": {"level": found.sky, "noise": found.noise},
            "notes": notes,
        });
        Ok(Measured { json, source: chosen })
    }
}

fn away(v: &Value) -> f64 {
    v["distance_pixels"].as_f64().unwrap_or(f64::MAX)
}
