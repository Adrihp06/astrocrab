//! What the run says: JSON (schema `astrocrab.compare`), text, HTML and a picture of the residuals.
use super::analysis::{Analysis, Candidate, Rejected, Warning};
use super::assoc::{self, Catalogue};
use super::checks::{Adequacy, Band};
use super::frame::Frame;
use crate::cutout::picture::{Canvas, tone};
use crate::geo::Position;
use serde_json::{Value, json};

/// `1 source`, `2 sources`: the noun in the right number.
pub fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

pub const SCHEMA: &str = "astrocrab.compare";
pub const VERSION: u32 = 1;

pub struct Ctx<'a> {
    pub sci: &'a Frame,
    pub refr: &'a Frame,
    /// What kind of reference this is, and what the survey said
    pub reference: Value,
    pub band: &'a Band,
    pub adequacy: Option<Adequacy>,
    pub result: &'a Result<Analysis, Rejected>,
    pub catalogue: &'a Catalogue,
    pub match_radius: f64,
    pub injection: Option<Value>,
    pub exit: u8,
    pub status: &'static str,
    pub threshold: f32,
    pub outputs: Vec<(String, String)>,
    pub stamps: Option<Value>,
    pub extra_warnings: Vec<Warning>,
    pub notes: Vec<String>,
    pub reference_failure: Option<String>,
    pub total_ms: f64,
}

fn frame_json(f: &Frame) -> Value {
    json!({
        "name": f.name, "sha256": f.sha256, "part":f.part, "plane":f.plane, "width": f.w, "height": f.h, "pixel_scale_arcsec": f.scale,
        "filter": f.filter, "wavelength_nm": f.wave, "date_utc": f.date.map(|d| d.to_rfc3339()), "date_keyword": f.date_key,
        "exposure_s": f.exposure_s, "unit": f.unit, "gain": f.gain, "saturation_level": f.saturation,
        "sources_detected": f.found.sources.len(), "star_fwhm_pixels": f.found.fwhm, "stars_for_the_width": f.found.stars,
        "sky_level": f.found.sky, "noise": f.found.noise,
        "masked_pixels": {"no_data": f.counts.no_data, "saturated": f.counts.saturated, "around_saturated_stars": f.counts.star_cores},
        "credit": f.credit, "notes": f.notes,
    })
}

fn candidate_json(c: &Candidate, sci: &Frame, cat: &Catalogue, radius: f64) -> Value {
    let (ra, dec) = sci.sky.to_sky(c.x, c.y);
    let pos = Position { ra, dec };
    let found = assoc::near(cat, &pos, radius);
    let covered = assoc::covered(cat, &pos);
    let status = assoc::status(cat, covered, &found);
    json!({
        "id": c.id, "sign": if c.negative { "negative" } else { "positive" },
        "meaning": if c.negative { "fainter in the science image than in the reference" } else { "brighter in the science image than in the reference" },
        "x": c.x, "y": c.y, "ra": ra, "dec": dec,
        "flux": c.flux, "flux_error": c.flux_error, "significance": c.significance,
        "significance_matched_filter_at_peak": c.matched, "significance_propagated_noise_only": c.propagated,
        "psf_chi2": c.chi2, "flags": c.flags, "invalid_share_of_stamp": c.invalid_share,
        "reference_at_place": {"psf_flux": c.reference_flux, "snr": c.reference_snr, "psf_chi2": c.reference_chi2},
        "catalogue": {"status": status, "match_radius_arcsec": radius,
            "objects": found.iter().map(assoc::json_found).collect::<Vec<_>>()},
        "status": "unchecked: a measurement of the difference, not a classification",
    })
}

pub fn warnings(a: &Analysis, extra: &[Warning]) -> Vec<Warning> {
    let mut v = a.warnings.clone();
    v.extend(extra.iter().cloned());
    v
}

