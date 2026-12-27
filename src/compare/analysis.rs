//! From two frames to a difference image and its residuals. Everything here works on the pixels of the science grid.
use super::align::{self, Registration};
use super::diff::{self, Filtered, Inputs, PsfFit, ScaleBg};
use super::frame::{Frame, bit as fbit};
use super::mesh::Mesh;
use super::psf::Psf;
use super::psfmatch::{self, Kernel};
use super::warp::{self, Mapping, flag as wflag};
use super::{conv, par};
use serde_json::{Value, json};
use std::time::Instant;

/// Bits of the mask of the difference image.
pub mod mbit {
    pub const SCI_NO_DATA: u8 = 1;
    pub const SCI_SATURATED: u8 = 2;
    pub const REF_OUTSIDE: u8 = 4;
    pub const REF_MASKED: u8 = 8;
    pub const CONV_BORDER: u8 = 16;
    pub const LOW_COVERAGE: u8 = 32;
    pub const REF_SOFT: u8 = 64;
}

#[derive(Clone)]
pub struct Config {
    pub threshold: f32,
    pub search_arcsec: f64,
    pub min_stars: usize,
    pub alignment_order: usize,
    pub trust_wcs: bool,
    pub spatial_psf: bool,
    pub background_order: usize,
    pub edge: usize,
    pub max_candidates: usize,
    pub threads: usize,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: usize,
    pub negative: bool,
    /// Science pixel, as in FITS (the centre of the first one is 1, 1)
    pub x: f64,
    pub y: f64,
    pub flux: f64,
    pub flux_error: f64,
    /// Calibrated: flux of the PSF fit over its error, divided by the noise inflation that was measured
    pub significance: f64,
    /// Of the matched filter at the peak, calibrated and as the propagation alone says
    pub matched: f64,
    pub propagated: f64,
    pub chi2: f64,
    pub flags: Vec<&'static str>,
    pub invalid_share: f64,
    pub reference_flux: Option<f64>,
    pub reference_snr: Option<f64>,
    pub reference_chi2: Option<f64>,
}

