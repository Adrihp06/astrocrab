//! Moving the reference onto the pixels of the science image: where each science pixel falls in the reference (the two
//! WCS and, once measured, a polynomial correction from the stars) and a Lanczos resampling there.
use super::par;
use crabfits::Sky;

/// Terms of a polynomial of the position (u, v) in the science image, each in [-1, 1]: 1, u, v, u^2, uv, v^2.
pub const TERMS: [usize; 3] = [1, 3, 6];

pub fn terms(order: usize, u: f64, v: f64) -> Vec<f64> {
    let all = [1.0, u, v, u * u, u * v, v * v];
    all[..TERMS[order]].to_vec()
}

/// Offsets of the reference position, in reference pixels, as a polynomial of the science pixel.
#[derive(Debug, Clone, Default)]
pub struct Correction {
    pub order: usize,
    pub centre: (f64, f64),
    pub half: (f64, f64),
    pub dx: Vec<f64>,
    pub dy: Vec<f64>,
}

impl Correction {
    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        if self.dx.is_empty() {
            return (0.0, 0.0);
        }
        let t = terms(self.order, (x - self.centre.0) / self.half.0, (y - self.centre.1) / self.half.1);
        (t.iter().zip(&self.dx).map(|(a, b)| a * b).sum(), t.iter().zip(&self.dy).map(|(a, b)| a * b).sum())
    }
}

/// For a grid of science pixels (0-based), the position in the reference (0-based), kept at some pixels apart and
/// interpolated in between: the WCS is smooth, and this is checked against the exact one.
pub struct Mapping {
    w: usize,
    h: usize,
    step: (f64, f64),
    nx: usize,
    ny: usize,
    gx: Vec<f32>,
    gy: Vec<f32>,
    pub correction: Correction,
    /// Largest difference, in reference pixels, between the interpolation and the exact WCS at the test points
    pub interpolation_error: f64,
}

impl Mapping {
    pub fn new(science: &Sky, reference: &Sky, w: usize, h: usize, threads: usize) -> Self {
        let mut step = 16;
        loop {
            let m = Self::build(science, reference, w, h, step, threads);
            if m.interpolation_error < 0.02 || step <= 2 {
                return m;
            }
            step /= 2;
        }
    }

    fn exact(science: &Sky, reference: &Sky, x: f64, y: f64) -> Option<(f64, f64)> {
        let (ra, dec) = science.to_sky(x + 1.0, y + 1.0);
        reference.to_pixel(ra, dec).map(|(a, b)| (a - 1.0, b - 1.0))
    }

    fn build(science: &Sky, reference: &Sky, w: usize, h: usize, step: usize, threads: usize) -> Self {
        let (nx, ny) = ((w - 1).div_ceil(step) + 1, (h - 1).div_ceil(step) + 1);
        // Nodes evenly spread from the first pixel to the last.
        let spacing = ((w - 1) as f64 / (nx - 1).max(1) as f64, (h - 1) as f64 / (ny - 1).max(1) as f64);
        let nodes: Vec<(usize, usize)> = (0..ny).flat_map(|j| (0..nx).map(move |i| (i, j))).collect();
        let pos = par::map(threads, &nodes, |&(i, j)| {
            Self::exact(science, reference, i as f64 * spacing.0, j as f64 * spacing.1)
        });
        let gx = pos.iter().map(|p| p.map_or(f32::NAN, |p| p.0 as f32)).collect();
        let gy = pos.iter().map(|p| p.map_or(f32::NAN, |p| p.1 as f32)).collect();
        let mut m =
            Self { w, h, step: spacing, nx, ny, gx, gy, correction: Correction::default(), interpolation_error: 0.0 };
        // Points that are not nodes, spread over the image.
        let mut worst: f64 = 0.0;
        for k in 0..400 {
            let (x, y) = ((k * 7919 + 13) % w, (k * 104_729 + 29) % h);
            let (a, b) = (m.nominal(x as f64, y as f64), Self::exact(science, reference, x as f64, y as f64));
            if let (Some(a), Some(b)) = (a, b) {
                worst = worst.max((a.0 - b.0).hypot(a.1 - b.1));
            }
        }
        m.interpolation_error = worst;
        m
    }