pub fn json(c: &Ctx) -> Value {
    let mut doc = json!({
        "schema": SCHEMA, "version": VERSION,
        "tool": {"name": "astrocrab", "version": env!("CARGO_PKG_VERSION")},
        "status": c.status, "exit_code": c.exit,
        "sign": "difference = science - reference; a positive residual is brighter in the science image. A residual is a measurement, not an object, and an absence of residuals says nothing about what is not covered.",
        "science": frame_json(c.sci),
        "reference": {"image": frame_json(c.refr), "source": c.reference, "failure": c.reference_failure},
        "band": c.band.json(),
        "adequacy": c.adequacy.as_ref().map(|a| a.json()),
        "simulated_injection": c.injection.is_some(),
        "notes": c.notes,
        "outputs": c.outputs.iter().map(|(k, v)| json!({"kind": k, "file": v})).collect::<Vec<_>>(),
        "total_ms": c.total_ms,
        "limits": limits(),
    });
    let o = doc.as_object_mut().unwrap();
    match c.result {
        Err(r) => {
            o.insert("rejected".into(), json!({"code": r.code, "cause": r.cause, "facts": r.facts}));
            o.insert(
                "warnings".into(),
                json!(
                    c.extra_warnings
                        .iter()
                        .map(|w| json!({"code": w.code, "text": w.text, "info": w.info}))
                        .collect::<Vec<_>>()
                ),
            );
        }
        Ok(a) => {
            let w = warnings(a, &c.extra_warnings);
            o.insert(
                "warnings".into(),
                json!(w.iter().map(|w| json!({"code": w.code, "text": w.text, "info": w.info})).collect::<Vec<_>>()),
            );
            o.insert("registration".into(), a.registration.json());
            for (k, v) in a.facts.as_object().unwrap() {
                o.insert(k.clone(), v.clone());
            }
            let valid = a.d.iter().filter(|v| v.is_finite()).count();
            let pos: Vec<Value> =
                a.candidates.iter().map(|x| candidate_json(x, c.sci, c.catalogue, c.match_radius)).collect();
            let neg: Vec<Value> =
                a.negatives.iter().map(|x| candidate_json(x, c.sci, c.catalogue, c.match_radius)).collect();
            let excess = a.total_peaks.0 as i64 - a.total_peaks.1 as i64;
            o.insert("difference".into(), json!({
                "pixels": a.w * a.h, "valid_pixels": valid, "valid_fraction": valid as f64 / (a.w * a.h) as f64,
                "overlap_of_reference_with_science": a.overlap,
                "mask_bits": {"1": "no data in the science file", "2": "science saturated or around a saturated star", "4": "outside the reference", "8": "reference pixel without data", "16": "lost to the border of the convolution", "32": "too little of the window has data or inside --edge", "64": "reference interpolated bilinearly (information)"},
            }));
            o.insert("residuals".into(), json!({
                "threshold_sigma": c.threshold, "calibrated": a.unverified.is_none(),
                "calibration_unverified_because": a.unverified,
                "wording": "A residual is a pixel pattern of the difference above the threshold. It is not an object, a transient or a discovery: it can be a change in a known source, a subtraction artefact, a defect or noise.",
                "positive": a.total_peaks.0, "negative": a.total_peaks.1,
                "listed_positive": pos.len(), "listed_negative": neg.len(),
                "negative_control": {
                    "what": "The same search on the difference with its sign changed. Noise and subtraction artefacts are symmetric, so the negatives estimate how many positives they make. A negative residual is not only noise: a source that faded, moved away or was only in the reference is negative too, so negatives beyond the expectation are measurements to look at, not to dismiss.",
                    "negative_peaks": a.total_peaks.1, "positive_minus_negative": excess,
                    "gaussian_noise_expectation_one_sign": a.expected_by_noise,
                    "mean_squared_gradient_over_variance": a.gradient_lambda,
                },
                "candidates": pos, "negative_candidates": neg,
            }));
            o.insert(
                "timings_ms".into(),
                json!(a.timings.iter().map(|(k, v)| json!({"step": k, "ms": v})).collect::<Vec<_>>()),
            );
        }
    }
    let cat = c.catalogue;
    o.insert("catalogues".into(), json!({
        "status": cat.status(), "asked": cat.from, "failed": cat.failed.iter().map(|(a, b)| json!({"service": a, "reason": b})).collect::<Vec<_>>(),
        "objects_loaded": cat.objects.len(), "notes": cat.notes,
        "query": cat.query.map(|(p, r)| json!({"ra": p.ra, "dec": p.dec, "radius_arcsec": r})),
        "wording": "A catalogue association is a coincidence of positions with an object that a file or service lists, with its citation. It does not explain the residual and does not remove it; no catalogue object means nothing where a catalogue was not asked or did not answer.",
    }));
    if let Some(i) = &c.injection {
        o.insert("injection".into(), i.clone());
    }
    if let Some(s) = &c.stamps {
        o.insert("stamps".into(), s.clone());
    }
    doc
}