pub struct Analysis {
    pub w: usize,
    pub h: usize,
    pub d: Vec<f32>,
    pub var: Vec<f32>,
    pub z: Vec<f32>,
    pub mask: Vec<u8>,
    /// The reference as it was subtracted, in science units, with the PSF of the difference
    pub model: Vec<f32>,
    pub filtered: Filtered,
    pub inflation: f64,
    /// The significance of the difference scatters far less than the propagated noise says: the two images share their pixels
    pub same_exposure: bool,
    /// The scatter of the significance is clearly under 1 but not as low as a copy: the two images may share part of their
    /// noise. The cause is not identified; independence and depth are not verified.
    pub noise_suppressed: bool,
    /// Why the alignment, the PSF or the flux scale rest on too few stars to be verified (None: they were verified)
    pub unverified: Option<String>,
    pub candidates: Vec<Candidate>,
    pub negatives: Vec<Candidate>,
    pub total_peaks: (usize, usize),
    pub registration: Registration,
    pub kernel: Kernel,
    pub scale: ScaleBg,
    pub psf: Psf,
    pub convolved_is_science: bool,
    pub unit: f64,
    pub target_fwhm: f64,
    pub facts: Value,
    pub warnings: Vec<Warning>,
    pub timings: Vec<(&'static str, f64)>,
    pub sigma_flux_typical: f64,
    pub sys: f64,
    pub flux_scale_sci_over_ref: f64,
    /// Noise of the science and of the reference, in science units
    pub noise_pair: (f64, f64),
    pub overlap: f64,
    pub pairs: usize,
    pub width_drift: Option<f64>,
    /// Peaks of each sign that Gaussian noise with the smoothness of this difference would put above the threshold
    pub expected_by_noise: f64,
    pub gradient_lambda: f64,
    /// The reference on the science grid, in its own units, as it was before any scaling or matching
    pub reference_aligned: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct Warning {
    pub code: &'static str,
    pub text: String,
    /// Worth saying, but the comparison is as good as any
    pub info: bool,
}

pub struct Rejected {
    pub code: &'static str,
    pub cause: String,
    pub facts: Value,
}

fn rej(code: &'static str, cause: impl Into<String>, facts: Value) -> Rejected {
    Rejected { code, cause: cause.into(), facts }
}

fn median_of(v: impl Iterator<Item = f64>) -> f64 {
    let mut a: Vec<f64> = v.filter(|x| x.is_finite()).collect();
    par::median(&mut a)
}

pub fn run(sci: &Frame, refr: &Frame, cfg: &Config) -> Result<Analysis, Rejected> {
    let t = cfg.threads;
    let (w, h) = (sci.w, sci.h);
    let mut timings: Vec<(&'static str, f64)> = vec![];
    let mut clock = Instant::now();
    let mut lap = |name: &'static str, timings: &mut Vec<(&'static str, f64)>| {
        timings.push((name, clock.elapsed().as_secs_f64() * 1000.0));
        clock = Instant::now();
    };
    let mut warnings: Vec<Warning> = vec![];
    // 1. Where the reference falls on the science pixels.
    let mut map = Mapping::new(&sci.sky, &refr.sky, w, h, t);
    lap("mapping", &mut timings);
    let ratio = refr.scale / sci.scale;
    let params = align::Params {
        search_px: (cfg.search_arcsec / refr.scale).max(2.0),
        min_stars: cfg.min_stars,
        max_order: cfg.alignment_order,
        trust_wcs: cfg.trust_wcs,
        threads: t,
    };
    let reg = align::run(sci, refr, &mut map, &params);
    lap("registration", &mut timings);
    let facts_reg = reg.json();
    match reg.status {
        "failed" => {
            return Err(rej(
                "registration_failed",
                reg.reason.clone().unwrap_or_else(|| "the images could not be registered".into()),
                json!({"registration": facts_reg}),
            ));
        }
        "wcs_only" => warnings.push(Warning {
            info: false,
            code: "alignment_not_verified",
            text: reg.reason.clone().unwrap_or_default(),
        }),
        "degraded" => warnings.push(Warning {
            info: false,
            code: "registration_degraded",
            text: format!(
                "the stars agree to {:.2} science pixels after the fit over {} of 4 quadrants: residuals at the position of stars are likely",
                reg.rms_after, reg.quadrants
            ),
        }),
        _ => {}
    }
    if map.interpolation_error > 0.05 {
        warnings.push(Warning {
            info: false,
            code: "mapping_interpolation",
            text: format!(
                "the interpolated WCS differs from the exact one by {:.3} reference pixels",
                map.interpolation_error
            ),
        });
    }
    // 2. Reference onto the science grid. A reference with finer pixels is smoothed first, so that it is not aliased.
    let finer = sci.scale / refr.scale;
    let pre_sigma = if finer > 1.3 { 0.45 * finer } else { 0.0 };
    let smooth;
    let ref_px: &[f32] = if pre_sigma > 0.0 {
        smooth = conv::blur(&refr.px, refr.w, refr.h, pre_sigma, t);
        &smooth
    } else {
        &refr.px
    };
    let resampled = warp::lanczos3(ref_px, refr.w, refr.h, &map, t);
    lap("resample", &mut timings);
    let r_al = resampled.px;
    let flags = resampled.flags;
    let covered = (0..w * h).filter(|i| matches!(flags[*i], wflag::OK | wflag::SOFT) && sci.px[*i].is_finite()).count();
    let science_valid = sci.px.iter().filter(|v| v.is_finite()).count().max(1);
    let coverage = covered as f64 / science_valid as f64;
    if coverage < 0.05 {
        return Err(rej(
            "no_overlap",
            format!(
                "the reference has data over only {:.1}% of the valid science pixels: there is nothing to compare",
                100.0 * coverage
            ),
            json!({"registration": facts_reg, "overlap_fraction": coverage}),
        ));
    }
    if coverage < 0.9 {
        warnings.push(Warning {
            info: false,
            code: "partial_overlap",
            text: format!(
                "the reference has data over {:.1}% of the science pixels that have data: the rest was not compared, which is a limit of the reference and says nothing about the sky",
                100.0 * coverage
            ),
        });
    }
    // 3. Which one is convolved.
    let pairs: Vec<align::Pair> = reg.pairs.clone();
    let fs = median_of(pairs.iter().map(|p| p.sci.fwhm));
    let fr_ref = median_of(pairs.iter().map(|p| p.refs.fwhm)).max(1.0);
    let fr_native = if pairs.len() >= 3 { fr_ref * ratio } else { refr.found.fwhm * ratio };
    let fs = if fs.is_finite() { fs } else { sci.found.fwhm };
    let fr = (fr_native * fr_native + (2.3548 * pre_sigma * ratio).powi(2)).sqrt();
    let convolved_is_science = fr > 1.02 * fs;
    let (target, other) = if convolved_is_science { (fr, fs) } else { (fs, fr) };
    if convolved_is_science && fr > 1.5 * fs {
        warnings.push(Warning {
            info: false,
            code: "reference_seeing_worse",
            text: format!(
                "the reference stars are {:.1} pixels wide against {:.1} of the science image: the science image is blurred to match and the difference has the resolution of the reference",
                fr, fs
            ),
        });
    }
    let (b, a): (&[f32], &[f32]) = if convolved_is_science { (&r_al, &sci.px) } else { (&sci.px, &r_al) };
    let g_sigma = 0.7 * (target * target - other * other).max(0.0).sqrt() / 2.3548;
    let a_g = conv::blur(a, w, h, g_sigma, t);
    lap("gaussian", &mut timings);
    // 4. The kernel.
    let block = (w.min(h) / 10).clamp(32, 96);
    let mesh_b = Mesh::new(b, w, h, block, t)
        .ok_or_else(|| rej("no_noise", "no block of the image has enough pixels to measure its noise", json!({})))?;
    let mesh_ag = Mesh::new(&a_g, w, h, block, t).ok_or_else(|| {
        rej("no_noise", "no block of the matched image has enough pixels to measure its noise", json!({}))
    })?;
    // For the kernel, the pairs of the alignment and fainter ones, as many as there are.
    let more = align::extra_pairs(sci, refr, &map, 6.0);
    let wcs_only = reg.status == "wcs_only";
    let mut stars: Vec<&align::Pair> = more.iter().collect();
    stars.sort_by(|p, q| q.sci.flux.total_cmp(&p.sci.flux));
    let positions = |s: &[&align::Pair]| s.iter().map(|p| (p.sx, p.sy)).collect::<Vec<_>>();
    let enough = stars.len() >= 16;
    let fit_set: Vec<&align::Pair> =
        stars.iter().enumerate().filter(|(i, _)| !enough || i % 4 != 3).map(|(_, p)| *p).collect();
    let hold_set: Vec<&align::Pair> = if enough {
        stars.iter().enumerate().filter(|(i, _)| i % 4 == 3).map(|(_, p)| *p).collect()
    } else {
        stars.clone()
    };
    let mut unverified: Option<String> = if wcs_only {
        Some(format!(
            "the alignment rests on the WCS alone ({} in common, {} needed)",
            super::report::count(reg.used, "star"),
            cfg.min_stars
        ))
    } else if stars.len() < cfg.min_stars {
        Some(format!(
            "the PSF kernel and the flux scale rest on {} ({} needed)",
            super::report::count(stars.len(), "star"),
            cfg.min_stars
        ))
    } else {
        None
    };
    let half = ((0.6 * target + 2.0).ceil() as usize).clamp(3, 6);
    let kernel = psfmatch::fit(
        &a_g,
        b,
        w,
        h,
        &positions(&fit_set),
        (mesh_b.typical_sigma as f64, mesh_ag.typical_sigma as f64),
        target,
        half,
        t,
        1e-9,
    )
    .map_err(|e| {
        rej(
            "kernel_failed",
            format!("the PSF matching kernel could not be fitted: {e}"),
            json!({"registration": facts_reg}),
        )
    })?;
    lap("kernel", &mut timings);
    let trial = super::spatial::trial(
        &a_g,
        b,
        w,
        h,
        &positions(&fit_set),
        &positions(&hold_set),
        (mesh_b.typical_sigma as f64, mesh_ag.typical_sigma as f64),
        target,
        &kernel,
        t,
        cfg.spatial_psf,
        unverified.is_none(),
    );
    let am = trial.image;
    if cfg.spatial_psf && !trial.used {
        warnings.push(Warning {
            info: true,
            code: "spatial_psf_fallback",
            text: format!(
                "Global kernel retained. Spatial PSF check: {}",
                trial.report["reason"].as_str().unwrap_or("not verified")
            ),
        });
    }
    drop(a_g);
    lap("convolution", &mut timings);
    let mesh_am = Mesh::new(&am, w, h, block, t).ok_or_else(|| {
        rej("no_noise", "no block of the convolved image has enough pixels to measure its noise", json!({}))
    })?;
    let mesh_sci =
        Mesh::new(&sci.px, w, h, block, t).unwrap_or_else(|| Mesh::new(b, w, h, block, t).expect("mesh of b"));
    // 5. Scale and background.
    let scale = diff::fit_scale_bg(b, &am, &mesh_b, &mesh_am, w, h, cfg.background_order, 1);
    lap("scale and background", &mut timings);
    let unit = kernel.sum;
    let base = |sys: f64| Inputs {
        w,
        h,
        b,
        am: &am,
        fit: &scale,
        mb: &mesh_b,
        ma: &mesh_am,
        unit,
        convolved_is_science,
        sys,
        gain: sci.gain,
        science: &sci.px,
        science_sky: &mesh_sci,
        threads: t,
    };
    let first = diff::difference(&base(0.0));
    // 6. The systematic part: what the stars that the kernel did not see leave, relative to their light.
    let radius = (1.2 * target).ceil().max(2.0);
    let mut ratios = vec![];
    for (index, p) in hold_set.iter().enumerate() {
        if trial.reserved && index % 2 == 0 {
            continue;
        }
        let (cx, cy) = (p.sx.round() as i64, p.sy.round() as i64);
        let (mut dd, mut vv, mut mm, mut n) = (0.0f64, 0.0f64, 0.0f64, 0usize);
        for dy in -(radius as i64)..=radius as i64 {
            for dx in -(radius as i64)..=radius as i64 {
                if (dx * dx + dy * dy) as f64 > radius * radius {
                    continue;
                }
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let i = y as usize * w + x as usize;
                if first.d[i].is_finite() && am[i].is_finite() {
                    let fa =
                        scale.scale.eval(x as f64, y as f64) * (am[i] - mesh_am.sky_at(x as usize, y as usize)) as f64;
                    let fa = if convolved_is_science { fa / (unit * scale.scale.eval(x as f64, y as f64)) } else { fa };
                    dd += (first.d[i] as f64).powi(2);
                    vv += first.var[i] as f64;
                    mm += fa * fa;
                    n += 1;
                }
            }
        }
        if n >= 5 && mm > 0.0 {
            ratios.push((dd - vv) / mm);
        }
    }
    let sys = if ratios.len() >= 3 { par::median(&mut ratios.clone()).max(0.0).sqrt().min(0.5) } else { 0.0 };
    if ratios.len() < 3 {
        warnings.push(Warning {
            info: true,
            code: "systematics_unmeasured",
            text:
                "fewer than 3 stars were left to measure the residuals of the matching: they are not added to the noise"
                    .into(),
        });
    } else if !enough {
        warnings.push(Warning {
            info: true,
            code: "systematics_not_independent",
            text: format!("only {} in common: the stars that measure the residuals of the matching are the ones that fitted it, so they are underestimated", super::report::count(stars.len(), "star")),
        });
    }
    drop(first);
    let diff = diff::difference(&base(sys));
    lap("difference", &mut timings);
    // 7. Matched filter and calibration of the significance.
    let psf_img: &[f32] = b;
    let psf = Psf::from_stars(psf_img, w, h, &positions(&stars.iter().take(60).copied().collect::<Vec<_>>()), target);
    let fw = psf.fwhm.max(1.5);
    let mut filtered = diff::matched(&diff.d, &diff.var, w, h, fw, t);
    lap("matched filter", &mut timings);
    let (zmed, zsd, nz) = diff::calibrate(&filtered.z, &filtered.coverage);
    let inflation = if zsd.is_finite() && nz > 500 { zsd.max(1.0) } else { 1.0 };
    let propagated = filtered.z.clone();
    filtered.z.iter_mut().for_each(|z| *z = (*z as f64 / inflation) as f32);
    if inflation > 1.5 {
        warnings.push(Warning {
            info: false,
            code: "noise_inflated",
            text: format!(
                "the scatter of the significance map is {inflation:.2} times what the propagated noise says (correlated noise or a poor subtraction): the significance was divided by it"
            ),
        });
    }
    // Two independent exposures leave a difference whose noise is that of both; a scatter far under 1 means the pixels are
    // the same exposure (or one made from the other), and then nothing of the noise or the depth was tested.
    let suppressed = zsd.is_finite() && nz > 500 && zsd < 0.25;
    let shared_file = sci.sha256.is_some() && sci.sha256 == refr.sha256;
    let separate_epochs = matches!((sci.date, refr.date), (Some(a), Some(b)) if a!=b);
    let same_exposure = suppressed || (shared_file && !separate_epochs);
    if suppressed {
        warnings.push(Warning {
            info: false,
            code: "same_exposure_suspected",
            text: format!(
                "the difference has a noise of {zsd:.3} times what two independent images would leave: the two images look like the same exposure (or one made from the other). This pair validates nothing about sensitivity, the flux limit is not a depth, and the absence of residuals says nothing about changes in time"
            ),
        });
    }
    if shared_file && !separate_epochs && !suppressed {
        warnings.push(Warning {
            info: false,
            code: "same_exposure_suspected",
            text: "The images come from one FITS file without distinct observation times. This comparison cannot establish a change in time or validate sensitivity.".into(),
        });
    }
    if zmed.abs() > 0.5 {
        warnings.push(Warning { info: false, code: "background_offset", text: format!("the significance has a median of {zmed:+.2} where it should be 0: the background of the difference is not flat") });
    }
    // Clearly suppressed, though not a copy: shared noise is one possible cause, and the cause is not looked for here.
    let noise_suppressed = !same_exposure && zsd.is_finite() && nz > 500 && zsd < 0.6;
    if noise_suppressed {
        warnings.push(Warning {
            info: false,
            code: "noise_suppressed_possible_correlation",
            text: format!(
                "the scatter of the significance is {zsd:.2} of what two independent images would leave, which is clearly less than 1: the two images may share part of their noise (for instance a reference that contains the science frames). Their independence and the depth of this comparison are not verified, and the flux limit below is not a depth"
            ),
        });
    }
    // A highly structured residual map can look quieter after rescaling
    // while still containing PSF artefacts brighter than faint stars.
    if unverified.is_none() && (zsd > 3. || (sys > 0.10 && zsd > 2.0)) {
        unverified = Some(format!(
            "matched stars leave {:.1}% systematic structure and significance scatter is {:.2} times the noise model",
            100. * sys,
            zsd
        ));
    }
    if let Some(why) = &unverified {
        warnings.push(Warning {
            info: false,
            code: "calibration_unverified",
            text: format!(
                "{why}: the PSF width, the flux scale and the residual fluxes can be biased by more than their quoted errors, so the significances and fluxes are not calibrated and the sensitivity is not valid. Every residual carries the flag scale_unverified"
            ),
        });
    }
    // 8. Residuals, positive and negative.
    let apart = (1.5 * fw).max(3.0);
    let (pos, pos_total) =
        diff::peaks(&filtered.z, &filtered.coverage, w, h, cfg.threshold, false, apart, cfg.max_candidates);
    let (neg, neg_total) =
        diff::peaks(&filtered.z, &filtered.coverage, w, h, cfg.threshold, true, apart, cfg.max_candidates);
    lap("peaks", &mut timings);
    let (expected_by_noise, gradient_lambda) =
        diff::peak_expectation(&filtered.z, &filtered.coverage, w, h, cfg.threshold as f64);
    // The mask of the product.
    let mut mask = vec![0u8; w * h];
    for i in 0..w * h {
        let mut m = 0;
        if sci.mask[i] & fbit::NO_DATA != 0 {
            m |= mbit::SCI_NO_DATA;
        }
        if sci.mask[i] & (fbit::SATURATED | fbit::STAR_CORE) != 0 {
            m |= mbit::SCI_SATURATED;
        }
        match flags[i] {
            wflag::OUTSIDE => m |= mbit::REF_OUTSIDE,
            wflag::NO_DATA => m |= mbit::REF_MASKED,
            wflag::SOFT => m |= mbit::REF_SOFT,
            _ => {}
        }
        if !diff.d[i].is_finite() && m & !mbit::REF_SOFT == 0 {
            m |= mbit::CONV_BORDER;
        }
        if diff.d[i].is_finite() && (!filtered.z[i].is_finite() || filtered.coverage[i] < 0.6) {
            m |= mbit::LOW_COVERAGE;
        }
        mask[i] = m;
    }
    // The border that the user asked to leave out.
    if cfg.edge > 0 {
        for y in 0..h {
            for x in 0..w {
                if x < cfg.edge || y < cfg.edge || x + cfg.edge >= w || y + cfg.edge >= h {
                    mask[y * w + x] |= mbit::LOW_COVERAGE;
                }
            }
        }
    }
    // The reference model in science units, as it was subtracted.
    let mut model = vec![f32::NAN; w * h];
    for i in 0..w * h {
        if diff.d[i].is_finite() {
            let (x, y) = ((i % w) as f64, (i / w) as f64);
            let (a_, p_) = (scale.scale.eval(x, y), scale.background.eval(x, y));
            let m = if convolved_is_science { (r_al[i] as f64 - p_) / (unit * a_) } else { a_ * am[i] as f64 + p_ };
            model[i] = m as f32;
        }
    }
    // The reference without its sky, to see what it has at the place of a residual.
    let model_sky = Mesh::new(&model, w, h, block, t);
    let model_flat: Vec<f32> = match &model_sky {
        Some(m) => (0..w * h)
            .map(|i| if model[i].is_finite() { model[i] - m.sky_at(i % w, i / w) } else { f32::NAN })
            .collect(),
        None => model.clone(),
    };
    // Its own matched filter, with its own noise: a reference source is one the reference shows by itself.
    let ref_z: Vec<f32> = match Mesh::new(&model_flat, w, h, block, t) {
        Some(m) => {
            let var_m: Vec<f32> = m.sigma_map(t).iter().map(|s| s * s).collect();
            let f = diff::matched(&model_flat, &var_m, w, h, fw, t);
            let (_, sd, n) = diff::calibrate(&f.z, &f.coverage);
            let c = if n > 500 { sd.max(1.0) } else { 1.0 };
            f.z.iter().map(|z| (*z as f64 / c) as f32).collect()
        }
        None => vec![f32::NAN; w * h],
    };
    // Measure each peak with the PSF.
    let measure = |p: &diff::Peak, id: usize| -> Option<Candidate> {
        let radius = ((2.0 * fw).ceil() as usize).max(4);
        let f: PsfFit = diff::fit_psf(&diff.d, &diff.var, w, h, &psf, p.x, p.y, radius, true)?;
        let at = |x: f64, y: f64| {
            let (ix, iy) = ((x.round() as usize).min(w - 1), (y.round() as usize).min(h - 1));
            iy * w + ix
        };
        let mut flags: Vec<&'static str> = vec![];
        let total = (2 * radius + 1) * (2 * radius + 1);
        let invalid = (f.missing as f64) / total as f64;
        if invalid > 0.0 {
            flags.push("near_masked_pixels");
        }
        if invalid > 0.3 {
            flags.push("partial_overlap");
        }
        if p.x < 3.0 * fw || p.y < 3.0 * fw || p.x > w as f64 - 1.0 - 3.0 * fw || p.y > h as f64 - 1.0 - 3.0 * fw {
            flags.push("edge");
        }
        // Saturation or a masked core of the reference close by.
        let wide = (3.0 * fw).ceil() as i64;
        let (mut sat, mut refmask) = (false, false);
        for dy in -wide..=wide {
            for dx in -wide..=wide {
                let (x, y) = (p.x.round() as i64 + dx, p.y.round() as i64 + dy);
                if x >= 0
                    && y >= 0
                    && x < w as i64
                    && y < h as i64
                    && (dx * dx + dy * dy) as f64 <= (wide * wide) as f64
                {
                    let m = mask[y as usize * w + x as usize];
                    sat |= m & mbit::SCI_SATURATED != 0;
                    refmask |= m & mbit::REF_MASKED != 0;
                }
            }
        }
        if sat {
            flags.push("near_saturation_in_science");
        }
        if refmask {
            flags.push("near_masked_in_reference");
        }
        if unverified.is_some() {
            flags.push("scale_unverified");
        }
        let chi2_limit = 2.5;
        if f.chi2 > chi2_limit {
            flags.push("not_point_like");
        }
        // The opposite sign next to it: a dipole of a shift, of a PSF that does not match, or of something that moved.
        let near = (2.0 * fw).ceil() as i64;
        let sign = if p.negative { -1.0f32 } else { 1.0 };
        let mut worst = 0.0f32;
        for dy in -near..=near {
            for dx in -near..=near {
                let (x, y) = (p.x.round() as i64 + dx, p.y.round() as i64 + dy);
                if x >= 0
                    && y >= 0
                    && x < w as i64
                    && y < h as i64
                    && (dx * dx + dy * dy) as f64 <= (near * near) as f64
                {
                    let v = -sign * filtered.z[y as usize * w + x as usize];
                    if v.is_finite() && v > worst {
                        worst = v;
                    }
                }
            }
        }
        if worst >= 0.5 * (p.z.abs()) && worst >= 3.0 {
            flags.push("dipole_pattern");
        }
        // What the reference has at this place.
        let (mut rf, mut rs, mut rc) = (None, None, None);
        let rfit = diff::fit_psf(&model_flat, &diff.var, w, h, &psf, f.x, f.y, radius, false);
        if let Some(r) = rfit {
            // The model has no noise of its own that is useful here: its error is that of the science pixels.
            let zr = ref_z[at(f.x, f.y)] as f64;
            rf = Some(r.flux);
            rs = zr.is_finite().then_some(zr);
            rc = Some(r.chi2);
            if zr > 5.0 {
                flags.push("on_reference_source");
            }
        }
        let cal = |v: f64| v / inflation;
        let sig_ps = f.flux / f.error;
        Some(Candidate {
            id,
            negative: p.negative,
            x: f.x + 1.0,
            y: f.y + 1.0,
            flux: f.flux,
            flux_error: f.error * inflation,
            significance: cal(sig_ps),
            matched: p.z as f64,
            propagated: propagated[at(p.x, p.y)] as f64,
            chi2: f.chi2,
            flags,
            invalid_share: invalid,
            reference_flux: rf,
            reference_snr: rs,
            reference_chi2: rc,
        })
    };
    let mut candidates: Vec<Candidate> = pos.iter().enumerate().filter_map(|(k, p)| measure(p, k + 1)).collect();
    let mut negatives: Vec<Candidate> = neg.iter().enumerate().filter_map(|(k, p)| measure(p, k + 1)).collect();
    candidates.sort_by(|a, b| b.significance.abs().total_cmp(&a.significance.abs()));
    negatives.sort_by(|a, b| b.significance.abs().total_cmp(&a.significance.abs()));
    for (k, c) in candidates.iter_mut().enumerate() {
        c.id = k + 1;
    }
    for (k, c) in negatives.iter_mut().enumerate() {
        c.id = k + 1;
    }
    lap("measures", &mut timings);
    // Typical error of a flux, and photometry checks.
    let sigma_flux_typical =
        median_of(filtered.sigma.iter().step_by((w * h / 200_000).max(1)).map(|v| *v as f64)) * inflation;
    let flux_ratio_ap = median_of(pairs.iter().map(|p| p.sci.flux / p.refs.flux));
    let a0 = scale.scale.eval(w as f64 / 2.0, h as f64 / 2.0);
    let sci_over_ref = if convolved_is_science { 1.0 / (kernel.sum * a0) } else { kernel.sum * a0 };
    let drift = psf_drift(&pairs, w, h, ratio);
    if let Some(d) = drift.filter(|d| *d > 0.12) {
        warnings.push(Warning {
            info: trial.used,
            code: "psf_varies_across_the_image",
            text: format!(
                "the width ratio of the stars between the images changes by {:.0}% across the field. {}",
                100.0 * d,
                if trial.used {
                    "Local kernels improved the validation residuals. Inspect bright stars for remaining structure."
                } else {
                    "A single kernel is used. Expect residuals where the PSF differs most from the average."
                }
            ),
        });
    }
    if flux_ratio_ap.is_finite() && ((sci_over_ref / flux_ratio_ap) - 1.0).abs() > 0.1 {
        warnings.push(Warning {
            info: false,
            code: "photometric_scale_disagrees",
            text: format!(
                "the flux ratio of the kernel ({sci_over_ref:.4}) and the median ratio of the star fluxes ({flux_ratio_ap:.4}) differ by more than 10%: the images may not have the same bandpass or a star is blended"
            ),
        });
    }
    if scale.scale_variation.abs() > 0.05 {
        warnings.push(Warning {
            info: false,
            code: "scale_changes_over_the_field",
            text: format!("the fitted flux scale changes by {:.1}% across the image", 100.0 * scale.scale_variation),
        });
    }
    // Noise of both images in science units, at the middle.
    let (sci_noise, ref_noise) = {
        let nb = mesh_b.typical_sigma as f64;
        let na = a0 * mesh_am.typical_sigma as f64;
        if convolved_is_science { (na / (unit * a0).max(1e-30), nb / (unit * a0).max(1e-30)) } else { (nb, na) }
    };
    let facts = json!({
        "overlap_fraction": coverage,
        "sampling": {"reference_pixel_over_science_pixel": ratio, "reference_smoothed_before_resampling_pixels": pre_sigma,
            "wcs_interpolation_error_reference_pixels": map.interpolation_error, "noise_factor_of_interpolation": resampled.noise_factor},
        "psf": {
            "spatial":trial.report, "systematic_error_stars":ratios.len(),
            "science_fwhm_pixels": fs, "reference_fwhm_science_pixels": fr, "matched_to_fwhm_pixels": target,
            "convolved": if convolved_is_science { "science" } else { "reference" },
            "gaussian_sigma_pixels": g_sigma, "kernel_half_size": kernel.half, "kernel_width_fwhm_pixels": kernel.width,
            "kernel_centre_offset_pixels": [kernel.shift.0, kernel.shift.1], "kernel_stars_used": kernel.stars_used,
            "kernel_stars_rejected": kernel.stars_rejected, "kernel_chi2": kernel.chi2,
            "model": psf.fallback.clone().unwrap_or_else(|| format!("stack of {} stars", psf.stars)),
            "model_fwhm_pixels": psf.fwhm, "width_ratio_range_across_field": drift,
        },
        "photometry": {
            "flux_ratio_science_over_reference_kernel": sci_over_ref,
            "flux_ratio_science_over_reference_stars": flux_ratio_ap,
            "scale_at_centre": a0, "scale_variation_over_field": scale.scale_variation,
            "background_order": cfg.background_order, "background_at_centre": scale.background.eval(w as f64 / 2.0, h as f64 / 2.0),
            "blank_pixels_used": scale.blank_pixels, "bright_pixels_used": scale.bright_pixels, "notes": scale.notes,
        },
        "noise": {
            "science_sigma": sci_noise, "reference_sigma_in_science_units": ref_noise,
            "systematic_fraction_of_reference_light": sys, "systematic_stars": ratios.len(),
            "significance_median": zmed, "significance_scatter": zsd, "inflation_applied": inflation,
            "pixels_used_for_calibration": nz,
        },
        "sensitivity": {"flux_error_typical": sigma_flux_typical, "flux_limit_at_threshold": sigma_flux_typical * cfg.threshold as f64, "valid": !same_exposure && !noise_suppressed && unverified.is_none(), "same_exposure_suspected": same_exposure,
            "noise_suppressed_possible_correlation": noise_suppressed, "calibration_verified": unverified.is_none(), "calibration_unverified_because": unverified.clone(),
            "depth_verified": !same_exposure && !noise_suppressed && unverified.is_none()},
    });
    lap("summary", &mut timings);
    Ok(Analysis {
        w,
        h,
        d: diff.d,
        var: diff.var,
        z: filtered.z.clone(),
        mask,
        model,
        filtered,
        inflation,
        same_exposure,
        noise_suppressed,
        unverified,
        candidates,
        negatives,
        total_peaks: (pos_total, neg_total),
        registration: reg,
        kernel,
        scale,
        psf,
        convolved_is_science,
        unit,
        target_fwhm: target,
        facts,
        warnings,
        timings,
        sigma_flux_typical,
        sys,
        flux_scale_sci_over_ref: sci_over_ref,
        noise_pair: (sci_noise, ref_noise),
        overlap: coverage,
        pairs: pairs.len(),
        width_drift: drift,
        expected_by_noise,
        gradient_lambda,
        reference_aligned: r_al,
    })
}

/// How much the ratio of the widths of the stars of the two images changes across the field: a plane fitted to the ratio,
/// and its range over the image relative to its mean.
fn psf_drift(pairs: &[align::Pair], w: usize, h: usize, ratio: f64) -> Option<f64> {
    if pairs.len() < 12 {
        return None;
    }
    let rows: Vec<Vec<f64>> = pairs.iter().map(|p| vec![1.0, p.sx / w as f64 - 0.5, p.sy / h as f64 - 0.5]).collect();
    let y: Vec<f64> = pairs.iter().map(|p| p.sci.fwhm / (p.refs.fwhm * ratio)).collect();
    let weights = vec![1.0; y.len()];
    let c = align::least_squares(&rows, &y, &weights)?;
    // Only a gradient that is bigger than what the scatter of the stars allows counts.
    let res: Vec<f64> =
        rows.iter().zip(&y).map(|(r, y)| y - r.iter().zip(&c).map(|(a, b)| a * b).sum::<f64>()).collect();
    let (_, sd) = par::robust(&res);
    let range = c[1].abs() + c[2].abs();
    let se = sd / (pairs.len() as f64).sqrt() * 3.0;
    (range > 2.0 * se).then_some(range / c[0].abs()).or(Some(0.0))
}
