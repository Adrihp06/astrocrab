//! Metadata for signed native-grid aperture measurements. A magnitude needs a
//! defensible zero point for the integrated flux, independent of display stretch.
use super::depth::{self, Reading};
use crate::{aperture::Raster, detect, fits::Image, moving::frames, observations};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct Calibration {
    pub band: Option<String>,
    pub unit: String,
    pub zero_point: Option<f64>,
    pub zero_source: Option<&'static str>,
    pub system: Option<String>,
    pub instrument: Option<String>,
    pub gain: Option<f64>,
    pub saturation: Option<f32>,
    pub note: Option<&'static str>,
}
impl Calibration {
    pub fn from_header(h: &crabfits::Header, survey: Option<(&str, &str)>) -> Self {
        let read = |k: &str| {
            h.text(k)
                .map(|s| crate::model::clean(s.trim()))
                .filter(|s| !matches!(s.to_ascii_uppercase().as_str(), "" | "UNKNOWN" | "NONE" | "N/A" | "NULL" | "?"))
        };
        let unit = read("BUNIT").unwrap_or_else(|| "native".into());
        let id = unit.to_lowercase().replace(' ', "");
        let u = detect::units(h).ok();
        let mut zero = u.as_ref().and_then(|u| u.zero).filter(|(z, _)| z.is_finite());
        let band = survey
            .map(|(_, b)| b.to_string())
            .or_else(|| read("FILTER"))
            .or_else(|| read("BAND"))
            .or_else(|| read("BANDS").filter(|s| s.len() == 1));
        let instrument = survey.map(|(s, _)| s.to_string()).or_else(|| read("INSTRUME"));
        let sys = |k| read(k).map(|s| s.to_ascii_uppercase());
        let mut system = sys("MAGSYS").or_else(|| sys("MAGTYPE"));
        let mut note = None;
        let nano = matches!(id.as_str(), "nanomaggy" | "nanomaggies" | "nanomaggy/pixel" | "nanomaggies/pixel");
        let is_hips = survey.is_some_and(|(s, _)| s.starts_with("Pan-STARRS"));
        if is_hips || (survey.is_some() && (h.has("BSOFTEN") || h.has("BOFFSET"))) {
            note = Some("Survey calibration unverified");
        } else if h.has("BSOFTEN") != h.has("BOFFSET")
            || (h.has("BSOFTEN") && u.as_ref().is_none_or(|u| u.arcsine.is_none()))
        {
            note = Some("Pixel encoding unverified");
        } else if sys("MAGSYS").zip(sys("MAGTYPE")).is_some_and(|(x, y)| x != y) {
            note = Some("Conflicting magnitude systems");
        } else if nano
            && (system.as_deref().is_some_and(|s| s != "AB")
                || ["MAGZP", "MAGZERO"].iter().any(|k| h.has(k) && h.float(k).ok().flatten() != Some(22.5)))
        {
            note = Some("Conflicting nanomaggy calibration");
        } else if nano {
            system = Some("AB".into());
        } else if id.contains("nanomagg")
            || id.contains("/sr")
            || id.contains("/beam")
            || id.contains("arcsec")
            || id.contains("jy")
            || id.contains("/s")
            || id.contains("s-1")
            || id.contains("s^-1")
            || id.contains("mag")
        {
            note = Some("Integrated calibration unverified");
        } else if h.has("MAGZP") && h.has("MAGZERO") && h.float("MAGZP").ok() != h.float("MAGZERO").ok() {
            note = Some("Conflicting zero points");
        }
        if note.is_some() {
            zero = None;
        }
        let gain = u.as_ref().and_then(|u| u.gain).filter(|g| g.is_finite() && note.is_none() && survey.is_none());
        let saturation = u.and_then(|u| u.saturation);
        Self {
            band,
            unit,
            zero_point: zero.map(|v| v.0),
            zero_source: zero.map(|v| v.1),
            system,
            instrument,
            gain,
            saturation,
            note,
        }
    }
    pub fn raster<'a>(&self, pixels: &'a [f32], width: usize, height: usize) -> Raster<'a> {
        Raster { pixels, width, height, gain: self.gain, saturation: self.saturation }
    }
}

pub(super) struct Epoch {
    provenance: observations::Provenance,
    time: Option<frames::Time>,
}

