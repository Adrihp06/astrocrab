//! Display products only. A Gaussian PSF is an assumption. Iterations and
//! noise damping limit the amplification of errors in that assumption.
use crate::compare::par;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub(crate) enum Method {
    Unsharp,
    #[value(alias = "richardson-lucy")]
    Rl,
}
impl Method {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Unsharp => "Unsharp mask",
            Self::Rl => "Richardson-Lucy",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    pub method: Method,
    pub fwhm: f64,
    pub amount: f64,
    pub iterations: u16,
    pub background: f64,
    pub noise: f64,
    pub damping: f64,
}
impl Settings {
    pub(crate) fn check(self) -> Result<(), String> {
        if !(0.5..=64.).contains(&self.fwhm) {
            return Err("--fwhm must be from 0.5 to 64 pixels".into());
        }
        if !(1..=50).contains(&self.iterations) {
            return Err("--iterations must be from 1 to 50".into());
        }
        if !(0.0..=10.).contains(&self.damping) {
            return Err("--damping must be from 0 to 10".into());
        }
        if !self.noise.is_finite() || self.noise < 0. || self.noise > f32::MAX as f64 {
            return Err("--noise must be finite and non-negative".into());
        }
        if !(self.background as f32).is_finite() {
            return Err("--background must be a finite image level".into());
        }
        let max = if self.method == Method::Rl { 1. } else { 3. };
        if !(0.0..=max).contains(&self.amount) {
            return Err(format!("--amount must be from 0 to {max}"));
        }
        Ok(())
    }
    fn radius(self) -> usize {
        (self.fwhm * 2.).ceil() as usize
    }
    pub(crate) fn halo(self) -> usize {
        match self.method {
            Method::Unsharp => self.radius(),
            Method::Rl => self.radius() * 2 * usize::from(self.iterations),
        }
    }
}

/// Median background, noise from the MAD of adjacent finite differences.
/// Use both directions without wrapping across row boundaries.
pub(crate) fn estimate(p: &[f32], w: usize) -> Option<(f64, f64)> {
    let mut sample = Vec::new();
    let mut diff = Vec::new();
    for i in (0..p.len()).step_by(p.len().div_ceil(65_536).max(1)) {
        let v = f64::from(p[i]);
        if !v.is_finite() {
            continue;
        }
        sample.push(v);
        for j in [(i % w + 1 < w).then_some(i + 1), (i + w < p.len()).then_some(i + w)].into_iter().flatten() {
            if p[j].is_finite() {
                diff.push(f64::from(p[j]) - v);
            }
        }
    }
    if sample.is_empty() {
        return p.iter().copied().find(|x| x.is_finite()).map(|x| (f64::from(x), 0.));
    }
    let noise = if diff.is_empty() { 0. } else { par::robust(&diff).1 / std::f64::consts::SQRT_2 };
    Some((par::median(&mut sample), noise))
}

/// Truncated, normalized, separable Gaussian with zero extension outside
/// the image. Normalization for missing samples is performed separately.
struct Blur {
    w: usize,
    n: usize,
    taps: Vec<f32>,
    scratch: Vec<f32>,
}
impl Blur {
    fn new(w: usize, len: usize, s: Settings, n: usize) -> Self {
        let r = s.radius() as i32;
        let mut taps: Vec<_> =
            (-r..=r).map(|k| (-4. * std::f64::consts::LN_2 * (f64::from(k) / s.fwhm).powi(2)).exp()).collect();
        let sum = taps.iter().sum::<f64>();
        for x in &mut taps {
            *x /= sum;
        }
        Self { w, n, taps: taps.iter().map(|&x| x as f32).collect(), scratch: vec![0.; len] }
    }
    fn convolve(&mut self, src: &[f32], out: &mut [f32]) {
        let w = self.w;
        let h = src.len() / w;
        let r = self.taps.len() / 2;
        // A contiguous multiply-add per tap makes both passes vectorizable.
        // Never allow the kernel to wrap around a corner.
        let add = |dest: &mut [f32], input: &[f32], t: f32| {
            for (d, v) in dest.iter_mut().zip(input) {
                *d += *v * t;
            }
        };
        par::rows(self.n, w, &mut self.scratch, |y, row| {
            let line = &src[y * w..(y + 1) * w];
            row.fill(0.);
            for (j, &t) in self.taps.iter().enumerate() {
                let a = r.saturating_sub(j);
                let b = j.saturating_sub(r);
                if a < w && b < w {
                    add(&mut row[a..], &line[b..], t);
                }
            }
        });
        par::rows(self.n, w, out, |y, row| {
            row.fill(0.);
            for (j, &t) in self.taps.iter().enumerate() {
                if y + j >= r && y + j - r < h {
                    let k = (y + j - r) * w;
                    add(row, &self.scratch[k..k + w], t);
                }
            }
        });
    }
}

/// Soft threshold the high-frequency component in image units.
#[inline]
fn shrink(v: f32, t: f32) -> f32 {
    (v.abs() - t).max(0.).copysign(v)
}

pub(crate) struct Product {
    pub pixels: Vec<f32>,
    pub iterations: u16,
}

