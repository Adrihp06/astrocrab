//! Intensity mapping for both viewers. No display operation changes a measurement.
use crate::cutout::picture::{Tone, tone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize, clap::ValueEnum)]
pub(super) enum Stretch {
    #[default]
    Auto,
    #[value(name = "zscale")]
    ZScale,
    #[value(name = "minmax")]
    MinMax,
    Linear,
    Log,
    Asinh,
}

pub(super) const CONTRAST: f64 = 0.25;

pub(super) fn pair(s: &str) -> Result<[f64; 2], String> {
    let (a, b) = s.split_once(',').ok_or("expected two numbers separated by a comma")?;
    let number = |x: &str| x.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or("expected finite values");
    Ok([number(a)?, number(b)?])
}

pub(super) fn limits(s: &str) -> Result<[f32; 2], String> {
    let [a, b] = pair(s)?.map(|x| x as f32);
    if !a.is_finite() || !b.is_finite() || a >= b {
        return Err("black and white must be finite, with black below white".into());
    }
    Ok([a, b])
}

/// A fit in rank space. All input samples are finite and sorted. Retain the
/// original ranks when clipping. A small or degenerate fit falls back to the
/// observed range, including sparse images with a flat background.
#[derive(Clone, Copy, Debug)]
struct ZScale {
    median: f64,
    span: f64,
    bounds: [f32; 2],
}

impl ZScale {
    fn fit(sample: &[f32]) -> Option<Self> {
        let n = sample.len();
        let bounds = [*sample.first()?, *sample.last()?];
        if bounds[0] >= bounds[1] {
            return None;
        }
        let centre = (n - 1) as f64 / 2.;
        let median = (f64::from(sample[(n - 1) / 2]) + f64::from(sample[n / 2])) / 2.;
        let mut good = vec![true; n];
        let mut span = 0.;
        let halo = n / 200;
        for pass in 0..5 {
            let mut count = 0.;
            let (mut sx, mut sy, mut sxx, mut sxy) = (0., 0., 0., 0.);
            for (i, &v) in sample.iter().enumerate() {
                if good[i] {
                    let x = i as f64 - centre;
                    let y = f64::from(v) - median;
                    count += 1.;
                    sx += x;
                    sy += y;
                    sxx += x * x;
                    sxy += x * y;
                }
            }
            if count < n.div_ceil(2).max(5) as f64 {
                span = 0.;
                break;
            }
            let slope = (count * sxy - sx * sy) / (count * sxx - sx * sx);
            if slope <= 0. || !slope.is_finite() {
                span = 0.;
                break;
            }
            span = slope * centre;
            if pass == 4 {
                break;
            }
            let intercept = (sy - slope * sx) / count;
            let residual = |i: usize| f64::from(sample[i]) - median - intercept - slope * (i as f64 - centre);
            let sigma = ((0..n).filter(|&i| good[i]).map(|i| residual(i).powi(2)).sum::<f64>() / (count - 1.)).sqrt();
            if sigma <= 0. {
                break;
            }
            let out: Vec<_> = (0..n).filter(|&i| good[i] && residual(i).abs() > 2.5 * sigma).collect();
            if out.is_empty() {
                break;
            }
            for i in out {
                good[i.saturating_sub(halo)..=(i + halo).min(n - 1)].fill(false);
            }
        }
        Some(Self { median, span, bounds })
    }

    fn limits(self, contrast: f64) -> [f32; 2] {
        let radius = self.span / contrast;
        let lo = self.bounds[0].max((self.median - radius) as f32);
        let hi = self.bounds[1].min((self.median + radius) as f32);
        if lo < hi { [lo, hi] } else { self.bounds }
    }
}

pub(super) fn extrema(pixels: &[f32]) -> Option<[f32; 2]> {
    let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
    for &v in pixels {
        if v.is_finite() {
            a = a.min(v);
            b = b.max(v);
        }
    }
    (a <= b).then_some([a, b])
}

#[derive(Clone)]
pub(super) struct Stats {
    tone: Option<Tone>,
    bright_area: Option<[f32; 2]>,
    pub(super) full: Option<[f32; 2]>,
    linear: Option<[f32; 2]>,
    z: Option<ZScale>,
}

