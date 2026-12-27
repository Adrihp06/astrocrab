//! Matching the PSF and the photometric scale of one image to the other. A Gaussian takes most of the difference of
//! seeing, and a kernel of free pixels, solved by least squares on the stars, takes the rest: the shape, the sub-pixel
//! shift that is left and the flux ratio (the sum of the kernel).
use super::par;

#[derive(Debug, Clone)]
pub struct Kernel {
    pub half: usize,
    /// Row by row, `(2 half + 1)^2` numbers; its sum is the flux ratio
    pub taps: Vec<f64>,
    pub sum: f64,
    pub stars_used: usize,
    pub stars_rejected: usize,
    /// Equivalent width (FWHM, pixels) of the kernel by its second moments, and its centre of light off the middle
    pub width: f64,
    pub shift: (f64, f64),
    /// Reduced chi squared of the stars, median
    pub chi2: f64,
}

fn cholesky_solve(mut m: Vec<f64>, n: usize, v: &[f64]) -> Option<Vec<f64>> {
    for i in 0..n {
        for j in 0..=i {
            let mut s = m[i * n + j];
            for k in 0..j {
                s -= m[i * n + k] * m[j * n + k];
            }
            if i == j {
                if s <= 0.0 {
                    return None;
                }
                m[i * n + i] = s.sqrt();
            } else {
                m[i * n + j] = s / m[j * n + j];
            }
        }
    }
    let mut y = vec![0.0; n];
    for i in 0..n {
        let s: f64 = (0..i).map(|k| m[i * n + k] * y[k]).sum();
        y[i] = (v[i] - s) / m[i * n + i];
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| m[k * n + i] * x[k]).sum();
        x[i] = (y[i] - s) / m[i * n + i];
    }
    Some(x)
}

/// A pixel of the target can be used if it has data and so has everything the kernel reaches from it in the other image.
fn usable_at(a: &[f32], b: &[f32], w: usize, i: usize, j: usize, half: usize) -> bool {
    b[j * w + i].is_finite()
        && (j - half..=j + half).all(|jj| a[jj * w + i - half..=jj * w + i + half].iter().all(|v| v.is_finite()))
}

/// Copy of `img` where an isolated pixel without data takes the mean of its neighbours that have data (5x5): the kernel is
/// fitted as if the few holes inside the stars were not there, instead of dropping the brightest pixels or reading zeros.
fn filled(img: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = img.to_vec();
    for y in 2..h.saturating_sub(2) {
        for x in 2..w.saturating_sub(2) {
            if img[y * w + x].is_finite() {
                continue;
            }
            let (mut s, mut n) = (0.0f32, 0u32);
            for yy in y - 2..=y + 2 {
                for xx in x - 2..=x + 2 {
                    let v = img[yy * w + xx];
                    if v.is_finite() {
                        s += v;
                        n += 1;
                    }
                }
            }
            if n >= 12 {
                out[y * w + x] = s / n as f32;
            }
        }
    }
    out
}

fn rim_median(img: &[f32], w: usize, cx: usize, cy: usize, r: usize) -> Option<f64> {
    let mut v = vec![];
    for dy in -(r as i64)..=r as i64 {
        for dx in -(r as i64)..=r as i64 {
            if dx.abs().max(dy.abs()) as usize >= r.saturating_sub(1) {
                let p = img[(cy as i64 + dy) as usize * w + (cx as i64 + dx) as usize];
                if p.is_finite() {
                    v.push(p as f64);
                }
            }
        }
    }
    (v.len() >= 12).then(|| par::median(&mut v))
}

struct Acc {
    m: Vec<f64>,
    v: Vec<f64>,
    yy: f64,
    n: usize,
}

