//! Fake sources added to the science pixels, in memory, to measure what the comparison finds. The file is never touched.
use super::analysis::{Analysis, Candidate, mbit};
use super::par;
use super::psf::Psf;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Injected {
    /// 0-based pixel
    pub x: f64,
    pub y: f64,
    pub flux: f64,
    /// The signal to noise it was asked to have, if it was chosen so
    pub snr: Option<f64>,
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> f64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

/// Adds the sources to the pixels with the PSF.
pub fn apply(px: &mut [f32], w: usize, h: usize, psf: &Psf, list: &[Injected]) {
    let r = psf.half as i64;
    for s in list {
        let (ix, iy) = (s.x.round() as i64, s.y.round() as i64);
        for j in iy - r..=iy + r {
            for i in ix - r..=ix + r {
                if i < 0 || j < 0 || i >= w as i64 || j >= h as i64 {
                    continue;
                }
                let v = &mut px[j as usize * w + i as usize];
                if v.is_finite() {
                    *v += (s.flux * psf.at(i as f64 - s.x, j as f64 - s.y)) as f32;
                }
            }
        }
    }
}

/// `n` places at random on pixels that the baseline comparison has data for, away from the border, from each other and
/// from the residuals that were already there. The flux of each is `snr` times the error of a flux at that place.
pub fn place(n: usize, seed: u64, snr: (f64, f64), base: &Analysis, fwhm: f64) -> Vec<Injected> {
    let (w, h) = (base.w, base.h);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut out: Vec<Injected> = vec![];
    let apart = 8.0 * fwhm;
    let margin = (4.0 * fwhm).ceil();
    let mut tries = 0;
    while out.len() < n && tries < 20_000 {
        tries += 1;
        let (x, y) = (
            margin + rng.next() * (w as f64 - 1.0 - 2.0 * margin),
            margin + rng.next() * (h as f64 - 1.0 - 2.0 * margin),
        );
        let i = y.round() as usize * w + x.round() as usize;
        let near_bad = (-(margin as i64)..=margin as i64).step_by(2).any(|dy| {
            (-(margin as i64)..=margin as i64).step_by(2).any(|dx| {
                let k = (y.round() as i64 + dy) as usize * w + (x.round() as i64 + dx) as usize;
                base.mask[k] & !mbit::REF_SOFT != 0 || !base.filtered.sigma[k].is_finite()
            })
        });
        if near_bad || base.mask[i] != 0 && base.mask[i] != mbit::REF_SOFT {
            continue;
        }
        if out.iter().any(|o| (o.x - x).hypot(o.y - y) < apart)
            || base.candidates.iter().chain(&base.negatives).any(|c| (c.x - 1.0 - x).hypot(c.y - 1.0 - y) < apart / 2.0)
        {
            continue;
        }
        // Log-uniform in signal to noise.
        let s = (snr.0.ln() + rng.next() * (snr.1.ln() - snr.0.ln())).exp();
        let sigma = base.filtered.sigma[i] as f64 * base.inflation;
        out.push(Injected { x, y, flux: s * sigma, snr: Some(s) });
    }
    out
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub injected: Injected,
    pub found: Option<usize>,
    pub recovered_flux: Option<f64>,
    pub recovered_error: Option<f64>,
    pub recovered_significance: Option<f64>,
    pub offset_px: Option<f64>,
    /// Significance of the matched filter at the injected place, found or not
    pub at_place: f64,
    pub on_reference_source: bool,
}

pub struct Scored {
    pub outcomes: Vec<Outcome>,
    /// Residuals of the injected run that are not an injection and were not in the baseline either
    pub spurious: Vec<Candidate>,
    pub baseline: usize,
}

pub fn score(list: &[Injected], run: &Analysis, base: &Analysis, tol: f64) -> Scored {
    let w = run.w;
    let mut used = vec![false; run.candidates.len()];
    let mut outcomes = vec![];
    for s in list {
        let i = (s.y.round() as usize).min(run.h - 1) * w + (s.x.round() as usize).min(w - 1);
        let mut best: Option<(usize, f64)> = None;
        for (k, c) in run.candidates.iter().enumerate() {
            let d = (c.x - 1.0 - s.x).hypot(c.y - 1.0 - s.y);
            if d <= tol && best.is_none_or(|b| d < b.1) {
                best = Some((k, d));
            }
        }
        let c = best.map(|b| (&run.candidates[b.0], b.1));
        if let Some((k, _)) = best {
            used[k] = true;
        }
        outcomes.push(Outcome {
            injected: s.clone(),
            found: best.map(|b| b.0 + 1),
            recovered_flux: c.map(|c| c.0.flux),
            recovered_error: c.map(|c| c.0.flux_error),
            recovered_significance: c.map(|c| c.0.significance),
            offset_px: c.map(|c| c.1),
            at_place: run.z[i] as f64,
            on_reference_source: c.is_some_and(|c| c.0.flags.contains(&"on_reference_source")),
        });
    }
    let spurious = run
        .candidates
        .iter()
        .enumerate()
        .filter(|(k, c)| !used[*k] && !base.candidates.iter().any(|b| (b.x - c.x).hypot(b.y - c.y) < tol + 1.0))
        .map(|(_, c)| c.clone())
        .collect();
    Scored { outcomes, spurious, baseline: base.candidates.len() }
}

/// Completeness by signal to noise: (low, high, injected, found).
pub fn bins(o: &[Outcome]) -> Vec<(f64, f64, usize, usize)> {
    let edges = [0.0, 5.0, 7.0, 10.0, 20.0, 50.0, f64::INFINITY];
    edges
        .windows(2)
        .map(|e| {
            let inside: Vec<&Outcome> =
                o.iter().filter(|x| x.injected.snr.is_some_and(|s| s >= e[0] && s < e[1])).collect();
            (e[0], e[1], inside.len(), inside.iter().filter(|x| x.found.is_some()).count())
        })
        .filter(|b| b.2 > 0)
        .collect()
}

pub fn json(s: &Scored, tol: f64, seed: Option<u64>, threshold: f32) -> Value {
    let found: Vec<&Outcome> = s.outcomes.iter().filter(|o| o.found.is_some()).collect();
    let ratios: Vec<f64> = found.iter().filter_map(|o| Some(o.recovered_flux? / o.injected.flux)).collect();
    let pulls: Vec<f64> =
        found.iter().filter_map(|o| Some((o.recovered_flux? - o.injected.flux) / o.recovered_error?)).collect();
    let (rm, rs) = par::robust(&ratios);
    let (pm, ps) = par::robust(&pulls);
    let offsets: Vec<f64> = found.iter().filter_map(|o| o.offset_px).collect();
    let mut o2 = offsets.clone();
    json!({
        "simulated": true,
        "note": "fake sources were added to the science pixels in memory; every product of this run that carries them says so",
        "seed": seed, "threshold": threshold, "match_tolerance_pixels": tol,
        "injected": s.outcomes.len(), "found": found.len(),
        "completeness": if s.outcomes.is_empty() { Value::Null } else { json!(found.len() as f64 / s.outcomes.len() as f64) },
        "completeness_by_snr": bins(&s.outcomes).iter().map(|b| json!({"snr_from": b.0, "snr_to": if b.1.is_finite() { json!(b.1) } else { Value::Null }, "injected": b.2, "found": b.3})).collect::<Vec<_>>(),
        "flux_ratio_recovered_over_injected": {"median": rm, "robust_scatter": rs, "n": ratios.len()},
        "flux_pull": {"median": pm, "robust_scatter": ps, "note": "(recovered - injected) / error; scatter near 1 says the errors are right"},
        "position_offset_pixels": {"median": par::median(&mut o2), "max": offsets.iter().cloned().fold(0.0, f64::max)},
        "baseline_residuals_without_injection": s.baseline,
        "spurious_residuals_not_injected_and_not_in_baseline": s.spurious.len(),
        "sources": s.outcomes.iter().map(|o| json!({
            "x": o.injected.x + 1.0, "y": o.injected.y + 1.0, "flux": o.injected.flux, "snr_asked": o.injected.snr,
            "found": o.found.is_some(), "residual": o.found, "recovered_flux": o.recovered_flux, "recovered_error": o.recovered_error,
            "recovered_significance": o.recovered_significance, "offset_pixels": o.offset_px,
            "significance_at_place": o.at_place, "on_reference_source": o.on_reference_source,
        })).collect::<Vec<_>>(),
    })
}
