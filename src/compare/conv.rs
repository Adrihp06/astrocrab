//! Convolution of an image with a Gaussian and with a small kernel. A pixel whose footprint holds a pixel without data,
//! or falls over the border, has no data either: nothing is invented there.

pub fn gaussian_taps(sigma: f64) -> Vec<f32> {
    let r = (3.5 * sigma).ceil().max(1.0) as i32;
    let mut k: Vec<f64> = (-r..=r).map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp()).collect();
    let s: f64 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= s);
    k.into_iter().map(|v| v as f32).collect()
}

/// Least share of the weight of a kernel that must lie on pixels with data for the result to be used.
pub const ENOUGH: f32 = 0.6;

/// Values with the pixels without data set to zero, and a 0/1 image of where there is data.
fn split(src: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let v = src.iter().map(|x| if x.is_finite() { *x } else { 0.0 }).collect();
    let m = src.iter().map(|x| if x.is_finite() { 1.0 } else { 0.0 }).collect();
    (v, m)
}

/// Separable convolution with the same taps on both axes. A pixel without data is left out of the sum and the sum is
/// completed with the mean of the others: a few missing pixels do not make a hole, but the result has no data where less than
/// 60% of the weight lies on pixels that have it, or past the border.
pub fn separable(src: &[f32], w: usize, h: usize, taps: &[f32], threads: usize) -> Vec<f32> {
    let (v, m) = split(src);
    let r = taps.len() / 2;
    let pass = |a: &[f32], b: &[f32], horizontal: bool| -> (Vec<f32>, Vec<f32>) {
        let mut oa = vec![0.0f32; w * h];
        let mut ob = vec![0.0f32; w * h];
        let rows: Vec<(usize, (&mut [f32], &mut [f32]))> = oa.chunks_mut(w).zip(ob.chunks_mut(w)).enumerate().collect();
        let queue = std::sync::Mutex::new(rows.into_iter());
        let work = || {
            while let Some((y, (ra, rb))) = queue.lock().ok().and_then(|mut q| q.next()) {
                for x in 0..w {
                    let (mut sa, mut sb) = (0.0f32, 0.0f32);
                    for (k, t) in taps.iter().enumerate() {
                        let (xx, yy) = if horizontal {
                            (x as i64 + k as i64 - r as i64, y as i64)
                        } else {
                            (x as i64, y as i64 + k as i64 - r as i64)
                        };
                        if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                            let i = yy as usize * w + xx as usize;
                            sa += t * a[i];
                            sb += t * b[i];
                        }
                    }
                    ra[x] = sa;
                    rb[x] = sb;
                }
            }
        };
        if threads <= 1 {
            work();
        } else {
            std::thread::scope(|s| {
                for _ in 1..threads {
                    s.spawn(work);
                }
                work();
            });
        }
        (oa, ob)
    };
    let (hv, hm) = pass(&v, &m, true);
    let (vv, vm) = pass(&hv, &hm, false);
    vv.iter()
        .zip(&vm)
        .zip(src)
        .map(|((a, b), s)| if *b >= ENOUGH && s.is_finite() { a / b } else { f32::NAN })
        .collect()
}

/// Blur with a Gaussian of `sigma` pixels. Zero sigma gives the same image.
pub fn blur(src: &[f32], w: usize, h: usize, sigma: f64, threads: usize) -> Vec<f32> {
    if sigma < 0.05 {
        return src.to_vec();
    }
    separable(src, w, h, &gaussian_taps(sigma), threads)
}

/// Convolution with a square kernel of side `2 * half + 1`, row by row (`kernel[j * side + i]`). Pixels without data are
/// left out and the sum completed in proportion to the weight that is left, as in `separable`; the result has no data where
/// more than 40% of the weight (in absolute value) is missing or the border cuts the kernel.
pub fn kernel(src: &[f32], w: usize, h: usize, k: &[f32], half: usize, threads: usize) -> Vec<f32> {
    let side = 2 * half + 1;
    let (v, m) = split(src);
    let total: f32 = k.iter().sum();
    let total_abs: f32 = k.iter().map(|x| x.abs()).sum();
    let mut out = vec![f32::NAN; w * h];
    super::par::rows(threads, w, &mut out, |y, row| {
        if y < half || y + half >= h {
            return;
        }
        for x in half..w.saturating_sub(half) {
            let (mut a, mut present, mut present_abs) = (0.0f32, 0.0f32, 0.0f32);
            for j in 0..side {
                let base = (y + j - half) * w + x - half;
                let (sv, sm) = (&v[base..][..side], &m[base..][..side]);
                let kr = &k[j * side..][..side];
                for i in 0..side {
                    a += kr[i] * sv[i];
                    present += kr[i] * sm[i];
                    present_abs += kr[i].abs() * sm[i];
                }
            }
            if src[y * w + x].is_finite()
                && present_abs >= ENOUGH * total_abs
                && present * total.signum() >= 0.5 * total.abs()
            {
                row[x] = if present_abs < total_abs { a * total / present } else { a };
            }
        }
    });
    out
}