    /// Without the correction: bilinear between nodes. `None` where a node has no position.
    fn nominal(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (gx, gy) = ((x / self.step.0).min((self.nx - 1) as f64), (y / self.step.1).min((self.ny - 1) as f64));
        let (i, j) = ((gx.floor() as usize).min(self.nx - 2), (gy.floor() as usize).min(self.ny - 2));
        let (fx, fy) = (gx - i as f64, gy - j as f64);
        let at = |t: &[f32], a: usize, b: usize| t[b * self.nx + a] as f64;
        let mix = |t: &[f32]| {
            (at(t, i, j) * (1.0 - fx) + at(t, i + 1, j) * fx) * (1.0 - fy)
                + (at(t, i, j + 1) * (1.0 - fx) + at(t, i + 1, j + 1) * fx) * fy
        };
        let (a, b) = (mix(&self.gx), mix(&self.gy));
        (a.is_finite() && b.is_finite()).then_some((a, b))
    }

    /// Where the science pixel (0-based) falls in the reference (0-based), with the correction.
    pub fn at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (a, b) = self.nominal(x, y)?;
        let (dx, dy) = self.correction.at(x, y);
        Some((a + dx, b + dy))
    }

    pub fn nominal_at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        self.nominal(x, y)
    }

    pub fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }
}

const LUT: usize = 1024;

fn table() -> &'static [f32; 3 * LUT + 2] {
    static T: std::sync::OnceLock<[f32; 3 * LUT + 2]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0.0f32; 3 * LUT + 2];
        for (i, v) in t.iter_mut().enumerate().take(3 * LUT + 1) {
            let x = i as f64 / LUT as f64;
            *v = if x == 0.0 {
                1.0
            } else {
                let p = std::f64::consts::PI * x;
                ((p.sin() / p) * ((p / 3.0).sin() / (p / 3.0))) as f32
            };
        }
        t
    })
}

#[inline]
fn lanczos(t: &[f32; 3 * LUT + 2], x: f64) -> f32 {
    let a = x.abs() * LUT as f64;
    if a >= (3 * LUT) as f64 {
        return 0.0;
    }
    let i = a as usize;
    let f = (a - i as f64) as f32;
    t[i] * (1.0 - f) + t[i + 1] * f
}

/// What happened at a pixel of the resampled image.
pub mod flag {
    pub const OK: u8 = 0;
    /// The place is outside the reference, or its WCS has no position there
    pub const OUTSIDE: u8 = 1;
    /// A pixel of the reference without data is among the closest four
    pub const NO_DATA: u8 = 2;
    /// Bilinear instead of Lanczos, because the wider window reached a pixel without data or the border
    pub const SOFT: u8 = 4;
}

pub struct Resampled {
    pub px: Vec<f32>,
    pub flags: Vec<u8>,
    /// Mean over the pixels of the sum of the squared weights: how much white noise loses by being interpolated
    pub noise_factor: f64,
}