/// If a broad, bright surface would clip in the field stretch, use linear
/// cuts for it. Neither one hot pixel nor a long narrow trail qualifies.
/// This is only a way to choose the display range, never a classification.
fn surface_range(p: &[f32], w: usize, sample: &[f32]) -> Option<[f32; 2]> {
    const STEP: usize = 6;
    const MARGIN: usize = 3 * STEP;
    if w <= 2 * MARGIN || p.len() / w <= 2 * MARGIN || sample.len() < 64 {
        return None;
    }
    let sky = f64::from(sample[sample.len() / 2]);
    let noise = sky - f64::from(sample[sample.len() * 16 / 100]);
    let limit = (sky + 100. * noise) as f32;
    let mut peak = limit;
    for y in (MARGIN..p.len() / w - MARGIN).step_by(STEP) {
        for x in (MARGIN..w - MARGIN).step_by(STEP) {
            let i = y * w + x;
            if p[i] <= peak || !p[i].is_finite() {
                continue;
            }
            if (y - MARGIN..=y + MARGIN).step_by(STEP).all(|row| {
                (x - MARGIN..=x + MARGIN).step_by(STEP).all(|col| {
                    let v = p[row * w + col];
                    v.is_finite() && v > limit
                })
            }) {
                // A single bad sample on the surface must not set the white level.
                let mut patch = [0f32; 9];
                for j in 0..3 {
                    let k = i - w - 1 + j * w;
                    patch[j * 3..j * 3 + 3].copy_from_slice(&p[k..k + 3]);
                }
                patch.sort_unstable_by(f32::total_cmp);
                if patch[4].is_finite() {
                    peak = peak.max(patch[4]);
                }
            }
        }
    }
    let lo = (sky - 2. * noise) as f32;
    let hi = (sky + 1.05 * (f64::from(peak) - sky)) as f32;
    (peak > limit && lo.is_finite() && hi.is_finite() && lo < hi).then_some([lo, hi])
}

impl Stats {
    pub(super) fn new(pixels: &[f32], width: usize) -> Self {
        Self::sample(pixels, width, extrema(pixels))
    }
    #[cfg(feature = "desktop")]
    pub(super) fn preview(pixels: &[f32], width: usize, how: Stretch) -> Self {
        // Avoid another full scan before detection unless the user asked for it.
        Self::sample(pixels, width, if how == Stretch::MinMax { extrema(pixels) } else { None })
    }
    fn sample(pixels: &[f32], width: usize, full: Option<[f32; 2]>) -> Self {
        let mut sample: Vec<_> =
            pixels.iter().step_by(pixels.len().div_ceil(60_000).max(1)).copied().filter(|v| v.is_finite()).collect();
        sample.sort_unstable_by(f32::total_cmp);
        let linear = if sample.len() >= 2 {
            let at = |q: f64| sample[(q * (sample.len() - 1) as f64).round() as usize];
            Some([at(0.01), at(0.995)]).filter(|[a, b]| a < b)
        } else {
            None
        };
        let full = full.or_else(|| Some([*sample.first()?, *sample.last()?]));
        let bright_area = surface_range(pixels, width, &sample);
        // One sample per equal-size interval. This also covers the last
        // part of frames whose size is not a multiple of the sample count.
        let n = pixels.len().min(1000);
        sample.clear();
        for i in 0..n {
            let x = (((2 * i + 1) as u64 * pixels.len() as u64) / (2 * n) as u64) as usize;
            if pixels[x].is_finite() {
                sample.push(pixels[x]);
            }
        }
        sample.sort_unstable_by(f32::total_cmp);
        Self { tone: tone(pixels), full, linear, bright_area, z: ZScale::fit(&sample) }
    }
    pub(super) fn mapping(&self, how: Stretch, limits: Option<[f32; 2]>, contrast: f64) -> Mapping<'_> {
        let cuts = match how {
            Stretch::Auto => self.bright_area,
            Stretch::ZScale => self.z.map(|z| z.limits(contrast)).or(self.full),
            Stretch::MinMax => self.full,
            _ => limits.or(self.linear).or(self.full),
        };
        Mapping { how, cuts, auto: self.tone.as_ref() }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Mapping<'a> {
    pub how: Stretch,
    pub cuts: Option<[f32; 2]>,
    auto: Option<&'a Tone>,
}

