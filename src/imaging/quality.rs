//! Measured point-source width and a separate score for extended targets.
//! Neither measurement is a Strehl ratio or an estimate of angular resolution.
use crate::compare::par::{median, robust};

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Psf {
    pub(crate) fwhm_px: f64,
    pub(crate) scatter_px: f64,
    pub(crate) stars: usize,
}

// Half-height crossings along detector axes. The peak and local sky are
// measured for each object. Reject neighbours, truncated cuts and plateaus.
fn width(p: &[f32], i: usize, w: usize, noise: f64) -> Option<f64> {
    let v = |j| f64::from(p[j]);
    let mut annulus = [0.; 64];
    for j in 0..16 {
        annulus[4 * j] = v(i - 8 * w - 8 + j);
        annulus[4 * j + 1] = v(i + 8 * w - 7 + j);
        annulus[4 * j + 2] = v(i - 8 * w + 8 + w * j);
        annulus[4 * j + 3] = v(i - 7 * w - 8 + w * j);
    }
    if !annulus.iter().all(|v| v.is_finite()) {
        return None;
    }
    let sky = median(&mut annulus);
    let peak = v(i) - sky;
    if peak <= 12. * noise || peak <= 0. {
        return None;
    }
    // For non-central peaks interpolate the logarithm along each profile.
    // A Gaussian crossing then varies little with the sub-pixel phase.
    let axis = |step: usize| -> Option<f64> {
        let l = ((v(i - step) - sky) / peak).ln();
        let r = ((v(i + step) - sky) / peak).ln();
        if !l.is_finite() || !r.is_finite() || l + r >= -0.02 {
            return None;
        }
        let log_half = -(r - l).powi(2) / (8. * (l + r)) - std::f64::consts::LN_2;
        let level = log_half.exp();
        let cross = |back: bool| -> Option<f64> {
            let mut last = 1.;
            for j in 1..=7 {
                let t = if back { i - j * step } else { i + j * step };
                let a = (v(t) - sky) / peak;
                if !a.is_finite() || a > last + 0.1 {
                    return None;
                }
                if a < level {
                    let frac = if a > 0. {
                        let f = (log_half - last.ln()) / (a.ln() - last.ln());
                        // Quadratic interpolation of log intensity between
                        // crossing neighbours using the measured curvature.
                        let curve = (l + r) / 2.;
                        let mut x = f;
                        for _ in 0..3 {
                            let slope = a.ln() - last.ln() + curve * (2. * x - 1.);
                            if slope.abs() < 1e-8 {
                                break;
                            }
                            x -= (last.ln() + (a.ln() - last.ln()) * x + curve * x * (x - 1.) - log_half) / slope;
                        }
                        if (0.0..=1.0).contains(&x) { x } else { f }
                    } else {
                        (last - level) / (last - a)
                    };
                    return Some(j as f64 - 1. + frac);
                }
                last = a;
            }
            None
        };
        Some(cross(false)? + cross(true)?)
    };
    let (a, b) = (axis(1)?, axis(w)?);
    let f = (a * b).sqrt();
    if !(1.45..=9.0).contains(&f) || a.max(b) > 1.3 * a.min(b) {
        return None;
    }
    for y in 0..=16 {
        for x in 0..=16 {
            let j = i - 8 * w - 8 + y * w + x;
            let distance = (x as f64 - 8.).hypot(y as f64 - 8.);
            if !p[j].is_finite() || p[j] > p[i] || (distance > f.max(3.) && v(j) - sky > 0.25 * peak) {
                return None;
            }
        }
    }
    Some(f)
}

pub(crate) fn psf(p: &[f32], w: usize, level: (f64, f64), saturation: Option<f32>) -> Result<Psf, String> {
    let (sky, noise) = level;
    let h = p.len() / w;
    let mut widths = Vec::new();
    if w >= 17 && h >= 17 {
        for y in 8..h - 8 {
            for x in 8..w - 8 {
                let i = y * w + x;
                let v = p[i];
                if !v.is_finite()
                    || f64::from(v) <= sky + 12. * noise
                    || saturation.is_some_and(|s| v >= s)
                    || [i - w - 1, i - w, i - w + 1, i - 1].into_iter().any(|j| p[j] >= v)
                    || [i + w - 1, i + w, i + w + 1, i + 1].into_iter().any(|j| p[j] > v)
                {
                    continue;
                }
                if let Some(f) = width(p, i, w, noise) {
                    widths.push(f);
                }
            }
        }
    }
    let err = "automatic PSF needs at least three isolated, round, unsaturated stars with consistent widths. Use a measured --fwhm";
    if widths.len() < 3 {
        return Err(err.into());
    }
    let (m, s) = robust(&widths);
    widths.retain(|f| (f - m).abs() <= (3. * s).max(0.15 * m));
    let (f, scatter) = robust(&widths);
    if widths.len() < 3 || scatter > 0.25 * f || !f.is_finite() {
        return Err(err.into());
    }
    Ok(Psf { fwhm_px: f, scatter_px: scatter, stars: widths.len() })
}

/// Noise-subtracted gradient power for a disk or a stellar field. Reject
/// single-pixel impulses with a 3x3 median before evaluating local differences.
pub(super) fn edge_score(p: &[f32], w: usize, level: (f64, f64)) -> Option<f64> {
    let (sky, noise) = level;
    let h = p.len() / w;
    if w < 5 || h < 5 {
        return None;
    }
    let mut prev = vec![f64::NAN; w];
    let (mut signal, mut grad, mut count) = (0., 0., 0);
    for y in 1..h - 1 {
        let mut left = f64::NAN;
        for (x, previous) in prev.iter_mut().enumerate().take(w - 1).skip(1) {
            let i = y * w + x;
            let above = *previous;
            let mut level = 0.;
            if f64::from(p[i]) > sky + 3. * noise || above > 0. || left > 0. {
                let mut patch = [
                    p[i - w - 1],
                    p[i - w],
                    p[i - w + 1],
                    p[i - 1],
                    p[i],
                    p[i + 1],
                    p[i + w - 1],
                    p[i + w],
                    p[i + w + 1],
                ];
                if patch.iter().all(|v| v.is_finite()) {
                    level = (f64::from(*patch.select_nth_unstable_by(4, f32::total_cmp).1) - sky - 3. * noise).max(0.);
                } else {
                    level = f64::NAN;
                }
            }
            if level.is_finite() {
                if level > 0. {
                    signal += level * level;
                    count += 1;
                }
                for v in [left, above] {
                    if v.is_finite() {
                        grad += ((level - v).powi(2) - noise * noise).max(0.);
                    }
                }
            }
            left = level;
            *previous = level;
        }
    }
    if signal > 0. && grad > 0. && count >= 16 { Some(grad / signal) } else { None }
}