/// Fits the kernel that makes `a` (already blurred by a Gaussian) look like `b`, on the stars at `stars` (pixels, 0-based).
/// `noise` are the noise of `b` and of `a` in the same units, and `target` the width of the stars of `b`, in pixels.
pub fn fit(
    a: &[f32],
    b: &[f32],
    w: usize,
    h: usize,
    stars: &[(f64, f64)],
    noise: (f64, f64),
    target: f64,
    half: usize,
    threads: usize,
    regularization: f64,
) -> Result<Kernel, String> {
    let side = 2 * half + 1;
    let n = side * side;
    let a_filled = filled(a, w, h);
    let a = &a_filled[..];
    let rs = ((1.6 * target).ceil() as usize).max(4);
    let reach = rs + half;
    let mut ok: Vec<(usize, usize)> = vec![];
    let (mut near_border, mut too_empty) = (0, 0);
    for (x, y) in stars {
        let (cx, cy) = (x.round() as i64, y.round() as i64);
        let r = reach as i64 + 1;
        if cx < r || cy < r || cx + r >= w as i64 || cy + r >= h as i64 {
            near_border += 1;
            continue;
        }
        let (cx, cy) = (cx as usize, cy as usize);
        // The core of the star must be whole in both images; elsewhere a pixel without data is left out (in the target) or
        // taken as the sky (in the image that is convolved).
        let ring = |c: i64| -> usize {
            (-c..=c)
                .flat_map(|dy| (-c..=c).map(move |dx| (dx, dy)))
                .filter(|&(dx, dy)| {
                    let k = (cy as i64 + dy) as usize * w + (cx as i64 + dx) as usize;
                    a[k].is_finite() && b[k].is_finite()
                })
                .count()
        };
        let core = (1.0 * target).ceil() as i64;
        let whole_core = ring(1) == 9 && ring(core) as f64 >= 0.8 * ((2 * core + 1) * (2 * core + 1)) as f64;
        let usable = (cy - rs..=cy + rs)
            .flat_map(|j| (cx - rs..=cx + rs).map(move |i| (i, j)))
            .filter(|&(i, j)| b[j * w + i].is_finite())
            .count();
        if whole_core
            && usable as f64 >= 0.6 * ((2 * rs + 1) * (2 * rs + 1)) as f64
            && rim_median(a, w, cx, cy, reach).is_some()
            && rim_median(b, w, cx, cy, reach).is_some()
        {
            ok.push((cx, cy));
        } else {
            too_empty += 1;
        }
    }
    ok.truncate(120);
    if ok.len() < 4 {
        return Err(format!(
            "only {} of {} stars have stamps with enough data to fit the kernel on ({near_border} too near the border, {too_empty} with too many pixels without data): at least 4 are needed",
            ok.len(),
            stars.len()
        ));
    }
    let mut keep = vec![true; ok.len()];
    let mut taps = vec![];
    let mut chi = vec![f64::NAN; ok.len()];
    for _round in 0..4 {
        let accs =
            par::map(threads, &ok.iter().zip(&keep).map(|(s, k)| (*s, *k)).collect::<Vec<_>>(), |&((cx, cy), k)| {
                let mut acc = Acc { m: vec![0.0; n * n], v: vec![0.0; n], yy: 0.0, n: 0 };
                if !k {
                    return acc;
                }
                let (Some(ba), Some(bb)) = (rim_median(a, w, cx, cy, reach), rim_median(b, w, cx, cy, reach)) else {
                    return acc;
                };
                let (mut sa, mut sb) = (0.0, 0.0);
                for j in cy - rs..=cy + rs {
                    for i in cx - rs..=cx + rs {
                        if usable_at(a, b, w, i, j, half) {
                            sa += a[j * w + i] as f64 - ba;
                            sb += b[j * w + i] as f64 - bb;
                        }
                    }
                }
                let ratio = if sa.abs() > 0.0 { (sb / sa).abs().max(1e-3) } else { 1.0 };
                let mut row = vec![0.0f64; n];
                for j in cy - rs..=cy + rs {
                    for i in cx - rs..=cx + rs {
                        if !usable_at(a, b, w, i, j, half) {
                            continue;
                        }
                        let y = b[j * w + i] as f64 - bb;
                        for (kj, c) in row.chunks_mut(side).enumerate() {
                            for (ki, e) in c.iter_mut().enumerate() {
                                let v = a[(j + kj - half) * w + i + ki - half];
                                *e = if v.is_finite() { v as f64 - ba } else { 0.0 };
                            }
                        }
                        let var = noise.0 * noise.0 + ratio * ratio * noise.1 * noise.1 + (0.02 * y).powi(2);
                        let wgt = 1.0 / var;
                        for p in 0..n {
                            let rp = row[p] * wgt;
                            acc.v[p] += rp * y;
                            let m = &mut acc.m[p * n..p * n + n];
                            for q in 0..=p {
                                m[q] += rp * row[q];
                            }
                        }
                        acc.yy += wgt * y * y;
                        acc.n += 1;
                    }
                }
                acc
            });
        let mut m = vec![0.0; n * n];
        let mut v = vec![0.0; n];
        for a in &accs {
            m.iter_mut().zip(&a.m).for_each(|(x, y)| *x += y);
            v.iter_mut().zip(&a.v).for_each(|(x, y)| *x += y);
        }
        for p in 0..n {
            for q in p + 1..n {
                m[p * n + q] = m[q * n + p];
            }
        }
        let tr: f64 = (0..n).map(|p| m[p * n + p]).sum::<f64>() / n as f64;
        let mut ridge = m.clone();
        (0..n).for_each(|p| ridge[p * n + p] += regularization * tr);
        taps =
            cholesky_solve(ridge, n, &v).ok_or("the kernel equations are singular: the stars do not constrain it")?;
        // Reduced chi squared of every star about this kernel.
        for (i, a) in accs.iter().enumerate() {
            if !keep[i] || a.n == 0 {
                continue;
            }
            let mk: f64 =
                (0..n).map(|p| (0..n).map(|q| a.m[p.max(q) * n + p.min(q)] * taps[q]).sum::<f64>() * taps[p]).sum();
            let kv: f64 = (0..n).map(|p| taps[p] * a.v[p]).sum();
            chi[i] = ((a.yy - 2.0 * kv + mk) / (a.n as f64 - n as f64 / ok.len() as f64)).max(0.0);
        }
        let good: Vec<f64> = chi.iter().zip(&keep).filter(|(c, k)| **k && c.is_finite()).map(|(c, _)| *c).collect();
        let (med, sd) = par::robust(&good);
        let limit = med + (4.0 * sd).max(0.5 * med).max(1.0);
        let mut changed = false;
        for (k, c) in keep.iter_mut().zip(&chi) {
            if *k && (!c.is_finite() || *c > limit) {
                *k = false;
                changed = true;
            }
        }
        if !changed || keep.iter().filter(|k| **k).count() < 4 {
            break;
        }
    }
    let used = keep.iter().filter(|k| **k).count();
    if used < 4 {
        return Err("fewer than 4 stars agree with a common kernel".into());
    }
    let sum: f64 = taps.iter().sum();
    if !sum.is_finite() || sum <= 0. {
        return Err("invalid kernel flux scale".into());
    }
    // Signed moments of the kernel. A deconvolving fit can have a negative second moment.
    let (mut s0, mut sx, mut sy) = (0.0, 0.0, 0.0);
    for (i, t) in taps.iter().enumerate() {
        let (x, y) = ((i % side) as f64 - half as f64, (i / side) as f64 - half as f64);
        s0 += t;
        sx += t * x;
        sy += t * y;
    }
    let (cx, cy) = (sx / s0, sy / s0);
    let mut var = 0.0;
    for (i, t) in taps.iter().enumerate() {
        let (x, y) = ((i % side) as f64 - half as f64 - cx, (i / side) as f64 - half as f64 - cy);
        var += t * (x * x + y * y) / 2.0;
    }
    let mut chis: Vec<f64> = chi.iter().zip(&keep).filter(|(c, k)| **k && c.is_finite()).map(|(c, _)| *c).collect();
    Ok(Kernel {
        half,
        sum,
        taps,
        stars_used: used,
        stars_rejected: ok.len() - used,
        width: 2.3548 * (var / s0).max(0.0).sqrt(),
        shift: (cx, cy),
        chi2: par::median(&mut chis),
    })
}

/// The kernel as f32 taps, row by row.
pub fn taps_f32(k: &Kernel) -> Vec<f32> {
    k.taps.iter().map(|t| *t as f32).collect()
}