pub fn limits() -> Vec<&'static str> {
    vec![
        "The significance rests on the noise of the sky measured in blocks and on a single scatter calibration over the whole difference: near bright sources the real noise is larger, which is why candidates over a reference source are flagged.",
        "The default PSF kernel is global. With --spatial-psf four local kernels can be interpolated after a validation check. The detection filter and point-source flux model still use a field-wide profile.",
        "The alignment is a polynomial of the stars' offsets (a pure shift to a full affine fit by default); distortions beyond that are not modelled.",
        "Different bands are refused unless allowed; similar bands still leave a colour term. Photometric scale and background are fitted, not calibrated.",
        "A survey reference is one request around the middle of the image: where the footprint is larger, only that part is compared, and the rest is said as not compared.",
        "With too few stars in common (--trust-wcs, or fewer than --min-stars) the alignment, the PSF width and the flux scale are not verified: fluxes, significances and the sensitivity are not calibrated, and every residual is flagged scale_unverified. A scatter of the significance clearly under 1 may mean shared noise: independence and depth are then not verified.",
        "Positive and negative residuals are measurements. Catalogue coincidences are attributions to be checked; neither a residual nor the absence of one is a discovery or its refutation.",
    ]
}

fn fm(v: f64) -> String {
    if v.is_finite() { format!("{v:.3}") } else { "n/a".into() }
}

