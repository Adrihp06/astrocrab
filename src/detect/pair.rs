//! A second opinion on a compact island with just one surviving maximum.
//! The existing Gaussian matched filter already contains the dot product
//! against a unit-norm stellar template at every possible integer centre.
use super::{Blob, Limits, Peak};

pub(super) fn resolve(blob: &Blob, fine: &[f32], sigma: f64, limits: &Limits, top: f32) -> Option<[Peak; 2]> {
    let n = blob.values.len();
    if !(1.0..=4.0).contains(&sigma)
        || !(12.0..=150.0).contains(&top)
        || n > 512
        || n / 2 < limits.pixels
        || fine.iter().any(|&v| !v.is_finite() || v == f32::MAX)
    {
        return None;
    }
    // Only try elongated footprints. Avoid a quadratic search in crowded fields.
    let mut weight = 0.;
    let (mut x, mut y, mut xx, mut xy, mut yy) = (0., 0., 0., 0., 0.);
    let (x0, y0) = blob.pixels().next()?;
    for ((i, j), v) in blob.pixels().zip(&blob.values) {
        let u = i as f64 - x0 as f64;
        let vpos = j as f64 - y0 as f64;
        let w = f64::from(*v - limits.floor);
        weight += w;
        x += u * w;
        y += vpos * w;
        xx += u * u * w;
        xy += u * vpos * w;
        yy += vpos * vpos * w;
    }
    if weight <= 0. {
        return None;
    }
    xx -= x * x / weight;
    xy -= x * y / weight;
    yy -= y * y / weight;
    if (xx - yy).hypot(2. * xy) < 0.18 * (xx + yy) {
        return None;
    }
    // For normalized templates a,b separated by d their overlap is
    // exp(-d²/(4 sigma²)). Solve their two-amplitude least-squares fit.
    let mut best = None;
    let mut quality = f64::from(top).powi(2) + 36.;
    let candidates: Vec<_> = blob
        .pixels()
        .zip(&blob.values)
        .zip(fine)
        .filter_map(|(((x, y), &value), &h)| {
            (value >= limits.peak && h > 3.).then_some((Peak { x, y, value, pixels: 0 }, h))
        })
        .collect();
    if candidates.len() > 128 {
        return None;
    }
    for (i, &(a, ha)) in candidates.iter().enumerate() {
        for &(b, hb) in &candidates[..i] {
            let dx = a.x as f64 - b.x as f64;
            let dy = a.y as f64 - b.y as f64;
            let d2 = (dx * dx + dy * dy) / sigma.powi(2);
            if !(5.76..=20.25).contains(&d2) {
                continue;
            }
            let r = (-0.25 * d2).exp();
            let (u, v) = (a.value as f64, b.value as f64);
            let low = (u.min(v) - r * u.max(v)) / (1. - r * r).sqrt();
            if low < 6.0_f64.max(limits.peak as f64) {
                continue;
            }
            let score = u.max(v).powi(2) + low * low;
            if score > quality {
                quality = score;
                best = Some((a, b, ha.min(hb)));
            }
        }
    }
    let (mut a, mut b, low) = best?;
    // A broad single source can also fit two templates. Require a real dip
    // at the midpoint on the less smoothed image and support on both sides.
    let midx = (a.x as f64 + b.x as f64) * 0.5;
    let midy = (a.y as f64 + b.y as f64) * 0.5;
    let mut dip = None;
    for ((x, y), &h) in blob.pixels().zip(fine) {
        let dist = |p: Peak| x.abs_diff(p.x).pow(2) as u64 + y.abs_diff(p.y).pow(2) as u64;
        if dist(a) < dist(b) {
            a.pixels += 1;
        } else {
            b.pixels += 1;
        }
        if (x as f64 - midx).abs() <= 0.5 && (y as f64 - midy).abs() <= 0.5 {
            dip = Some(dip.map_or(h, |old: f32| old.max(h)));
        }
    }
    if low - dip? < 1.0 || (a.pixels.min(b.pixels) as usize) < limits.pixels {
        return None;
    }
    Some([b, a])
}
