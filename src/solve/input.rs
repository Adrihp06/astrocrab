use super::{
    Options,
    geometry::P,
    storage::{Samples, Source},
};
use crate::{
    annotate, detect, fits,
    geo::{Position, julian_epoch},
};
use crabfits::{Header, Sky};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub(super) fn digest(path: &Path) -> Result<String, String> {
    crate::identify::sha256(path.to_str().ok_or("Input paths must be UTF-8")?)
}

// Hash the very descriptor used for the headers and samples. A path
// replacement between open and hashing must not identify different pixels.
pub(crate) fn file_digest(mut file: &File) -> Result<String, String> {
    use aws_lc_rs::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) struct Image {
    pub samples: Samples,
    pub header: Header,
    pub own: Header,
    pub stars: Vec<detect::Source>,
    pub half: P,
    pub centre: P,
    pub epoch: Option<f64>,
    pub info: Value,
    pub wcs: Result<Sky, String>,
}

fn error(e: crabfits::Error) -> String {
    e.to_string()
}

/// A single missing pixel in a PSF wing can invalidate photometry without
/// spoiling the centroid. Require a *complete* core and confirm the detector
/// position there with a second, background- and amplitude-free PSF check.
/// Do not interpolate a sample or clear the source's original flags.
fn complete_core(s: &detect::Source, frame: &detect::Frame, fwhm: f64, padding: Option<f32>) -> bool {
    let sigma = s.fwhm.max(fwhm) / 2.354820045;
    // At least two pixels in radius, or two Gaussian sigmas (~86% of flux).
    // Only attempt this test for well-sampled, reasonably compact profiles.
    if !(0.8..=4.).contains(&sigma) {
        return false;
    }
    let (x, y) = (s.x - 1., s.y - 1.);
    let core = (2. * sigma).max(2.);
    let edge = 4. * sigma;
    if x < edge || y < edge || x + edge >= frame.width as f64 || y + edge >= frame.height as f64 {
        return false;
    }
    let mut samples = Vec::new();
    let mut total = 0;
    let mut holes = Vec::new();
    for j in (y - edge).ceil() as usize..=(y + edge) as usize {
        for i in (x - edge).ceil() as usize..=(x + edge) as usize {
            let (dx, dy) = (i as f64 - x, j as f64 - y);
            let d2 = dx * dx + dy * dy;
            if d2 > edge * edge {
                continue;
            }
            total += 1;
            let v = frame.pixels[j * frame.width + i];
            if frame.saturation.is_some_and(|limit| v >= limit) {
                return false;
            }
            if !v.is_finite() || Some(v) == padding {
                if d2 <= core * core {
                    return false;
                }
                holes.push((i, j));
            } else if d2 <= core * core {
                samples.push((dx, dy, f64::from(v)));
            }
        }
    }
    // Reject masks covering more than 15% of the stamp or connected
    // clusters of at least three invalid pixels (including diagonals).
    if samples.len() < 9
        || holes.len() * 20 > 3 * total
        || holes
            .iter()
            .any(|&(i, j)| holes.iter().filter(|&&(u, v)| i.abs_diff(u) <= 1 && j.abs_diff(v) <= 1).count() >= 3)
    {
        return false;
    }
    // For a positive PSF, maximizing the correlation is equivalent to
    // minimizing squared error after fitting a constant sky and amplitude.
    let n = samples.len() as f64;
    let mean = samples.iter().map(|v| v.2).sum::<f64>() / n;
    let variance = samples.iter().map(|v| (v.2 - mean).powi(2)).sum::<f64>();
    let corr = |a: f64, b: f64| {
        let (mut sum, mut sq, mut cov) = (0., 0., 0.);
        for &(dx, dy, v) in &samples {
            let g = (-((dx - a).powi(2) + (dy - b).powi(2)) / (2. * sigma * sigma)).exp();
            sum += g;
            sq += g * g;
            cov += g * (v - mean);
        }
        cov / (variance * (sq - sum * sum / n)).sqrt()
    };
    let centre = corr(0., 0.);
    centre >= 0.9
        && (0..8).all(|i| {
            let (sin, cos) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
            centre > corr(0.4 * cos, 0.4 * sin)
        })
}

