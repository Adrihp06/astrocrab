//! Optional smooth PSF changes. Four local stamp fits are interpolated
//! between quadrant centres. All four have the global photometric sum.
use super::{
    conv, par,
    psfmatch::{self, Kernel},
};
use serde_json::{Value, json};

pub struct Trial {
    pub image: Vec<f32>,
    pub report: Value,
    pub used: bool,
    pub reserved: bool,
}

fn scatter(model: &[f32], target: &[f32], w: usize, h: usize, centre: (f64, f64), radius: usize) -> Option<f64> {
    let (x, y) = (centre.0.round() as usize, centre.1.round() as usize);
    let rim = radius + 3;
    if x < rim || y < rim || x + rim >= w || y + rim >= h {
        return None;
    }
    let mut sky = vec![];
    let mut offset = vec![];
    let mut samples = vec![];
    for j in y - rim..=y + rim {
        for i in x - rim..=x + rim {
            let at = j * w + i;
            let (a, b) = (model[at] as f64, target[at] as f64);
            if !(a.is_finite() && b.is_finite()) {
                continue;
            }
            let d2 = x.abs_diff(i).pow(2) + y.abs_diff(j).pow(2);
            if d2 <= radius * radius {
                samples.push((a, b));
            } else if d2 >= (rim - 1).pow(2) {
                sky.push(b);
                offset.push(b - a);
            }
        }
    }
    if samples.len() < 2 * radius * radius || offset.len() < 24 {
        return None;
    }
    let (bg, delta) = (par::median(&mut sky), par::median(&mut offset));
    let (mut signal, mut residual) = (0., 0.);
    for (a, b) in samples {
        signal += (b - bg).powi(2);
        residual += (b - a - delta).powi(2);
    }
    (signal > 0.).then(|| (residual / signal).sqrt()).filter(|v| v.is_finite())
}

pub fn trial(
    src: &[f32],
    target: &[f32],
    w: usize,
    h: usize,
    fit: &[(f64, f64)],
    validation: &[(f64, f64)],
    noise: (f64, f64),
    width: f64,
    k: &Kernel,
    threads: usize,
    request: bool,
    verified: bool,
) -> Trial {
    let global = conv::kernel(src, w, h, &psfmatch::taps_f32(k), k.half, threads);
    let fallback = |reason: &str| json!({"selected":"global","requested":request,"reason":reason});
    if !request || !verified || validation.len() < 12 || fit.len() < 32 {
        let reason = if !request {
            "not_requested"
        } else if !verified {
            "unverified_alignment_or_scale"
        } else {
            "too_few_stars"
        };
        return Trial { image: global, report: fallback(reason), used: false, reserved: false };
    }
    let mut groups: [Vec<(f64, f64)>; 4] = Default::default();
    for &(x, y) in fit {
        groups[usize::from(x >= 0.5 * w as f64) + 2 * usize::from(y >= 0.5 * h as f64)].push((x, y));
    }
    let mut kernels: [Vec<f32>; 4] = Default::default();
    let mut descriptions = vec![];
    for (i, g) in groups.iter().enumerate() {
        if g.len() < 8 {
            return Trial { image: global, report: fallback("too_few_in_quadrant"), used: false, reserved: false };
        }
        // A quadrant has fewer stars and the blurred inputs can be nearly
        // collinear. Penalize tap energy at 1% of the mean normal diagonal.
        let Ok(local) = psfmatch::fit(src, target, w, h, g, noise, width, k.half, threads, 0.01) else {
            return Trial { image: global, report: fallback("local_kernel_failed"), used: false, reserved: false };
        };
        let norm = local.taps.iter().map(|t| t.abs()).sum::<f64>() / local.sum;
        if local.stars_used < 6
            || !(0.7..=1.3).contains(&(local.sum / k.sum))
            || !(0.99..=3.0).contains(&norm)
            || local.shift.0.hypot(local.shift.1) > 1.5
        {
            let mut status = fallback("unstable_local_kernel");
            status["failed_quadrant"] = json!({"quadrant":i+1, "stars":local.stars_used, "sum_ratio":local.sum/k.sum, "absolute_over_signed_weight":norm,"shift_px":[local.shift.0,local.shift.1]});
            return Trial { image: global, report: status, used: false, reserved: false };
        }
        descriptions.push(json!({"quadrant":i+1,"stars":local.stars_used,"width_px":local.width,
            "original_sum":local.sum,"absolute_over_signed_weight":norm,"shift_px":[local.shift.0,local.shift.1]}));
        kernels[i] = local.taps.iter().map(|t| (t * k.sum / local.sum) as f32).collect();
    }
    let local = conv::spatial(src, w, h, &kernels, k.half, threads);
    // Odd-numbered validation stars decide between models. The other
    // half stays untouched for the systematic-error estimate.
    let radius = (width * 1.35).ceil().clamp(3., 16.) as usize;
    let mut base = vec![];
    let mut candidate = vec![];
    for &p in validation.iter().step_by(2) {
        if let (Some(a), Some(b)) =
            (scatter(&global, target, w, h, p, radius), scatter(&local, target, w, h, p, radius))
        {
            base.push(a);
            candidate.push(b);
        }
    }
    if base.len() < 6 {
        return Trial { image: global, report: fallback("too_few_validation_stamps"), used: false, reserved: false };
    }
    let summarize = |v: &mut [f64]| {
        v.sort_by(f64::total_cmp);
        let q = v[(v.len() * 9).div_ceil(10) - 1];
        let mid = v.len() / 2;
        (if v.len().is_multiple_of(2) { 0.5 * (v[mid - 1] + v[mid]) } else { v[mid] }, q)
    };
    let (a, aq) = summarize(&mut base);
    let (b, bq) = summarize(&mut candidate);
    let worst = candidate.last().copied().unwrap_or(f64::INFINITY);
    let structure = bq > 0.15 || worst > 0.25;
    let used = !structure && b < 0.90 * a && bq <= 1.10 * aq;
    let report = json!({
        "selected":if used {"bilinear_quadrants"}else{"global"},"requested":true,
        "reason":if used {"smaller_validation_residuals"}else if structure {"large_validation_residuals"}else{"insufficient_validation_gain"},
        "validation_stars":base.len(),"quadrants":descriptions,
        "unit":"rms_residual_over_rms_signal","global_median":a,"local_median":b,
        "global_p90":aq,"local_p90":bq,"local_max":worst,"photometric_sum":k.sum
    });
    Trial { image: if used { local } else { global }, report, used, reserved: used }
}