impl Epoch {
    pub fn new(im: &Image, r: Raster<'_>, fingerprint: &str) -> Self {
        Self {
            provenance: observations::provenance(r, im, fingerprint.into()),
            time: frames::header_time(&im.header, im.date).ok(),
        }
    }
    pub fn related(&self, b: &Self) -> bool {
        let (p, q) = (&self.provenance, &b.provenance);
        p.exposure_ids.iter().any(|id| q.exposure_ids.contains(id))
            || observations::shared_noise(p, q)
            || self.time.as_ref().zip(b.time.as_ref()).is_some_and(|(x, y)| observations::overlap(x, y))
    }
    pub fn problem(&self, b: &Self) -> Option<&'static str> {
        let (p, q) = (&self.provenance, &b.provenance);
        if !p.excluded.is_empty() || !q.excluded.is_empty() {
            return Some("Combined image or unsupported clock");
        }
        if p.exposure_ids.iter().any(|id| q.exposure_ids.contains(id)) {
            return Some("Shared exposure ID");
        }
        if observations::shared_noise(p, q) {
            return Some("Possible shared noise");
        }
        let (Some(a), Some(b)) = (&self.time, &b.time) else { return Some("Epoch not verified") };
        if [a, b].iter().any(|t| !t.exposure_s.is_some_and(|s| s > 0. && s <= 86400.)) {
            return Some("Exposure length unknown");
        }
        observations::overlap(a, b).then_some("Overlapping times")
    }
}

pub(super) struct Primary {
    pub calibration: Calibration,
    pub readings: Vec<Option<Reading>>,
    pub epoch: Epoch,
    pub fwhm_px: Option<f64>,
    pub flagged: Vec<bool>,
}
impl Primary {
    pub fn new(
        data: &serde_json::Value,
        im: &Image,
        pixels: &[f32],
        positions: &[Option<(f64, f64)>],
        fingerprint: &str,
    ) -> Self {
        let calibration = Calibration::from_header(&im.header, None);
        let r = calibration.raster(pixels, im.width as usize, im.height as usize);
        let epoch = Epoch::new(im, r, fingerprint);
        let padding = data["detector_padding"].as_f64().map(|n| n as f32);
        let margins: detect::Margins = serde_json::from_value(data["detector_margins"].clone()).unwrap_or_default();
        let mut peaks: Vec<_> = positions.iter().enumerate().filter_map(|(i, p)| Some((i, (*p)?))).collect();
        peaks.sort_unstable_by(|a, b| a.1.1.total_cmp(&b.1.1));
        let readings = positions
            .iter()
            .enumerate()
            .map(|(i, pos)| {
                let (x, y) = (*pos)?;
                let scale = im.sky().arcsec_per_pixel(x, y);
                let mut value =
                    depth::measure(r, (x, y), scale, 3. * scale, (padding, margins), calibration.zero_point)?;
                let outer = crate::aperture::annulus(3.).1;
                let lo = peaks.partition_point(|(_, p)| p.1 < y - outer);
                if peaks[lo..]
                    .iter()
                    .take_while(|(_, p)| p.1 <= y + outer)
                    .any(|(j, p)| *j != i && (p.0 - x).hypot(p.1 - y) <= outer)
                {
                    value.invalidate("nearby_source");
                }
                Some(value)
            })
            .collect();
        let field = &data["field"];
        let width = data["detector_psf"].as_f64().filter(|v| *v > 0.);
        let held: std::collections::HashSet<_> = field["detections"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["discovery"]["state"] == "hold")
            .filter_map(|d| d["id"].as_u64())
            .collect();
        let flagged = positions
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let m = &data["marks"][i];
                let f = &m["measured"];
                m["field_id"].as_u64().is_some_and(|id| held.contains(&id))
                    || m["flags"].as_array().is_some_and(|v| !v.is_empty())
                    || f["flags"].as_array().is_some_and(|v| !v.is_empty())
                    || f["fwhm_pixels"]
                        .as_f64()
                        .is_none_or(|v| v < 1.5 || width.is_some_and(|w| !(0.5 * w..=2. * w).contains(&v)))
                    || f["ellipticity"].as_f64().is_some_and(|v| v > 0.4)
            })
            .collect();
        Self { calibration, epoch, readings, flagged, fwhm_px: width }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_rules_never_infer_magnitude_from_a_survey_name() {
        let f = crabfits::open("tests/samples/legacy_cutout.fits").unwrap();
        let h = &f.parts()[0].header;
        let c = Calibration::from_header(h, Some(("Legacy Surveys DR10", "r")));
        assert_eq!(c.band.as_deref(), Some("r"));
        assert!(c.zero_point.is_none());
        assert!(Calibration::from_header(h, Some(("Pan-STARRS DR1", "r"))).note.is_some());
    }
}
