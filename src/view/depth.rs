//! Local aperture noise, independent of the target's photon noise.
//! All radii are in native pixels. The empirical estimate uses integer translations
//! of the identical fractional-pixel aperture, without resampling the image.
use crate::aperture::{self, Raster};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(super) struct Reading {
    pub radius_px: f64,
    pub radius_arcsec: f64,
    pub flux: Option<f64>,
    pub error: Option<f64>,
    pub snr: Option<f64>,
    pub background_error: Option<f64>,
    pub control_count: usize,
    pub control_sigma: Option<f64>,
    pub limit_5sigma: Option<f64>,
    pub magnitude: Option<f64>,
    pub mag_error: Option<f64>,
    pub mag_limit_5sigma: Option<f64>,
    pub flags: Vec<&'static str>,
}

impl Reading {
    pub fn invalidate(&mut self, reason: &'static str) {
        self.flags.push(reason);
        self.limit_5sigma = None;
        self.mag_limit_5sigma = None;
        self.magnitude = None;
        self.mag_error = None;
    }
    pub fn clean(&self) -> bool {
        self.flags.iter().all(|f| *f == "background_error_only") && self.control_sigma.is_some()
    }
}

// Missing pixels and saturated pixels invalidate an entire control aperture.
// Avoid positive neighbours and symmetric outliers with the same robust rule.
fn controls(
    image: Raster<'_>,
    x: f64,
    y: f64,
    r: f64,
    mask: (Option<f32>, crate::detect::Margins),
    sky: f64,
    floor: f64,
) -> (usize, Option<f64>, bool) {
    let n = r.ceil() as isize + 1;
    let (cx, cy) = (x.round() as isize, y.round() as isize);
    let mut weights = Vec::new();
    for j in -n..=n {
        for i in -n..=n {
            let w = aperture::coverage((cx + i) as f64 - x, (cy + j) as f64 - y, r);
            if w > 0. {
                weights.push((i, j, w));
            }
        }
    }
    let step = (4. * r).ceil() as isize + 1;
    let (padding, m) = mask;
    let mut sides = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut sums = Vec::with_capacity(24);
    for j in -2..=2 {
        'sample: for i in -2..=2 {
            if i == 0 && j == 0 {
                continue;
            }
            let mut sum = 0.;
            for &(dx, dy, w) in &weights {
                let col = (cx + i * step + dx - 1) as usize;
                let row = (cy + j * step + dy - 1) as usize;
                if col < m.first_columns
                    || row < m.first_rows
                    || col >= image.width.saturating_sub(m.last_columns)
                    || row >= image.height.saturating_sub(m.last_rows)
                {
                    continue 'sample;
                }
                let z = image.pixels[row * image.width + col];
                if !z.is_finite() || Some(z) == padding || image.saturation.is_some_and(|s| z >= s) {
                    continue 'sample;
                }
                sum += (f64::from(z) - sky) * w;
            }
            for (side, edge) in sides.iter_mut().zip([i == -2, i == 2, j == -2, j == 2]) {
                if edge {
                    side.push(sum);
                }
            }
            sums.push(sum);
        }
    }
    let available = sums.len();
    if available < 12 {
        return (available, None, false);
    }
    let (mid, spread) = aperture::robust(&mut sums);
    sums.retain(|v| (v - mid).abs() <= 3.5 * spread.max(floor));
    let (centre, sigma) = aperture::robust(&mut sums);
    let gradient = sides.as_chunks_mut::<2>().0.iter_mut().any(|pair| {
        pair.iter().all(|side| side.len() >= 3)
            && (aperture::median(&mut pair[0]) - aperture::median(&mut pair[1])).abs() > 5. * floor
    });
    let suspect = gradient || available - sums.len() > 4 || centre.abs() > 3. * sigma.max(floor);
    (sums.len(), (sums.len() >= 12 && sigma > 0.).then_some(sigma), suspect)
}