/// Bilinear interpolation of four kernels with the same flux sum. Interpolate
/// along Y once per output row. At an edge choose the nearest quadrant centre.
pub fn spatial(src: &[f32], w: usize, h: usize, k: &[Vec<f32>; 4], half: usize, threads: usize) -> Vec<f32> {
    let side = 2 * half + 1;
    let (v, m) = split(src);
    let total: f32 = k[0].iter().sum();
    let mut out = vec![f32::NAN; w * h];
    let location = |i: usize, n: usize| (2. * (i as f32 + 0.5) / n as f32 - 0.5).clamp(0., 1.);
    super::par::rows(threads, w, &mut out, |y, row| {
        if y < half || y + half >= h {
            return;
        }
        let dy = location(y, h);
        let mut left = Vec::with_capacity(side * side);
        let mut delta = Vec::with_capacity(side * side);
        for i in 0..side * side {
            let a = k[0][i] + dy * (k[2][i] - k[0][i]);
            let b = k[1][i] + dy * (k[3][i] - k[1][i]);
            left.push(a);
            delta.push(b - a);
        }
        for x in half..w.saturating_sub(half) {
            let dx = location(x, w);
            let (mut sum, mut abs, mut present, mut weight) = (0., 0., 0., 0.);
            for j in 0..side {
                let base = (y + j - half) * w + x - half;
                let (sv, sm) = (&v[base..][..side], &m[base..][..side]);
                let (a, b) = (&left[j * side..][..side], &delta[j * side..][..side]);
                for i in 0..side {
                    let t = a[i] + dx * b[i];
                    sum += t * sv[i];
                    abs += t.abs();
                    present += t * sm[i];
                    weight += t.abs() * sm[i];
                }
            }
            if src[y * w + x].is_finite() && weight >= ENOUGH * abs && present * total.signum() >= 0.5 * total.abs() {
                row[x] = if weight < abs { sum * total / present } else { sum };
            }
        }
    });
    out
}

/// Separable convolution where what lies outside the image, and any pixel that is not finite, counts as zero: for sums
/// of weights and of weighted values, never for pixels that are shown.
pub fn separable_zero(src: &[f32], w: usize, h: usize, taps: &[f32], threads: usize) -> Vec<f32> {
    let r = (taps.len() / 2) as i64;
    let mut mid = vec![0.0f32; w * h];
    super::par::rows(threads, w, &mut mid, |y, row| {
        let s = &src[y * w..][..w];
        for (x, o) in row.iter_mut().enumerate() {
            let (lo, hi) = ((x as i64 - r).max(0) as usize, ((x as i64 + r) as usize).min(w - 1));
            let mut a = 0.0f32;
            for i in lo..=hi {
                a += taps[(i as i64 - x as i64 + r) as usize] * s[i];
            }
            *o = a;
        }
    });
    let mut out = vec![0.0f32; w * h];
    super::par::rows(threads, w, &mut out, |y, row| {
        let (lo, hi) = ((y as i64 - r).max(0) as usize, ((y as i64 + r) as usize).min(h - 1));
        for (x, o) in row.iter_mut().enumerate() {
            let mut a = 0.0f32;
            for j in lo..=hi {
                a += taps[(j as i64 - y as i64 + r) as usize] * mid[j * w + x];
            }
            *o = a;
        }
    });
    out
}

#[cfg(test)]
mod bench {
    use super::*;

    #[test]
    fn four_equal_kernels_reproduce_the_global_convolution_with_holes() {
        let taps = vec![0.05, 0.1, 0.05, 0.1, 0.4, 0.1, 0.05, 0.1, 0.05];
        let mut px: Vec<_> = (0..221).map(|i| (i % 37) as f32).collect();
        px[83..90].fill(f32::NAN);
        let global = kernel(&px, 17, 13, &taps, 1, 1);
        let local = spatial(&px, 17, 13, &std::array::from_fn(|_| taps.clone()), 1, 2);
        for (x, y) in global.iter().zip(&local) {
            assert!(x == y || (x.is_nan() && y.is_nan()), "{x} vs {y}");
        }
    }

    /// Run by `scripts/compare_gnuastro.py`: blurs a raw little-endian f32 image, writes the result and the time.
    /// It does nothing unless `ASTROCRAB_BENCH_IN` is set.
    #[test]
    fn blur_a_raw_image_for_the_gnuastro_comparison() {
        let Some(path) = std::env::var_os("ASTROCRAB_BENCH_IN") else { return };
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"));
        let (w, h): (usize, usize) =
            (var("ASTROCRAB_BENCH_W").parse().unwrap(), var("ASTROCRAB_BENCH_H").parse().unwrap());
        let sigma: f64 = var("ASTROCRAB_BENCH_SIGMA").parse().unwrap();
        let threads: usize = var("ASTROCRAB_BENCH_THREADS").parse().unwrap();
        let bytes = std::fs::read(path).unwrap();
        let px: Vec<f32> = bytes.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(px.len(), w * h);
        let mut best = f64::MAX;
        let mut out = vec![];
        for _ in 0..5 {
            let t = std::time::Instant::now();
            out = blur(&px, w, h, sigma, threads);
            best = best.min(t.elapsed().as_secs_f64());
        }
        std::fs::write(var("ASTROCRAB_BENCH_OUT"), out.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
            .unwrap();
        println!("BENCH_SECONDS {best:.6}");
    }
}