fn compact(s: &detect::Source, frame: &detect::Frame, fwhm: f64, padding: Option<f32>) -> bool {
    detect::Flags { bad: false, ..s.flags } == detect::Flags::default()
        && s.ellipticity <= 0.4
        && s.snr >= 6.
        && s.flux.is_finite()
        && s.flux > 0.
        && s.fwhm >= 1.
        && s.x.is_finite()
        && s.y.is_finite()
        && (!s.flags.bad || complete_core(s, frame, fwhm, padding))
}

pub(super) fn image(
    path: &str,
    part: Option<usize>,
    plane: usize,
    threads: usize,
    science: bool,
) -> Result<Image, String> {
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("{path}: expected a regular FITS file"));
    }
    let hash = file_digest(&file)?;
    let source = Source::new(file).map_err(|e| format!("{path}: {e}"))?;
    let reader = source.reader().map_err(|e| format!("{path}: {e}"))?;
    // Select on the declared axes, independently of codec support. An
    // unreadable science HDU must not quietly select the next image or mask.
    let part = part
        .or_else(|| {
            reader.parts().iter().position(|hdu| {
                let h = &hdu.header;
                let axes = if h.is_true("ZIMAGE") { "ZNAXIS" } else { "NAXIS" };
                hdu.content() == crabfits::Content::Image && !matches!(h.int(axes), Ok(Some(0 | 1)))
            })
        })
        .ok_or("No image with two spatial axes")?;
    let im = reader.image(part).map_err(|e| match e {
        crabfits::Error::Unsupported(_) => format!("HDU {part}: {e}. Use the original exposure or export a separate decoded FITS plane. Previous losses cannot be undone"),
        _ => error(e),
    })?;
    let gzip = source.gzip();
    let samples = Samples::new(source, &reader, part, plane, science)?;
    let (w, h) = (im.shape()[0], im.shape()[1]);
    let own = reader.parts()[part].header.clone();
    let storage = json!({"gzip":gzip, "tiles":im.is_compressed().then(|| own.text("ZCMPTYPE")).flatten(),
        "bitpix":samples.bitpix, "exact_export":im.supports_stored_bytes()});
    // Limit simultaneous full tile workspaces independently of the detector.
    let read_threads = if im.is_compressed() { threads.min(2) } else { threads };
    for i in [0, part].into_iter().take(if part == 0 { 1 } else { 2 }) {
        let c = reader.check(i).map_err(error)?;
        if c.data == Some(false) || c.whole == Some(false) {
            return Err(format!("{path}: failed FITS checksum in part {i}"));
        }
    }
    let mut image = detect::read_plane(reader, Some(part), plane, read_threads, vec![])?;
    fits::require_science(&image.header, path)?;
    let epoch = fits::date(&image.header).map_err(error)?.map(julian_epoch).filter(|y| (1500.0..=2500.0).contains(y));
    let mut frame = detect::Frame {
        width: w,
        height: h,
        pixels: &mut image.pixels,
        gain: image.units.gain,
        saturation: image.units.saturation,
    };
    let found =
        detect::detect_preserving(&mut frame, &detect::Settings { threshold: 6., pixels: 3, fwhm: None, threads })?;
    let detected = found.sources.len();
    let mut stars: Vec<_> =
        found.sources.into_iter().filter(|s| compact(s, &frame, found.fwhm, found.padding)).collect();
    stars.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    let half = [w as f64 / 2., h as f64 / 2.];
    let centre = super::geometry::add(half, [0.5; 2]);
    let checked_cores = stars.iter().filter(|s| s.flags.bad).count();
    let info = json!({"file":path,"sha256":hash,"storage":storage,"part":part,"plane":plane,"width":w,"height":h,
        "checked_cores":checked_cores,"epoch_jyear":epoch,"detected":detected,"compact":stars.len(),"had_readable_wcs":image.sky.is_ok()});
    Ok(Image { samples, header: image.header, own, half, centre, stars, epoch, info, wcs: image.sky })
}