pub(super) fn measure(
    image: Raster<'_>,
    xy: (f64, f64),
    scale: f64,
    radius_arcsec: f64,
    mask: (Option<f32>, crate::detect::Margins),
    zero: Option<f64>,
) -> Option<Reading> {
    let r = radius_arcsec / scale;
    // Keep an equal solid angle. Never silently clamp a radius to fit an image.
    if !(1.0..=12.0).contains(&r) || !radius_arcsec.is_finite() {
        return None;
    }
    let (x, y) = xy;
    let m = mask.1;
    let edge = (x - m.first_columns as f64)
        .min(y - m.first_rows as f64)
        .min((image.width - m.last_columns) as f64 + 1. - x)
        .min((image.height - m.last_rows) as f64 + 1. - y)
        - 0.5;
    if edge < aperture::annulus(r).1 {
        return None;
    }
    let a = image.measure_masked(x, y, r, mask.0);
    let mut flags = a.flags;
    let mut result = Reading {
        radius_px: r,
        radius_arcsec,
        flux: a.flux,
        error: None,
        snr: None,
        background_error: a.background_error,
        control_count: 0,
        control_sigma: None,
        limit_5sigma: None,
        magnitude: None,
        mag_error: None,
        mag_limit_5sigma: None,
        flags: Vec::new(),
    };
    if let (Some(flux), Some(sky), Some(floor)) = (a.flux, a.sky, a.background_error) {
        let (count, empirical, suspect) = controls(image, x, y, r, mask, sky, floor);
        // Translation removes the common sky estimate from the scatter.
        // Include its sampling error exactly once in each alternative.
        let sky_error = a.sky_sigma? * a.area_px * (std::f64::consts::FRAC_PI_2 / a.sky_pixels as f64).sqrt();
        let empirical = empirical.map(|raw| raw.hypot(sky_error));
        result.control_count = count;
        result.control_sigma = empirical;
        if empirical.is_none() {
            flags.push("model_only")
        }
        if suspect {
            flags.push("uneven_background")
        }
        let sigma = empirical.unwrap_or(0.).max(floor);
        let shot = image.gain.filter(|v| v.is_finite() && *v > 0.).map_or(0., |g| flux.max(0.) / g);
        let error = (sigma * sigma + shot).sqrt();
        result.error = Some(error);
        result.snr = Some(flux / error);
        if flags.iter().all(|s| matches!(*s, "background_error_only" | "model_only")) {
            let limit = 5. * sigma;
            result.limit_5sigma = Some(limit);
            if let Some(zp) = zero {
                result.mag_limit_5sigma = Some(zp - 2.5 * limit.log10());
                if flux >= 3. * error {
                    result.magnitude = Some(zp - 2.5 * flux.log10());
                    result.mag_error = Some(2.5 * std::f64::consts::LOG10_E * error / flux);
                }
            }
        }
    }
    result.flags = flags;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn noise() -> Vec<f32> {
        let mut s = 37u32;
        (0..128 * 128)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                (s >> 16) as f32 / 65536. - 0.5
            })
            .collect()
    }
    fn read(data: &[f32], gain: Option<f64>) -> Reading {
        measure(
            Raster { pixels: data, width: 128, height: 128, gain, saturation: Some(5000.) },
            (64., 64.),
            0.5,
            1.5,
            Default::default(),
            Some(25.),
        )
        .unwrap()
    }
    #[test]
    fn flux_changes_shot_noise_but_never_the_limit() {
        let mut data = noise();
        let k = 63 * 128 + 63;
        data[k] = -100.;
        let empty = read(&data, Some(2.));
        assert!(empty.flux.unwrap() < 0. && empty.magnitude.is_none() && empty.clean());
        data[k] = 1000.;
        let bright = read(&data, Some(2.));
        assert_eq!(bright.limit_5sigma, empty.limit_5sigma);
        assert!(bright.error > empty.error);
        assert!((bright.magnitude.unwrap() - 17.5).abs() < 0.02);
        let limit = bright.limit_5sigma.unwrap();
        assert_eq!(bright.mag_limit_5sigma, Some(25. - 2.5 * limit.log10()));
        for z in [5001., f32::NAN] {
            data[k] = z;
            let bad = read(&data, None);
            assert!(bad.flux.is_none() && bad.limit_5sigma.is_none());
        }
    }
    #[test]
    fn gradient_and_rejected_columns_are_not_blank_sky() {
        let data = noise();
        let gradient: Vec<_> = data.iter().enumerate().map(|(i, d)| d + (i % 128) as f32 * 0.01).collect();
        let v = read(&gradient, None);
        assert!(v.flags.contains(&"uneven_background") && v.limit_5sigma.is_none());
        let m = crate::detect::Margins { first_columns: 45, ..Default::default() };
        let r = Raster { pixels: &data, width: 128, height: 128, gain: None, saturation: None };
        let (count, _, _) = controls(r, 64., 64., 3., (None, m), 0., 10.);
        assert_eq!(count, 19);
    }
    #[test]
    fn correlated_noise_raises_the_background_floor() {
        let data = noise();
        let smooth: Vec<_> = (0..data.len())
            .map(|i| {
                (0..4).flat_map(|j| (0..4).map(move |k| (i + j * 128 + k) % 16384)).map(|k| data[k]).sum::<f32>() / 16.
            })
            .collect();
        let a = read(&smooth, None);
        assert!(a.control_sigma.unwrap() > 1.5 * a.background_error.unwrap());
        assert_eq!(a.limit_5sigma, Some(5. * a.control_sigma.unwrap()));
    }
}