pub fn text(c: &Ctx, doc: &Value) -> String {
    let mut s = String::new();
    let p = |s: &mut String, t: String| {
        s.push_str(&t);
        s.push('\n');
    };
    p(&mut s, format!("compare: {} against {}", c.sci.name, c.refr.name));
    p(&mut s, format!("status: {} (exit {})", c.status, c.exit));
    p(&mut s, "sign: science minus reference (positive = brighter in the science image)".into());
    p(
        &mut s,
        format!(
            "science:   {}x{} px, {:.3}\"/px, filter {}, {}",
            c.sci.w,
            c.sci.h,
            c.sci.scale,
            c.sci.filter.as_deref().unwrap_or("unknown"),
            c.sci.date.map_or("no date".into(), |d| d.format("%Y-%m-%d %H:%M UT").to_string())
        ),
    );
    p(
        &mut s,
        format!(
            "reference: {}x{} px, {:.3}\"/px, filter {}, {}",
            c.refr.w,
            c.refr.h,
            c.refr.scale,
            c.refr.filter.as_deref().unwrap_or("unknown"),
            c.refr.date.map_or("no single date".into(), |d| d.format("%Y-%m-%d %H:%M UT").to_string())
        ),
    );
    p(&mut s, format!("band: {} - {}", c.band.status, c.band.text));
    if let Some(a) = &c.adequacy {
        p(&mut s, format!("reference adequacy: {}", a.level));
        a.reasons.iter().for_each(|r| p(&mut s, format!("  - {r}")));
    }
    match c.result {
        Err(r) => {
            p(&mut s, format!("REJECTED ({}): {}", r.code, r.cause));
            p(&mut s, "Nothing was compared. This says nothing about the sky.".into());
        }
        Ok(a) => {
            let g = &a.registration;
            p(
                &mut s,
                format!(
                    "registration: {} - {} in common, {} used, polynomial order {}, WCS offset {:.2} arcsec, scatter {:.3} px after the fit",
                    g.status,
                    count(g.pairs.len(), "star"),
                    g.used,
                    g.order,
                    g.wcs_offset_arcsec,
                    g.rms_after
                ),
            );
            p(
                &mut s,
                format!(
                    "PSF: stars {} px (science) and {} px (reference); the {} was blurred to {} px; kernel sum {:.4}",
                    fm(doc["psf"]["science_fwhm_pixels"].as_f64().unwrap_or(f64::NAN)),
                    fm(doc["psf"]["reference_fwhm_science_pixels"].as_f64().unwrap_or(f64::NAN)),
                    doc["psf"]["convolved"].as_str().unwrap_or("?"),
                    fm(a.target_fwhm),
                    a.kernel.sum
                ),
            );
            if doc["psf"]["spatial"]["requested"] == true {
                p(
                    &mut s,
                    format!(
                        "PSF selection: {} ({})",
                        doc["psf"]["spatial"]["selected"], doc["psf"]["spatial"]["reason"]
                    ),
                );
            }
            p(
                &mut s,
                format!(
                    "photometry: science/reference flux ratio {:.4} (kernel) and {} (star fluxes); background at the centre {}",
                    a.flux_scale_sci_over_ref,
                    fm(doc["photometry"]["flux_ratio_science_over_reference_stars"].as_f64().unwrap_or(f64::NAN)),
                    fm(doc["photometry"]["background_at_centre"].as_f64().unwrap_or(f64::NAN))
                ),
            );
            if a.same_exposure {
                p(&mut s, "SAME EXPOSURE SUSPECTED: the pixels of the two images are (nearly) the same, so the noise of the difference is not the noise of two images. The flux error and the limit below are not a sensitivity, and an empty result does not say that nothing changed over time.".into());
            }
            if let Some(why) = &a.unverified {
                p(
                    &mut s,
                    format!(
                        "CALIBRATION NOT VERIFIED: {why}. The PSF width, the flux scale, the fluxes and significances of the residuals can be biased by more than their errors, and the flux limit below is not a sensitivity. Every residual is flagged scale_unverified."
                    ),
                );
            }
            if a.noise_suppressed {
                p(&mut s, "NOISE CLEARLY SUPPRESSED: the scatter of the significance is well under 1, so the two images may share part of their noise. Their independence and the depth are not verified, and the flux limit below is not a depth.".into());
            }
            p(
                &mut s,
                format!(
                    "noise: significance scatter {:.2} (inflation {:.2} applied), systematic fraction {:.3}; flux error of a point source {:.4}, {:.1} sigma limit {:.4}",
                    doc["noise"]["significance_scatter"].as_f64().unwrap_or(f64::NAN),
                    a.inflation,
                    a.sys,
                    a.sigma_flux_typical,
                    c.threshold,
                    a.sigma_flux_typical * c.threshold as f64
                ),
            );
            p(
                &mut s,
                format!(
                    "compared: {:.1}% of the science pixels have data in both images",
                    100.0 * doc["difference"]["valid_fraction"].as_f64().unwrap_or(0.0)
                ),
            );
            p(
                &mut s,
                format!(
                    "residuals at {} sigma or more: {} positive, {} negative (negatives are the control for noise and subtraction artefacts, but a source that faded or moved away is also negative: they are not only noise)",
                    c.threshold, a.total_peaks.0, a.total_peaks.1
                ),
            );
            if a.unverified.is_some() {
                p(&mut s, "residual fluxes and significances below are NOT calibrated (flag scale_unverified).".into());
            }
            if a.candidates.is_empty() && a.same_exposure {
                p(&mut s, "no residual, as expected from two copies of one exposure: this tests nothing about changes or depth.".into());
            } else if a.candidates.is_empty() {
                p(&mut s, "no positive residual reaches the threshold. This is not a statement that nothing changed: only what lies inside the compared pixels and above the flux limit was tested.".into());
            }
            for (title, list) in [("positive", &a.candidates), ("negative", &a.negatives)] {
                for cd in list.iter().take(10) {
                    let (ra, dec) = c.sci.sky.to_sky(cd.x, cd.y);
                    let pos = Position { ra, dec };
                    let found = assoc::near(c.catalogue, &pos, c.match_radius);
                    let cat = assoc::status(c.catalogue, assoc::covered(c.catalogue, &pos), &found);
                    let mut line = format!(
                        "  {title} {}: x {:.2} y {:.2}  RA {ra:.6} Dec {dec:+.6}  flux {:.4} +- {:.4}  {:.1} sigma  chi2 {:.2}",
                        cd.id, cd.x, cd.y, cd.flux, cd.flux_error, cd.significance, cd.chi2
                    );
                    if !cd.flags.is_empty() {
                        line.push_str(&format!("  [{}]", cd.flags.join(", ")));
                    }
                    p(&mut s, line);
                    for f in found.iter().take(3) {
                        p(
                            &mut s,
                            format!(
                                "      catalogue: {} at {:.2}\" ({})",
                                crate::model::clean(&f.cat.name),
                                f.separation,
                                f.cat.sources.join(", ")
                            ),
                        );
                    }
                    if found.is_empty() && cat != "not_asked" {
                        p(&mut s, format!("      catalogue: {cat}"));
                    }
                }
            }
            for w in warnings(a, &c.extra_warnings) {
                p(&mut s, format!("{}: {} - {}", if w.info { "note" } else { "warning" }, w.code, w.text));
            }
        }
    }
    if let Some(f) = &c.reference_failure {
        p(&mut s, format!("reference: {f}"));
    }
    if let Some(i) = &c.injection {
        p(
            &mut s,
            format!(
                "INJECTION (simulated): {} injected, {} found, completeness {}, flux recovered/injected median {:.3}, spurious residuals {}",
                count(i["injected"].as_u64().unwrap_or(0) as usize, "source"),
                i["found"].as_u64().unwrap_or(0),
                i["completeness"].as_f64().map_or("n/a".into(), |v| format!("{:.2}", v)),
                i["flux_ratio_recovered_over_injected"]["median"].as_f64().unwrap_or(f64::NAN),
                i["spurious_residuals_not_injected_and_not_in_baseline"]
            ),
        );
    }
    if let Some(n) = c.injection.as_ref().and_then(|i| i["calibration_note"].as_str()) {
        p(&mut s, format!("INJECTION: calibration NOT verified: {n}"));
    }
    for (k, v) in &c.outputs {
        p(&mut s, format!("wrote {k}: {v}"));
    }
    s
}

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c if c.is_control() => String::new(),
            c => c.to_string(),
        })
        .collect()
}