impl Mapping<'_> {
    #[inline]
    pub(super) fn grey(self, v: f32) -> Option<u8> {
        if !v.is_finite() {
            return None;
        }
        let Some([lo, hi]) = self.cuts else {
            return Some(self.auto.map_or(127, |t| t.grey(v)));
        };
        if lo >= hi {
            return Some(127);
        }
        let t = ((f64::from(v) - f64::from(lo)) / (f64::from(hi) - f64::from(lo))).clamp(0., 1.);
        let y = match self.how {
            Stretch::Log => (1. + 1000. * t).ln() / 1001f64.ln(),
            Stretch::Asinh => (10. * t).asinh() / 10f64.asinh(),
            _ => t,
        };
        Some((y * 255.).round() as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_protects_a_bright_surface_but_ignores_defects_and_compact_sources() {
        let mut p: Vec<_> = (0..256 * 256).map(|i| (i % 5 + 496) as f32).collect();
        p[768..1024].fill(50_000.);
        p[145] = 60_000.;
        let map = |p: &[f32]| Stats::new(p, 256).mapping(Stretch::Auto, None, CONTRAST).cuts;
        for y in 90..100 {
            p[256 * y + 90..256 * y + 100].fill(48_000.);
        }
        assert_eq!(map(&p), None);
        for y in 80..160 {
            p[256 * y + 80..256 * y + 160].fill(4500.);
        }
        p[120 * 256 + 120] = 65_000.;
        let [a, b] = map(&p).unwrap();
        assert!(a < 498. && b > 4500. && b < 5000.);
        let s = Stats::new(&p, 256);
        let m = s.mapping(Stretch::Auto, None, CONTRAST);
        assert!(m.grey(3700.) < m.grey(4500.));
        assert_eq!(s.mapping(Stretch::MinMax, None, CONTRAST).cuts, Some([496., 65_000.]));
    }
    #[test]
    fn fit_clips_stars_and_retains_original_ranks() {
        let mut s: Vec<_> = (0..1000).map(|i| (i - 500) as f32).collect();
        s[0] = -1e8;
        s[999] = 1e8;
        let z = ZScale::fit(&s).unwrap();
        assert_eq!(z.limits(1.), [-500., 499.]);
        assert_eq!(z.limits(0.25), [-1998.5, 1997.5]);
        assert_eq!(z.limits(2.), [-250.25, 249.25]);
    }
    #[test]
    fn finite_range_handles_sparse_and_constant_images() {
        for v in [vec![], vec![f32::NAN, f32::INFINITY], vec![8.; 1200], vec![3., 4., 5.]] {
            let stats = Stats::new(&v, 1);
            let map = stats.mapping(Stretch::ZScale, None, CONTRAST);
            assert_eq!(map.cuts, extrema(&v));
            assert_eq!(map.grey(f32::NAN), None);
        }
        let mut a = vec![0.; 100_000];
        a[4444] = 4849.;
        let st = Stats::new(&a, 1000);
        for how in [Stretch::ZScale, Stretch::Linear, Stretch::MinMax] {
            let map = st.mapping(how, None, CONTRAST);
            assert_eq!(map.grey(4849.), Some(255));
            assert_eq!(map.grey(0.), Some(0));
        }
    }
    #[test]
    fn extreme_and_partly_masked_samples_do_not_overflow() {
        let st = Stats::new(&[f32::NAN, f32::MIN, 0., f32::MAX, f32::NEG_INFINITY], 5);
        let m = st.mapping(Stretch::MinMax, None, CONTRAST);
        assert_eq!(m.grey(0.), Some(128));
        assert_eq!(m.grey(f32::INFINITY), None);
        for bad in ["-3,-4", "2,2", "3,NaN", "-inf,5", "10,1e50", "1", "1,2,3"] {
            assert!(limits(bad).is_err());
        }
    }
}