/// With mask M and Gaussian H the forward operator on valid pixels is
/// A = M H M / (H M). RL needs its *transpose*, including the division
/// inside the second convolution. Compute A^T 1 once to preserve constants
/// even near the boundary and next to holes. Invalid input stays invalid.
pub(crate) fn apply(p: &[f32], w: usize, s: Settings, n: usize, cancel: &AtomicBool) -> Result<Product, String> {
    s.check()?;
    let len = p.len();
    let check = || if cancel.load(Ordering::Relaxed) { Err("processing cancelled") } else { Ok(()) };
    check()?;
    if w == 0 || len == 0 || !len.is_multiple_of(w) {
        return Err("invalid raster dimensions".into());
    }
    let mut scale = 0.0f64;
    let mut valid = false;
    for &v in p {
        if v.is_finite() {
            scale = scale.max((f64::from(v) - s.background).abs());
            valid = true;
        }
    }
    if !valid {
        return Err("no finite samples to restore".into());
    }
    if scale == 0. || s.amount == 0. {
        return Ok(Product { pixels: p.to_vec(), iterations: 0 });
    }
    let threshold = (s.damping * s.noise / scale) as f32;
    let mut blur = Blur::new(w, len, s, n);
    let mut work: Vec<_> = p.iter().map(|x| f32::from(x.is_finite())).collect();
    let mut weight = vec![0f32; len];
    blur.convolve(&work, &mut weight);
    check()?;
    for (a, b) in weight.iter_mut().zip(&work) {
        *a = if *a > 0. { *b / *a } else { 0. };
    }
    let signal = |v: f32| if v.is_finite() { ((f64::from(v) - s.background) / scale) as f32 } else { 0. };
    let mut out = vec![0.; len];
    let mut steps = 0;
    match s.method {
        Method::Unsharp => {
            for (v, &x) in work.iter_mut().zip(p) {
                *v = signal(x);
            }
            blur.convolve(&work, &mut out);
            for i in 0..len {
                let detail = shrink(work[i] - out[i] * weight[i], threshold);
                out[i] = (f64::from(p[i]) + scale * s.amount * f64::from(detail)) as f32;
            }
        }
        Method::Rl => {
            let mut sensitivity = vec![0.; len];
            blur.convolve(&weight, &mut sensitivity);
            for (v, &x) in out.iter_mut().zip(p) {
                *v = signal(x).max(0.);
            }
            let mut update = vec![0.; len];
            for _ in 0..s.iterations {
                check()?;
                blur.convolve(&out, &mut work);
                let mut active = false;
                for i in 0..len {
                    let prediction = work[i] * weight[i];
                    let residual = shrink(signal(p[i]).max(0.) - prediction, threshold);
                    active |= residual != 0.;
                    // q = (y/Ax - 1) after damping, weighted for A^T.
                    work[i] = weight[i] * (residual / prediction.max(1e-12));
                }
                if !active {
                    break;
                }
                check()?;
                blur.convolve(&work, &mut update);
                for i in 0..len {
                    if weight[i] > 0. && sensitivity[i] > 0. {
                        out[i] *= (1. + update[i] / sensitivity[i]).max(0.);
                    }
                }
                steps += 1;
            }
            // Blend the two non-negative signals directly. Subtracting the
            // normalized input and adding it back loses tiny positive tails.
            for (v, &original) in out.iter_mut().zip(p) {
                let raw = f64::from(original);
                *v = if raw <= s.background || *v == signal(original) {
                    original
                } else {
                    ((1. - s.amount) * raw + s.amount * (s.background + scale * f64::from(*v))) as f32
                };
            }
        }
    }
    check()?;
    for (v, &original) in out.iter_mut().zip(p) {
        if !original.is_finite() {
            *v = f32::NAN;
        } else if !v.is_finite() {
            return Err("restoration overflowed. Reduce the amount or iterations".into());
        }
    }
    Ok(Product { pixels: out, iterations: steps })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(method: Method) -> Settings {
        Settings { method, fwhm: 3., amount: 1., iterations: 6, background: 0., noise: 0., damping: 0. }
    }
    #[test]
    fn constants_are_fixed_even_at_edges_and_next_to_a_mask() {
        for method in [Method::Unsharp, Method::Rl] {
            for (w, h) in [(1, 1), (3, 2), (33, 29)] {
                let mut p = vec![5.; w * h];
                if p.len() > 4 {
                    p[3] = f32::NAN;
                }
                let out = apply(&p, w, config(method), 1, &AtomicBool::new(false)).unwrap();
                for (a, b) in p.iter().zip(out.pixels) {
                    if a.is_nan() {
                        assert!(b.is_nan());
                    } else {
                        assert!((a - b).abs() < 2e-5, "{a}, {b}");
                    }
                }
            }
        }
    }
    #[test]
    fn damping_and_cancellation_stop_work_without_changing_originals() {
        let p: Vec<_> = (0..999).map(|i| (i % 2) as f32 + 40.).collect();
        for method in [Method::Unsharp, Method::Rl] {
            let s = Settings { background: 40., noise: 1., damping: 3., ..config(method) };
            let out = apply(&p, 27, s, 2, &AtomicBool::new(false)).unwrap();
            assert_eq!(out.iterations, 0);
            assert_eq!(out.pixels, p);
            assert!(apply(&p, 27, s, 2, &AtomicBool::new(true)).is_err());
        }
    }
    #[test]
    fn a_blurred_star_recovers_width_without_moving_or_adding_flux() {
        let w = 65;
        let mut point = vec![0.; w * w];
        point[32 * w + 32] = 1000.;
        let mut star = point.clone();
        let s = config(Method::Rl);
        Blur::new(w, star.len(), s, 1).convolve(&point, &mut star);
        let result = apply(&star, w, s, 1, &AtomicBool::new(false)).unwrap();
        let multi = apply(&star, w, s, 4, &AtomicBool::new(false)).unwrap();
        assert_eq!(multi.pixels, result.pixels);
        assert!(result.pixels.iter().all(|v| *v >= 0.));
        assert!(result.pixels[32 * w + 32] > star[32 * w + 32] * 1.3);
        assert!((result.pixels.iter().sum::<f32>() - 1000.).abs() < 0.02);
        let (i, _) = result.pixels.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        assert_eq!(i, 32 * w + 32);
    }
}