/// Samples `src` (`sw` x `sh`) at the position that `map` gives for every pixel of the science grid.
pub fn lanczos3(src: &[f32], sw: usize, sh: usize, map: &Mapping, threads: usize) -> Resampled {
    let (w, h) = map.size();
    let t = table();
    let mut px = vec![f32::NAN; w * h];
    let mut flags = vec![flag::OUTSIDE; w * h];
    let mut sums = vec![(0.0f64, 0usize); h];
    {
        // Both outputs are filled together, row by row.
        let rows: Vec<(usize, (&mut [f32], &mut [u8], &mut (f64, usize)))> = px
            .chunks_mut(w)
            .zip(flags.chunks_mut(w))
            .zip(sums.iter_mut())
            .map(|((a, b), c)| (a, b, c))
            .enumerate()
            .collect();
        let queue = std::sync::Mutex::new(rows.into_iter());
        let work = || {
            loop {
                let Some((y, (prow, frow, sum))) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
                for x in 0..w {
                    let Some((sx, sy)) = map.at(x as f64, y as f64) else { continue };
                    if !(sx >= 0.0 && sy >= 0.0 && sx <= (sw - 1) as f64 && sy <= (sh - 1) as f64) {
                        continue;
                    }
                    let (ix, iy) = (
                        (sx.floor() as usize).min(sw.saturating_sub(2)),
                        (sy.floor() as usize).min(sh.saturating_sub(2)),
                    );
                    let (fx, fy) = (sx - ix as f64, sy - iy as f64);
                    let at = |a: usize, b: usize| src[b * sw + a];
                    let (v00, v10, v01, v11) = (at(ix, iy), at(ix + 1, iy), at(ix, iy + 1), at(ix + 1, iy + 1));
                    let (wx2, wy2) = ([1.0 - fx, fx], [1.0 - fy, fy]);
                    let corners = [
                        (v00, wx2[0] * wy2[0]),
                        (v10, wx2[1] * wy2[0]),
                        (v01, wx2[0] * wy2[1]),
                        (v11, wx2[1] * wy2[1]),
                    ];
                    let present: f64 = corners.iter().filter(|(v, _)| v.is_finite()).map(|(_, k)| *k).sum();
                    if present < 0.999 {
                        // A pixel without data among the four: what is left is used only if it is most of the weight,
                        // renormalised, and flagged as soft; else there is no data here.
                        if present >= 0.6 {
                            let v: f64 =
                                corners.iter().filter(|(v, _)| v.is_finite()).map(|(v, k)| *v as f64 * k).sum();
                            prow[x] = (v / present) as f32;
                            frow[x] = flag::SOFT;
                            sum.0 += corners
                                .iter()
                                .filter(|(v, _)| v.is_finite())
                                .map(|(_, k)| (k / present).powi(2))
                                .sum::<f64>();
                            sum.1 += 1;
                        } else {
                            frow[x] = flag::NO_DATA;
                        }
                        continue;
                    }
                    let bilinear = |frow: &mut [u8], prow: &mut [f32], sum: &mut (f64, usize)| {
                        // Only the corners with data count, and the weights are renormalised (present >= 0.6 here).
                        let live: Vec<(f32, f64)> = corners.iter().filter(|(v, _)| v.is_finite()).copied().collect();
                        let v: f64 = live.iter().map(|(v, k)| *v as f64 * k).sum::<f64>() / present;
                        prow[x] = v as f32;
                        frow[x] = flag::SOFT;
                        sum.0 += live.iter().map(|(_, k)| (k / present).powi(2)).sum::<f64>();
                        sum.1 += 1;
                    };
                    if ix < 2 || iy < 2 || ix + 3 >= sw || iy + 3 >= sh {
                        bilinear(frow, prow, sum);
                        continue;
                    }
                    let (mut wx, mut wy) = ([0.0f32; 6], [0.0f32; 6]);
                    for k in 0..6 {
                        wx[k] = lanczos(t, fx - (k as f64 - 2.0));
                        wy[k] = lanczos(t, fy - (k as f64 - 2.0));
                    }
                    let (nx, ny): (f32, f32) = (wx.iter().sum(), wy.iter().sum());
                    let mut acc = 0.0f32;
                    let mut finite = true;
                    for (k, wyk) in wy.iter().enumerate() {
                        let row = &src[(iy + k - 2) * sw + ix - 2..][..6];
                        let mut line = 0.0f32;
                        for (m, wxm) in wx.iter().enumerate() {
                            line += wxm * row[m];
                        }
                        finite &= line.is_finite();
                        acc += wyk * line;
                    }
                    if !finite {
                        bilinear(frow, prow, sum);
                        continue;
                    }
                    prow[x] = acc / (nx * ny);
                    frow[x] = flag::OK;
                    let (sx2, sy2): (f32, f32) = (wx.iter().map(|v| v * v).sum(), wy.iter().map(|v| v * v).sum());
                    sum.0 += (sx2 * sy2 / (nx * nx * ny * ny)) as f64;
                    sum.1 += 1;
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
    }
    let (total, n) = sums.iter().fold((0.0, 0usize), |a, b| (a.0 + b.0, a.1 + b.1));
    Resampled { px, flags, noise_factor: if n > 0 { total / n as f64 } else { f64::NAN } }
}
