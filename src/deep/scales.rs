//! Square filters with running column sums. Work scales with the pixel
//! count and number of filters. No intermediate cube of scale images.
use crate::aperture::robust;
use crate::compare::par;
use serde::Serialize;

#[derive(Clone, Copy, Default)]
pub struct Peak {
    pub score: f32,
    pub size: u16,
}
#[derive(Serialize)]
pub struct Filter {
    pub size_px: usize,
    pub samples: usize,
    pub median: f64,
    pub mad_sigma: f64,
    pub lower_sigma: Option<f64>,
    pub applied_shift: f32,
    pub applied_scale: f32,
}

pub struct Field<'a> {
    pub w: usize,
    pub h: usize,
    pub z: &'a [f32],
    pub good: &'a [u8],
    pub threads: usize,
}
impl Field<'_> {
    fn boxes(&self, side: usize, out: &mut [f32]) {
        let w = self.w;
        let h = self.h;
        let r = side / 2;
        let min = (side * side * 65).div_ceil(100) as i32;
        // A fixed strip boundary keeps floating-point order independent of
        // the number of threads. The halo is recomputed once per strip.
        let stripe = (side * 2).max(128);
        par::rows(self.threads, w * stripe, out, |s, chunk| {
            let first = s * stripe;
            let mut flux = vec![0f64; w];
            let mut n = vec![0i32; w];
            let update = |row: usize, add: bool, flux: &mut [f64], n: &mut [i32]| {
                let base = w * row;
                let signal = &self.z[base..base + w];
                let valid = &self.good[base..base + w];
                if add {
                    for i in 0..w {
                        flux[i] += signal[i] as f64;
                        n[i] += valid[i] as i32;
                    }
                } else {
                    for i in 0..w {
                        flux[i] -= signal[i] as f64;
                        n[i] -= valid[i] as i32;
                    }
                }
            };
            for y in first.saturating_sub(r)..(first + r).min(h) {
                update(y, true, &mut flux, &mut n)
            }
            for (j, row) in chunk.chunks_exact_mut(w).enumerate() {
                let y = first + j;
                if y + r < h {
                    update(y + r, true, &mut flux, &mut n)
                }
                if j > 0 && y > r {
                    update(y - r - 1, false, &mut flux, &mut n)
                }
                let mut count: i32 = n[..r].iter().sum();
                let mut signal: f64 = flux[..r].iter().sum();
                for (i, p) in row.iter_mut().enumerate() {
                    if i + r < w {
                        count += n[i + r];
                        signal += flux[i + r]
                    }
                    if i > r {
                        count -= n[i - r - 1];
                        signal -= flux[i - r - 1]
                    }
                    *p = if count >= min && self.good[y * w + i] != 0 {
                        (signal / (count as f64).sqrt()) as f32
                    } else {
                        f32::NAN
                    };
                }
            }
        });
    }

    pub fn filter(&self, sizes: &[usize], fixed: bool) -> Result<(Vec<Peak>, Vec<Filter>), String> {
        let mut peaks = vec![Peak::default(); self.w * self.h];
        let mut scores = vec![0f32; peaks.len()];
        let mut filters = Vec::new();
        let stride = ((peaks.len() as f64 / 65536.).sqrt().ceil() as usize).max(1);
        for &side in sizes {
            self.boxes(side, &mut scores);
            let mut sample = vec![];
            for y in (0..self.h).step_by(stride) {
                let start = y * self.w + (y / stride * 17) % stride;
                if start >= (y + 1) * self.w {
                    continue;
                }
                sample.extend(
                    scores[start..(y + 1) * self.w].iter().step_by(stride).filter(|v| v.is_finite()).map(|v| *v as f64),
                );
            }
            if sample.len() < 64 {
                continue;
            }
            let (m, s) = robust(&mut sample);
            if !s.is_finite() || s <= 0. {
                continue;
            }
            let applied_shift = if fixed { 0. } else { m as f32 };
            // Bright wings can inflate the two-sided MAD. Estimate a second
            // width below the median and limit its effect on either sign.
            let lower_sigma = if sample.len() >= 1024 {
                let last = sample.len() - 1;
                let lo = *sample.select_nth_unstable_by(last / 10, f64::total_cmp).1;
                let hi = *sample.select_nth_unstable_by(last * 3 / 10, f64::total_cmp).1;
                Some((hi - lo) / (1.2815515655 - 0.5244005127))
            } else {
                None
            };
            let applied_scale = lower_sigma.filter(|&x| x > 0.).unwrap_or(s).clamp(0.8 * s, s).max(1.) as f32;
            filters.push(Filter {
                size_px: side,
                samples: sample.len(),
                median: m,
                mad_sigma: s,
                lower_sigma,
                applied_shift,
                applied_scale,
            });
            par::rows(self.threads, self.w, &mut peaks, |y, row| {
                for (p, &x) in row.iter_mut().zip(&scores[y * self.w..]) {
                    let z = (x - applied_shift) / applied_scale;
                    if z.is_finite() && (p.size == 0 || z.abs() > p.score.abs()) {
                        *p = Peak { score: z, size: side as u16 };
                    }
                }
            });
        }
        if filters.is_empty() {
            return Err(
                "no filter has enough valid sky for a scatter estimate. Check masks, scales and background".into()
            );
        }
        Ok((peaks, filters))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_boxes_equal_direct_sums_at_edges_and_strip_boundaries() {
        let (w, h) = (47, 295);
        let valid: Vec<u8> = (0..w * h).map(|i| u8::from((i * 3 + i / 47) % 17 > 2)).collect();
        let z: Vec<f32> =
            valid.iter().enumerate().map(|(i, &v)| v as f32 * ((i * 13 + 1) % 113) as f32 / 37. - v as f32).collect();
        let field = Field { w, h, z: &z, good: &valid, threads: 3 };
        let mut out = vec![0.; w * h];
        for side in [5, 17, 31] {
            let r = side / 2;
            field.boxes(side, &mut out);
            for y in [0usize, 2, 12, 126, 127, 128, 129, 255, 256, 274, 293, 294] {
                for x in 0..w {
                    let mut sum = 0.;
                    let mut n = 0;
                    for j in y.saturating_sub(r)..=(y + r).min(h - 1) {
                        for i in x.saturating_sub(r)..=(x + r).min(w - 1) {
                            sum += z[j * w + i] as f64;
                            n += valid[j * w + i] as usize;
                        }
                    }
                    let f = out[y * w + x];
                    if n * 100 >= 65 * side * side && valid[y * w + x] == 1 {
                        assert!((f as f64 - sum / (n as f64).sqrt()).abs() < 1e-5, "{x},{y},{side} - {f}");
                    } else {
                        assert!(f.is_nan())
                    }
                }
            }
        }
    }
}
