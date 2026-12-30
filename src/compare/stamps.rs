//! Cutouts of the registered science image, reference and difference around each residual, as FITS, with a manifest that
//! says what every number is. They are for looking at by hand and for other programs; they are not alert packages.
use super::analysis::{Analysis, Candidate};
use super::fitsout::{self, Data, Hdu, card, float, int, text};
use super::frame::Frame;
use serde_json::{Value, json};
use std::path::Path;

/// The stamp has bit 128 where it falls outside the science image.
pub const OUTSIDE: u8 = 128;

pub struct Source<'a> {
    pub sci: &'a Frame,
    pub refr: &'a Frame,
    pub a: &'a Analysis,
    pub simulated: bool,
    pub provenance: Value,
}

fn crop<T: Copy>(src: &[T], w: usize, h: usize, x0: i64, y0: i64, n: usize, fill: T) -> Vec<T> {
    let mut out = vec![fill; n * n];
    for j in 0..n {
        for i in 0..n {
            let (x, y) = (x0 + i as i64, y0 + j as i64);
            if x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                out[j * n + i] = src[y as usize * w + x as usize];
            }
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn write(dir: &Path, list: &[&Candidate], size: usize, s: &Source, overwrite: bool) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let a = s.a;
    let (w, h) = (a.w, a.h);
    let mut files = vec![];
    let sigma: Vec<f32> = a.var.iter().map(|v| v.sqrt()).collect();
    let science_unit = s.sci.unit.clone().unwrap_or_else(|| "unknown".into());
    for c in list {
        let (cx, cy) = (c.x.round() as i64 - 1, c.y.round() as i64 - 1);
        let (x0, y0) = (cx - (size as i64 / 2), cy - (size as i64 / 2));
        let name = format!("residual_{:04}_{}.fits", c.id, if c.negative { "neg" } else { "pos" });
        let path = dir.join(&name);
        let sci = crop(&s.sci.px, w, h, x0, y0, size, f32::NAN);
        let reference = crop(&a.reference_aligned, w, h, x0, y0, size, f32::NAN);
        let d = crop(&a.d, w, h, x0, y0, size, f32::NAN);
        let sg = crop(&sigma, w, h, x0, y0, size, f32::NAN);
        let z = crop(&a.z, w, h, x0, y0, size, f32::NAN);
        let model = crop(&a.model, w, h, x0, y0, size, f32::NAN);
        let mut mask = crop(&a.mask, w, h, x0, y0, size, OUTSIDE);
        // Outside the science image is the one case where the mask has to be built from the position.
        for j in 0..size {
            for i in 0..size {
                let (x, y) = (x0 + i as i64, y0 + j as i64);
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    mask[j * size + i] = OUTSIDE;
                }
            }
        }
        let mut common = vec![];
        if let Some(h) = &s.sci.header {
            common.extend(fitsout::wcs_cards(h, x0 as f64, y0 as f64));
        } else {
            return Err("the science image has no header to take the WCS from".into());
        }
        common.push(text("ORIGIN", "astrocrab compare", "program"));
        common.push(text("SCIENCE", &s.sci.name, "science image (file name)"));
        common.push(text("REFER", &s.refr.name, "reference image (file name or survey)"));
        if let Some(t) = s.sci.date {
            common.push(text(
                "DATE-OBS",
                &t.format("%Y-%m-%dT%H:%M:%S%.3f").to_string(),
                "middle of the science exposure, UTC",
            ));
            common.push(float(
                "MJD-OBS",
                t.timestamp_millis() as f64 / 86_400_000.0 + 40587.0,
                "middle of the science exposure",
            ));
        }
        if let Some(e) = s.sci.exposure_s {
            common.push(float("EXPTIME", e, "science exposure, seconds"));
        }
        common.push(float("PIXSCALE", s.sci.scale, "arcsec per pixel of the science grid"));
        common.push(float("PSFFWHM", a.target_fwhm, "FWHM in pixels of the stars of the difference"));
        common.push(float("PSFARCS", a.target_fwhm * s.sci.scale, "same, in arcseconds"));
        common.push(text(
            "CONVOLVD",
            if a.convolved_is_science { "science" } else { "reference" },
            "which image was blurred to match",
        ));
        common.push(float("FLUXSCAL", a.flux_scale_sci_over_ref, "science flux per reference flux (kernel)"));
        common.push(float("NOISEINF", a.inflation, "noise inflation applied to the significance"));
        common.push(float("SYSFRAC", a.sys, "systematic fraction of reference light added to the variance"));
        common.push(int("CANDID", c.id as i64, "residual number"));
        common.push(text("CANDSIGN", if c.negative { "negative" } else { "positive" }, "science minus reference"));
        common.push(float("CANDX", c.x - x0 as f64, "residual x in this stamp, FITS 1-based"));
        common.push(float("CANDY", c.y - y0 as f64, "residual y in this stamp, FITS 1-based"));
        common.push(float("CANDFLUX", c.flux, "PSF flux of the residual, science units"));
        common.push(float("CANDERR", c.flux_error, "its error"));
        common.push(float("CANDSIG", c.significance, "signed significance, see CALVER"));
        common.push(card("CALVER", fitsout::Value::Bool(a.unverified.is_none()), "scale and PSF calibration verified"));
        if s.simulated {
            common.push(card("SIMULATD", fitsout::Value::Bool(true), "fake sources were added to the science pixels"));
        }
        common.extend(fitsout::history(
            "Not a ZTF alert package and not equivalent to one: no score, no classification.",
        ));
        let with = |_name: &'static str, unit: String, extra: Vec<fitsout::Card>| {
            let mut cards = common.clone();
            cards.push(text("BUNIT", &unit, "unit of the pixels"));
            cards.extend(extra);
            cards
        };
        let hdus = [
            Hdu {
                name: "SCIENCE",
                w: size,
                h: size,
                cards: with("SCIENCE", science_unit.clone(), vec![]),
                data: Data::F32(&sci),
            },
            Hdu {
                name: "REFERENCE",
                w: size,
                h: size,
                cards: with(
                    "REFERENCE",
                    s.refr.unit.clone().unwrap_or_else(|| "unknown".into()),
                    vec![text("REFNOTE", "registered to the science grid; not scaled, not PSF matched", "")],
                ),
                data: Data::F32(&reference),
            },
            Hdu {
                name: "DIFFERENCE",
                w: size,
                h: size,
                cards: with("DIFFERENCE", science_unit.clone(), vec![text("SIGN", "science minus reference", "")]),
                data: Data::F32(&d),
            },
            Hdu {
                name: "SIGMA",
                w: size,
                h: size,
                cards: with(
                    "SIGMA",
                    science_unit.clone(),
                    vec![text("SIGNOTE", "1 sigma of DIFFERENCE, propagated", "")],
                ),
                data: Data::F32(&sg),
            },
            Hdu {
                name: "SIGNIFICANCE",
                w: size,
                h: size,
                cards: with("SIGNIFICANCE", "sigma".into(), vec![text("SIGNOTE", "matched filter, see CALVER", "")]),
                data: Data::F32(&z),
            },
            Hdu {
                name: "MODEL",
                w: size,
                h: size,
                cards: with("MODEL", science_unit.clone(), vec![text("SIGNOTE", "reference as subtracted", "")]),
                data: Data::F32(&model),
            },
            Hdu { name: "MASK", w: size, h: size, cards: with("MASK", "bits".into(), vec![]), data: Data::U8(&mask) },
        ];
        fitsout::write(&path, &hdus, overwrite)?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let valid = mask.iter().filter(|m| **m & !super::analysis::mbit::REF_SOFT == 0).count();
        files.push(json!({
            "file": name, "sha256": hex(&bytes), "residual": c.id, "sign": if c.negative { "negative" } else { "positive" },
            "centre_in_science_image_fits_pixel": [c.x, c.y], "stamp_first_pixel_in_science_image_fits": [x0 + 1, y0 + 1],
            "valid_pixels": valid, "pixels": size * size,
            "flux": c.flux, "flux_error": c.flux_error, "significance": c.significance, "flags": c.flags,
        }));
    }
    Ok(json!({
        "schema": "astrocrab.compare.stamps", "version": 1,
        "tool": {"name": "astrocrab", "version": env!("CARGO_PKG_VERSION")},
        "statement": "Cutouts made by astrocrab compare for a person to look at, and for other programs. They are not ZTF alert packages, are not equivalent to them, carry no real/bogus score or classification, and say nothing about what a residual is.",
        "size_pixels": size, "pixel_scale_arcsec": s.sci.scale,
        "calibration_verified": a.unverified.is_none(),
        "mask_reject_bits": !super::analysis::mbit::REF_SOFT,
        "identifier": ["sign", "residual"],
        "extensions": [
            {"name": "SCIENCE", "unit": science_unit, "what": "science pixels on their original grid. Values may be finite where the difference is masked. Use MASK for validity"},
            {"name": "REFERENCE", "unit": s.refr.unit.as_deref().unwrap_or("unknown"), "what": "reference resampled onto the science grid with the registration of this run, before any scaling or PSF matching, in its own units"},
            {"name": "DIFFERENCE", "unit": science_unit, "what": "science minus reference, after photometric scale, background and PSF matching, in science units"},
            {"name": "SIGMA", "unit": science_unit, "what": "1 sigma of DIFFERENCE per pixel: sky noise of both images propagated, a fraction of the reference light for the matching residuals, and photon noise if the gain is known. It is not inflated by the calibration of the significance"},
            {"name": "SIGNIFICANCE", "unit": "sigma", "what": "matched-filter significance of a point source at each pixel, divided by the noise inflation measured on the whole difference; 5 is not a probability of being real"},
            {"name": "MODEL", "unit": science_unit, "what": "the reference as it was subtracted, in science units, with the PSF of the difference"},
            {"name": "MASK", "unit": "bits", "what": "validity", "bits": {"1": "no data in the science file", "2": "science pixel saturated or around a saturated star", "4": "outside the reference", "8": "reference pixel without data or masked", "16": "lost to the border of the convolution", "32": "too little of the window has data, or inside the border margin", "64": "reference interpolated bilinearly (information; the pixel is used)", "128": "outside the science image (stamps only)"}}
        ],
        "sign": "DIFFERENCE is science minus reference: a positive residual is brighter in the science image",
        "times": {"science_utc": s.sci.date.map(|d| d.to_rfc3339()), "science_exposure_s": s.sci.exposure_s, "reference_utc": s.refr.date.map(|d| d.to_rfc3339()), "reference_note": s.refr.notes},
        "scale_and_psf": {
            "convolved": if a.convolved_is_science { "science" } else { "reference" },
            "flux_ratio_science_over_reference": a.flux_scale_sci_over_ref, "matched_fwhm_pixels": a.target_fwhm,
            "matched_fwhm_arcsec": a.target_fwhm * s.sci.scale, "noise_inflation": a.inflation, "systematic_fraction": a.sys,
        },
        "provenance": s.provenance,
        "simulated_injection": s.simulated,
        "contains": "only what was computed from the two inputs of this run",
        "files": files,
    }))
}