/// One file, no script: a page to read and to follow links to the files that sit next to it.
pub fn html(c: &Ctx, doc: &Value, links: &[(String, String)], picture: Option<&str>) -> String {
    let mut o = String::from(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src 'self'\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>astrocrab compare</title>\n<style>body{font:15px/1.5 system-ui,sans-serif;max-width:64rem;margin:2rem auto;padding:0 1rem;color:#1b1f23}h2{margin-top:2rem;border-bottom:1px solid #d0d7de}table{border-collapse:collapse;font-size:.88rem;display:block;overflow-x:auto}td,th{border:1px solid #d0d7de;padding:.2rem .5rem;text-align:left;vertical-align:top}th{background:#f6f8fa}.notice{border-left:4px solid #bf8700;background:#fff8c5;padding:.5rem .75rem;margin:.75rem 0}.bad{border-left-color:#cf222e;background:#ffebe9}img{max-width:100%;height:auto}nav a{margin-right:1rem}</style></head><body>\n",
    );
    o.push_str(&format!("<h1>compare: {} against {}</h1>\n", esc(&c.sci.name), esc(&c.refr.name)));
    o.push_str("<nav><a href=\"#summary\">Summary</a><a href=\"#residuals\">Residuals</a><a href=\"#method\">Alignment, PSF, scale</a><a href=\"#catalogues\">Catalogues</a><a href=\"#files\">Files</a><a href=\"#limits\">Limits</a></nav>\n");
    o.push_str(&format!("<h2 id=\"summary\">Summary</h2>\n<p>Status <b>{}</b> (exit {}). Sign: difference is science minus reference; positive is brighter in the science image.</p>\n", esc(c.status), c.exit));
    o.push_str("<p class=\"notice\">A residual is a measurement of the difference. It is not an object, a transient or a discovery, and a catalogue coincidence is an attribution to check, not an explanation.</p>\n");
    o.push_str(&format!("<p>Band: <b>{}</b>. {}</p>\n", esc(c.band.status), esc(&c.band.text)));
    match c.result {
        Err(r) => o.push_str(&format!(
            "<p class=\"notice bad\">Rejected ({}): {}. Nothing was compared; this says nothing about the sky.</p>\n",
            esc(r.code),
            esc(&r.cause)
        )),
        Ok(a) => {
            for w in warnings(a, &c.extra_warnings) {
                o.push_str(&format!(
                    "<p class=\"notice{}\"><b>{}</b>: {}</p>\n",
                    if w.info { "" } else { " bad" },
                    esc(w.code),
                    esc(&w.text)
                ));
            }
            if let Some(p) = picture {
                o.push_str(&format!("<h2>Residuals</h2><p><img src=\"{}\" alt=\"science, reference, difference and significance around each residual\"></p>\n", esc(p)));
            }
            o.push_str(&format!("<h2 id=\"residuals\">Residuals at {} sigma</h2>\n<p>{} positive and {} negative (negatives are the control for noise and subtraction artefacts, but a source that faded or moved away is also negative).</p>\n", c.threshold, a.total_peaks.0, a.total_peaks.1));
            o.push_str("<table><tr><th>#</th><th>sign</th><th>x</th><th>y</th><th>RA</th><th>Dec</th><th>flux</th><th>sigma</th><th>chi2</th><th>flags</th><th>catalogue</th></tr>\n");
            for cd in a.candidates.iter().chain(&a.negatives).take(60) {
                let (ra, dec) = c.sci.sky.to_sky(cd.x, cd.y);
                let found = assoc::near(c.catalogue, &Position { ra, dec }, c.match_radius);
                let cat: Vec<String> = found
                    .iter()
                    .take(3)
                    .map(|f| {
                        format!(
                            "{} ({:.2}\", {})",
                            esc(&crate::model::clean(&f.cat.name)),
                            f.separation,
                            esc(&f.cat.sources.join(", "))
                        )
                    })
                    .collect();
                o.push_str(&format!("<tr><td>{}</td><td>{}</td><td>{:.2}</td><td>{:.2}</td><td>{ra:.6}</td><td>{dec:+.6}</td><td>{:.4} &plusmn; {:.4}</td><td>{:.1}</td><td>{:.2}</td><td>{}</td><td>{}</td></tr>\n", cd.id, if cd.negative { "negative" } else { "positive" }, cd.x, cd.y, cd.flux, cd.flux_error, cd.significance, cd.chi2, esc(&cd.flags.join(", ")), cat.join("; ")));
            }
            o.push_str("</table>\n");
            o.push_str("<h2 id=\"method\">Alignment, PSF and scale</h2>\n<pre>");
            o.push_str(&esc(&serde_json::to_string_pretty(&json!({"registration": doc["registration"], "psf": doc["psf"], "photometry": doc["photometry"], "noise": doc["noise"], "sensitivity": doc["sensitivity"]})).unwrap_or_default()));
            o.push_str("</pre>\n");
        }
    }
    o.push_str(&format!(
        "<h2 id=\"catalogues\">Catalogues</h2>\n<p>Status: {}. Asked: {}. Failed: {}.</p>\n",
        esc(c.catalogue.status()),
        esc(&c.catalogue.from.join("; ")),
        esc(&c.catalogue.failed.iter().map(|(a, b)| format!("{a}: {b}")).collect::<Vec<_>>().join("; "))
    ));
    o.push_str("<h2 id=\"files\">Files</h2>\n<ul>\n");
    for (k, v) in links {
        o.push_str(&format!("<li>{}: <a href=\"{}\">{}</a></li>\n", esc(k), esc(v), esc(v)));
    }
    o.push_str("</ul>\n<h2 id=\"limits\">Limits</h2>\n<ul>\n");
    for l in limits() {
        o.push_str(&format!("<li>{}</li>\n", esc(l)));
    }
    o.push_str("</ul>\n</body></html>\n");
    o
}

/// A picture of the residuals: for each, the science image, the reference, the difference and the significance.
pub fn montage(c: &Ctx, a: &Analysis, list: &[&Candidate], half: usize) -> Option<Vec<u8>> {
    if list.is_empty() {
        return None;
    }
    let n = 2 * half + 1;
    let zoom = (200 / n).max(1);
    let side = n * zoom;
    let (margin, label) = (6usize, 24usize);
    let cols = 4;
    let (width, height) = (cols * side + (cols + 1) * margin, list.len() * (side + label) + margin);
    let mut canvas = Canvas { width, height, points: vec![[18, 18, 24]; width * height] };
    let (w, h) = (a.w, a.h);
    let get = |src: &[f32], x0: i64, y0: i64| -> Vec<f32> {
        let mut v = vec![f32::NAN; n * n];
        for j in 0..n {
            for i in 0..n {
                let (x, y) = (x0 + i as i64, y0 + j as i64);
                if x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                    v[j * n + i] = src[y as usize * w + x as usize];
                }
            }
        }
        v
    };
    for (row, cd) in list.iter().enumerate() {
        let (x0, y0) = (cd.x.round() as i64 - 1 - half as i64, cd.y.round() as i64 - 1 - half as i64);
        let top = margin + row * (side + label);
        canvas.write(
            margin,
            top,
            &format!(
                "{} {} at {:.1},{:.1}  {:.1} sigma",
                if cd.negative { "negative" } else { "positive" },
                cd.id,
                cd.x,
                cd.y,
                cd.significance
            ),
            [235, 235, 235],
        );
        let panels: [(&str, Vec<f32>, bool); 4] = [
            ("science", get(&c.sci.px, x0, y0), false),
            ("reference", get(&a.reference_aligned, x0, y0), false),
            ("difference", get(&a.d, x0, y0), true),
            ("significance", get(&a.z, x0, y0), true),
        ];
        for (col, (name, v, signed)) in panels.iter().enumerate() {
            let left = margin + col * (side + margin);
            let tn = tone(v);
            let scale = {
                let mut f: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
                f.sort_by(f32::total_cmp);
                let m = f.get(f.len() / 2).copied().unwrap_or(0.0);
                let q: Vec<f32> = f.iter().map(|x| (x - m).abs()).collect();
                let mut q = q;
                q.sort_by(f32::total_cmp);
                (m, (q.get(q.len() / 2).copied().unwrap_or(1.0) * 1.4826).max(1e-9))
            };
            for j in 0..side {
                for i in 0..side {
                    let val = v[(j / zoom) * n + i / zoom];
                    let colour = if !val.is_finite() {
                        if (i + j) / 6 % 2 == 0 { [120, 40, 40] } else { [70, 20, 24] }
                    } else if *signed {
                        let (m, s) = scale;
                        let (lim, x) = if *name == "significance" { (6.0, val) } else { (8.0 * s, val - m) };
                        let t = (x / lim).clamp(-1.0, 1.0);
                        let g = (128.0 + 127.0 * t) as u8;
                        [g, g, g]
                    } else {
                        tn.as_ref().map_or([0, 0, 0], |t| [t.grey(val); 3])
                    };
                    canvas.points[(top + label + j) * width + left + i] = colour;
                }
            }
            canvas.write(left + 2, top + label + side - 14, name, [60, 230, 120]);
        }
    }
    canvas.png().ok()
}
