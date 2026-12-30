//! Forced, circular aperture photometry. All centres are FITS pixel coordinates.
//! Shared by the native inspector and the time-series commands.
use serde::Serialize;

#[derive(Clone, Copy)]
pub(crate) struct Raster<'a> {
    pub pixels: &'a [f32],
    pub width: usize,
    pub height: usize,
    pub gain: Option<f64>,
    pub saturation: Option<f32>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Measurement {
    pub radius_px: f64,
    pub area_px: f64,
    pub sky_inner_px: f64,
    pub sky_outer_px: f64,
    pub sky_pixels: usize,
    pub sky: Option<f64>,
    pub sky_sigma: Option<f64>,
    pub flux: Option<f64>,
    pub flux_error: Option<f64>,
    #[serde(skip)]
    pub background_error: Option<f64>,
    pub snr: Option<f64>,
    pub flags: Vec<&'static str>,
}

pub(crate) fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let n = v.len();
    let (a, b, _) = v.select_nth_unstable_by(n / 2, f64::total_cmp);
    if n % 2 == 1 { *b } else { (*b + a.iter().copied().fold(f64::NEG_INFINITY, f64::max)) * 0.5 }
}

/// Robust location and scatter of independent finite background samples.
pub(crate) fn robust(samples: &mut [f64]) -> (f64, f64) {
    let m = median(samples);
    let mut deviations: Vec<_> = samples.iter().map(|x| (x - m).abs()).collect();
    (m, 1.482_602_218_5 * median(&mut deviations))
}

pub(crate) fn annulus(r: f64) -> (f64, f64) {
    let inside = (1.6 * r).max(r + 2.);
    (inside, (2.6 * r).max(inside + 4.))
}

/// At the perimeter, integrate on an 8 x 8 grid. No rounding of the centroid.
pub(crate) fn coverage(dx: f64, dy: f64, r: f64) -> f64 {
    let d2 = dx * dx + dy * dy;
    if d2 < (r - std::f64::consts::FRAC_1_SQRT_2).powi(2) {
        return 1.;
    }
    if d2 > (r + std::f64::consts::FRAC_1_SQRT_2).powi(2) {
        return 0.;
    }
    let mut n = 0;
    for j in 0..8 {
        for i in 0..8 {
            let x = dx + (i as f64 - 3.5) / 8.;
            let y = dy + (j as f64 - 3.5) / 8.;
            n += usize::from(x * x + y * y <= r * r);
        }
    }
    n as f64 / 64.
}

impl Raster<'_> {
    pub(crate) fn measure(&self, x: f64, y: f64, r: f64) -> Measurement {
        self.measure_masked(x, y, r, None)
    }

    pub(crate) fn measure_masked(&self, x: f64, y: f64, r: f64, padding: Option<f32>) -> Measurement {
        let (inner, outer) = annulus(r);
        let mut m = Measurement {
            radius_px: r,
            area_px: 0.,
            sky_inner_px: inner,
            sky_outer_px: outer,
            sky_pixels: 0,
            sky: None,
            sky_sigma: None,
            flux: None,
            flux_error: None,
            background_error: None,
            snr: None,
            flags: Vec::new(),
        };
        if !(1.0..=100.).contains(&r)
            || !(0.5..self.width as f64 + 0.5).contains(&x)
            || !(0.5..self.height as f64 + 0.5).contains(&y)
        {
            m.flags.push("outside");
            return m;
        }
        let edge = (x - 0.5).min(y - 0.5).min(self.width as f64 + 0.5 - x).min(self.height as f64 + 0.5 - y);
        if edge < r {
            m.flags.push("aperture_clipped");
            return m;
        }
        if edge < outer {
            m.flags.push("sky_clipped")
        }
        let mut sky = Vec::new();
        let (mut sum, mut area, mut w2) = (0., 0., 0.);
        let (mut missing, mut saturated) = (false, false);
        for j in ((y - outer).floor() as usize).max(1)..=((y + outer).ceil() as usize).min(self.height) {
            for i in ((x - outer).floor() as usize).max(1)..=((x + outer).ceil() as usize).min(self.width) {
                let (dx, dy) = (i as f64 - x, j as f64 - y);
                let d2 = dx * dx + dy * dy;
                if d2 > outer * outer {
                    continue;
                }
                let z = self.pixels[(j - 1) * self.width + i - 1];
                let z = if Some(z) == padding { f32::NAN } else { z };
                let sat = self.saturation.is_some_and(|s| z >= s);
                if d2 >= inner * inner {
                    if z.is_finite() && !sat {
                        sky.push(f64::from(z))
                    }
                    continue;
                }
                let w = coverage(dx, dy, r);
                if w > 0. {
                    if !z.is_finite() {
                        missing = true;
                        continue;
                    }
                    saturated |= sat;
                    area += w;
                    w2 += w * w;
                    sum += f64::from(z) * w;
                }
            }
        }
        m.area_px = area;
        if missing {
            m.flags.push("masked_aperture")
        }
        if saturated {
            m.flags.push("saturated")
        }
        let available = sky.len();
        for _ in 0..3 {
            if sky.len() < 24 {
                break;
            }
            let (loc, sigma) = robust(&mut sky);
            if sigma <= 0. {
                break;
            }
            let n = sky.len();
            sky.retain(|v| (*v - loc).abs() <= 3.5 * sigma);
            if n == sky.len() {
                break;
            }
        }
        m.sky_pixels = sky.len();
        if sky.len() < 24 || (sky.len() as f64) < 0.45 * std::f64::consts::PI * (outer * outer - inner * inner) {
            m.flags.push("insufficient_sky");
            return m;
        }
        if sky.len() * 10 < available * 9 {
            m.flags.push("crowded_sky")
        }
        let (background, sigma) = robust(&mut sky);
        m.sky = Some(background);
        if missing || saturated || area <= 0. {
            return m;
        }
        let flux = sum - area * background;
        m.flux = Some(flux);
        if sigma <= 0. {
            m.flags.push("no_noise_estimate");
            return m;
        }
        m.sky_sigma = Some(sigma);
        let shot = match self.gain.filter(|g| g.is_finite() && *g > 0.) {
            Some(g) => flux.max(0.) / g,
            None => {
                m.flags.push("background_error_only");
                0.
            }
        };
        // The large-sample variance of a Gaussian median is pi/2 times
        // that of the mean. Correlation between pixels is not modelled.
        let background_variance = sigma * sigma * (w2 + std::f64::consts::FRAC_PI_2 * area * area / sky.len() as f64);
        m.background_error = Some(background_variance.sqrt());
        let variance = background_variance + shot;
        if variance.is_finite() && variance > 0. {
            m.flux_error = Some(variance.sqrt());
            m.snr = Some(flux / variance.sqrt());
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_aperture_keeps_negative_flux_but_masks_bad_pixels() {
        let mut p: Vec<f32> = (0..10000).map(|i| (100 + (i % 7)) as f32).collect();
        p[4949] = 3.;
        let measure = |pixels: &[f32]| {
            Raster { pixels, width: 100, height: 100, gain: None, saturation: Some(5000.) }.measure(50.2, 50., 4.7)
        };
        let m = measure(&p);
        assert!(m.flux.unwrap() < -70. && m.flux_error.unwrap() > 0.);
        assert!((m.area_px - std::f64::consts::PI * 4.7_f64.powi(2)).abs() < 0.4);
        for v in [f32::NAN, 5000.] {
            p[4949] = v;
            assert!(measure(&p).flux.is_none());
        }
    }
}