pub(super) struct Star {
    pub name: String,
    pub pos: Position,
    pub error: Option<f64>,
    pub xy: Option<P>,
}

pub(super) struct Reference {
    pub stars: Vec<Star>,
    pub info: Value,
    pub frame: &'static str,
}

pub(super) fn reference(o: &Options, epoch: Option<f64>, threads: usize) -> Result<Reference, String> {
    let (stars, info, frame) = match (&o.catalogue, o.reference.as_slice()) {
        (Some(path), []) => {
            if o.reference_part.is_some() || o.reference_plane != 1 {
                return Err("Reference HDU and plane require --reference".into());
            }
            if path.metadata().map_err(|e| e.to_string())?.len() > 32 << 20 {
                return Err("Supply a local catalogue up to 32 MiB".into());
            }
            let hash = digest(path)?;
            let (loaded, total) = annotate::catalogue::load_references(path, threads)?;
            if let Some((id, why)) = loaded.rejected.first() {
                return Err(format!("Invalid reference row {id}: {why}"));
            }
            let mut cats = loaded.objects;
            let eligible = cats.len();
            let motion = annotate::at_epoch(&mut cats, epoch);
            if cats.len() < 12 && cats.len() < eligible {
                return Err(format!(
                    "Only {} reference stars remain. Excluded {} proper-motion rows because the target lacks a usable observation date",
                    cats.len(),
                    eligible - cats.len()
                ));
            }
            let position_only =
                cats.iter().filter(|c| matches!(c.kind, None | Some(crate::model::Kind::Unknown))).count();
            cats.sort_by(|a, b| a.magnitude.unwrap_or(f64::INFINITY).total_cmp(&b.magnitude.unwrap_or(f64::INFINITY)));
            // Preserve every eligible source, including stars later dropped
            // by the matcher. Reusing the same survey is not a second check.
            let sources: std::collections::BTreeSet<_> = cats.iter().flat_map(|c| c.sources.iter().cloned()).collect();
            let stars: Vec<_> =
                cats.into_iter().map(|c| Star { name: c.name, pos: c.pos, error: c.error_arcsec, xy: None }).collect();
            let info = json!({"file":path,"sha256":hash,"kind":"catalogue","format":loaded.format,"sources":sources,
                "rows":total,"eligible":eligible,"usable":stars.len(),"position_only":position_only,"motion":motion});
            (stars, info, "ICRS")
        }
        (None, [path]) => {
            if fits::same_file(path, &o.file) {
                return Err("Supply a separate reference image".into());
            }
            let im = image(path, o.reference_part, o.reference_plane, threads, false)?;
            let wcs = im.wcs.map_err(|e| format!("Reference WCS: {e}"))?;
            let h = &im.header;
            if h.float("EQUINOX").map_err(error)?.is_some_and(|e| e != 2000.)
                || h.text("RADESYS").zip(h.text("RADECSYS")).is_some_and(|(a, b)| a != b)
            {
                return Err("Inconsistent or unsupported reference frame. Use ICRS or FK5 J2000".into());
            }
            for k in ["CPDIS1", "CPDIS2", "D2IMDIS1", "D2IMDIS2", "DET2IM1", "DET2IM2", "DP1", "DP2"] {
                if h.has(k) {
                    return Err(format!("Reference lookup distortion {k} is unsupported"));
                }
            }
            let kind = h.text("CTYPE1").unwrap_or_default();
            if kind.ends_with("-SIP") {
                for key in ["A_ORDER", "B_ORDER"] {
                    if !h.int(key).map_err(error)?.is_some_and(|n| (2..=9).contains(&n)) {
                        return Err("Reference has incomplete SIP distortion".into());
                    }
                }
            } else if h.has("A_ORDER") || h.has("B_ORDER") {
                return Err("Reference SIP terms lack a corresponding SIP projection".into());
            }
            let pv = h.cards().any(|c| c.key.starts_with("PV1_") || c.key.starts_with("PV2_"));
            if (pv || kind.ends_with("TPV")) && (!h.has("PV1_1") || !h.has("PV2_1") || kind.ends_with("-SIP")) {
                return Err("Reference has incomplete or mixed projection distortion".into());
            }
            let frame = match h.text("RADESYS").or(h.text("RADECSYS")).as_deref() {
                Some("FK5") => "FK5",
                None if h.has("EQUINOX") || h.has("EPOCH") => "FK5",
                _ => "ICRS",
            };
            let mut stars = vec![];
            for (i, s) in im.stars.iter().enumerate() {
                let (ra, dec) = wcs.to_sky(s.x, s.y);
                let pos = Position::new(ra, dec)?;
                if wcs.to_pixel(ra, dec).is_none_or(|(x, y)| (x - s.x).hypot(y - s.y) > 0.05) {
                    return Err("Reference WCS fails the pixel round trip".into());
                }
                stars.push(Star { name: format!("reference-{}", i + 1), pos, error: None, xy: Some([s.x, s.y]) });
            }
            let mut info = im.info;
            info["kind"] = json!("fits");
            info["arcsec_per_pixel"] = json!(crate::identify::scale(&wcs, im.centre[0], im.centre[1]));
            info["usable"] = json!(stars.len());
            (stars, info, frame)
        }
        _ => return Err("Supply exactly one local --catalogue or --reference".into()),
    };
    if stars.len() > 4096 {
        return Err("Supply a narrower field with at most 4096 reference stars".into());
    }
    if stars.len() < 12 {
        return Err("Need at least 12 usable reference stars".into());
    }
    Ok(Reference { stars, info, frame })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_stellar_core_can_rescue_isolated_missing_wing_pixels() {
        let fwhm = 2.354820045;
        let s = detect::Source {
            x: 9.,
            y: 9.,
            error: 0.03,
            flux: 100.,
            flux_error: 1.,
            snr: 50.,
            fwhm,
            ellipticity: 0.,
            angle: 0.,
            flags: detect::Flags { bad: true, ..Default::default() },
        };
        let profile: Vec<f32> = (0..17 * 17)
            .map(|i| {
                let (x, y) = (f64::from(i % 17) - 8., f64::from(i / 17) - 8.);
                (30. + 50. * (-0.5 * (x * x + y * y)).exp()) as f32
            })
            .collect();
        let mut pixels = profile.clone();
        let frame = detect::Frame { width: 17, height: 17, pixels: &mut pixels, gain: None, saturation: None };
        let center = 8 * 17 + 8;
        frame.pixels[center + 3] = f32::NAN;
        assert!(compact(&s, &frame, fwhm, None));
        for index in [center, center - 1, center + 2 * 17] {
            frame.pixels[index] = f32::NAN;
            assert!(!compact(&s, &frame, fwhm, None));
            frame.pixels[index] = profile[index];
        }
        assert!(!compact(&s, &frame, fwhm, Some(profile[center])));
        assert!(!compact(&detect::Source { x: 9.35, ..s }, &frame, fwhm, None));
        for flags in [
            detect::Flags { blended: true, ..s.flags },
            detect::Flags { edge: true, ..s.flags },
            detect::Flags { saturated: true, ..s.flags },
            detect::Flags { trail: true, ..s.flags },
            detect::Flags { cosmic: true, ..s.flags },
            detect::Flags { extended: true, ..s.flags },
        ] {
            assert!(!compact(&detect::Source { flags, ..s }, &frame, fwhm, None));
        }
        // A missing column through the wings leaves the core intact but is
        // a structured defect, not isolated bad pixels.
        for i in 0..17 {
            frame.pixels[i * 17 + 11] = f32::NAN;
        }
        assert!(!compact(&s, &frame, fwhm, None));
        frame.pixels.fill(30.);
        assert!(!compact(&s, &frame, fwhm, None));
    }
}
