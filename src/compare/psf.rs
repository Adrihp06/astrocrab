//! The PSF of an image as its own stars show it: a median stack of recentred stamps, or a Gaussian when there are too
//! few stars. It measures candidates (flux at a place) and shapes the injections.
use super::par;

#[derive(Debug, Clone)]
pub struct Psf {
    pub half: usize,
    /// Row by row, normalised to a sum of 1
    pub taps: Vec<f32>,
    pub fwhm: f64,
    pub stars: usize,
    /// Why it is a Gaussian, if it is
    pub fallback: Option<String>,
}

fn cubic(t: f64) -> [f64; 4] {
    // Catmull-Rom weights for the four pixels around a point at distance t from the second.
    let (t2, t3) = (t * t, t * t * t);
    [(-t3 + 2.0 * t2 - t) / 2.0, (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0, (-3.0 * t3 + 4.0 * t2 + t) / 2.0, (t3 - t2) / 2.0]
}

/// Value of an image at a place (0-based pixels), bicubic. NaN if any of the 16 pixels is missing or outside.
pub fn sample(img: &[f32], w: usize, h: usize, x: f64, y: f64) -> f32 {
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    if ix < 1 || iy < 1 || ix + 2 >= w as i64 || iy + 2 >= h as i64 {
        return f32::NAN;
    }
    let (wx, wy) = (cubic(x - ix as f64), cubic(y - iy as f64));
    let mut s = 0.0;
    for (j, wyj) in wy.iter().enumerate() {
        for (i, wxi) in wx.iter().enumerate() {
            s += wyj * wxi * img[(iy as usize + j - 1) * w + ix as usize + i - 1] as f64;
        }
    }
    s as f32
}

impl Psf {
    pub fn gaussian(fwhm: f64, half: usize, why: Option<String>) -> Self {
        let s = fwhm / 2.3548;
        let side = 2 * half + 1;
        let mut t: Vec<f64> = (0..side * side)
            .map(|i| {
                let (x, y) = ((i % side) as f64 - half as f64, (i / side) as f64 - half as f64);
                (-(x * x + y * y) / (2.0 * s * s)).exp()
            })
            .collect();
        let sum: f64 = t.iter().sum();
        t.iter_mut().for_each(|v| *v /= sum);
        Self { half, taps: t.into_iter().map(|v| v as f32).collect(), fwhm, stars: 0, fallback: why }
    }

    /// Stack of the stars of an image (`stars` are 0-based pixels), each with its local sky removed.
    pub fn from_stars(img: &[f32], w: usize, h: usize, stars: &[(f64, f64)], fwhm: f64) -> Self {
        let half = ((2.5 * fwhm).ceil() as usize).clamp(4, 12);
        let side = 2 * half + 1;
        let mut stamps: Vec<Vec<f32>> = vec![];
        for (x, y) in stars {
            let mut s = vec![0.0f32; side * side];
            for (i, v) in s.iter_mut().enumerate() {
                *v = sample(img, w, h, x + (i % side) as f64 - half as f64, y + (i / side) as f64 - half as f64);
            }
            if s.iter().any(|v| !v.is_finite()) {
                continue;
            }
            // Sky: median of the outer ring.
            let mut ring: Vec<f64> = (0..side * side)
                .filter(|i| ((i % side).abs_diff(half)).max((i / side).abs_diff(half)) >= half - 1)
                .map(|i| s[i] as f64)
                .collect();
            let sky = par::median(&mut ring);
            s.iter_mut().for_each(|v| *v -= sky as f32);
            let sum: f64 = s.iter().map(|v| *v as f64).sum();
            if sum <= 0.0 {
                continue;
            }
            s.iter_mut().for_each(|v| *v /= sum as f32);
            stamps.push(s);
            if stamps.len() >= 40 {
                break;
            }
        }
        if stamps.len() < 5 {
            return Self::gaussian(
                fwhm,
                half,
                Some(format!("only {} usable stars: a Gaussian of the measured width is used", stamps.len())),
            );
        }
        let mut taps = vec![0.0f64; side * side];
        for (i, t) in taps.iter_mut().enumerate() {
            let mut v: Vec<f64> = stamps.iter().map(|s| s[i] as f64).collect();
            *t = par::median(&mut v);
        }
        // Wings beyond 2.2 FWHM are noise.
        let cut = 2.2 * fwhm;
        for (i, t) in taps.iter_mut().enumerate() {
            let (x, y) = ((i % side) as f64 - half as f64, (i / side) as f64 - half as f64);
            if x.hypot(y) > cut.min(half as f64) {
                *t = 0.0;
            }
        }
        let sum: f64 = taps.iter().sum();
        if sum <= 0.0 {
            return Self::gaussian(fwhm, half, Some("the stack of stars has no light".into()));
        }
        taps.iter_mut().for_each(|v| *v /= sum);
        let psf = Self {
            half,
            taps: taps.into_iter().map(|v| v as f32).collect(),
            fwhm,
            stars: stamps.len(),
            fallback: None,
        };
        let width = psf.measured_fwhm();
        Self { fwhm: if width.is_finite() { width } else { fwhm }, ..psf }
    }

    /// Width at half height from the second moments of the stamp, in pixels.
    pub fn measured_fwhm(&self) -> f64 {
        let side = 2 * self.half + 1;
        let (mut s, mut v) = (0.0f64, 0.0f64);
        for (i, t) in self.taps.iter().enumerate() {
            let (x, y) = ((i % side) as f64 - self.half as f64, (i / side) as f64 - self.half as f64);
            s += *t as f64;
            v += *t as f64 * (x * x + y * y) / 2.0;
        }
        2.3548 * (v / s).max(0.0).sqrt()
    }

    /// The PSF at a distance (dx, dy) from its centre, bicubic.
    pub fn at(&self, dx: f64, dy: f64) -> f64 {
        let side = 2 * self.half + 1;
        let (x, y) = (dx + self.half as f64, dy + self.half as f64);
        if x < 1.0 || y < 1.0 || x > (side - 3) as f64 || y > (side - 3) as f64 {
            // The border is zero by construction.
            return if x < 0.0 || y < 0.0 || x > (side - 1) as f64 || y > (side - 1) as f64 {
                0.0
            } else {
                self.taps[(y.round() as usize).min(side - 1) * side + (x.round() as usize).min(side - 1)] as f64
            };
        }
        sample(&self.taps, side, side, x, y) as f64
    }
}
