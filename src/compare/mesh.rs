//! Local sky and noise of an image, by blocks, robust to stars and to gradients: each block is fitted with a plane and
//! its noise is the clipped scatter about that plane.
use super::par;

pub struct Mesh {
    w: usize,
    h: usize,
    block: usize,
    nx: usize,
    ny: usize,
    sky: Vec<f32>,
    sigma: Vec<f32>,
    /// Median over the blocks
    pub typical_sigma: f32,
    pub typical_sky: f32,
}

/// Median and the width that the half of the values below it, or the half above it, say, whichever is smaller: a galaxy or a
/// source adds light on one side only, and the other side still has the noise.
fn one_sided(v: &[f64]) -> (f64, f64) {
    let mut a: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    let m = par::median(&mut a);
    let mut lo: Vec<f64> = a.iter().filter(|x| **x < m).map(|x| m - x).collect();
    let mut hi: Vec<f64> = a.iter().filter(|x| **x > m).map(|x| x - m).collect();
    let (l, h) = (1.4826 * par::median(&mut lo), 1.4826 * par::median(&mut hi));
    (
        m,
        match (l.is_finite(), h.is_finite()) {
            (true, true) => l.min(h),
            (true, false) => l,
            (false, true) => h,
            _ => 0.0,
        },
    )
}

/// Sky at the middle of the block and the noise about a clipped quadratic surface: a plane would leave the curvature of a
/// galaxy in the noise.
fn block_fit(vals: &[(f64, f64, f64)]) -> Option<(f64, f64)> {
    let mut keep: Vec<bool> = vec![true; vals.len()];
    let (mut c0, mut sigma) = (0.0, 0.0);
    for round in 0..10 {
        let (mut rows, mut ys, mut ws) = (vec![], vec![], vec![]);
        for (p, _) in vals.iter().zip(&keep).filter(|(_, k)| **k) {
            rows.push(vec![1.0, p.0, p.1, p.0 * p.0, p.0 * p.1, p.1 * p.1]);
            ys.push(p.2);
            ws.push(1.0);
        }
        if rows.len() < 100 {
            return None;
        }
        let c = super::align::least_squares(&rows, &ys, &ws)?;
        c0 = c[0];
        let model = |p: &(f64, f64, f64)| {
            c[0] + c[1] * p.0 + c[2] * p.1 + c[3] * p.0 * p.0 + c[4] * p.0 * p.1 + c[5] * p.1 * p.1
        };
        let res: Vec<f64> = vals.iter().map(|p| p.2 - model(p)).collect();
        let used: Vec<f64> = res.iter().zip(&keep).filter(|(_, k)| **k).map(|(r, _)| *r).collect();
        let (m0, s) = one_sided(&used);
        sigma = s.max(0.0);
        if round == 9 {
            break;
        }
        let limit = 3.0 * sigma.max(1e-30);
        for (k, r) in keep.iter_mut().zip(&res) {
            *k = (r - m0).abs() <= limit;
        }
    }
    Some((c0, sigma))
}

impl Mesh {
    /// `None` if no block has enough pixels with data.
    pub fn new(px: &[f32], w: usize, h: usize, block: usize, threads: usize) -> Option<Self> {
        let (nx, ny) = (w.div_ceil(block), h.div_ceil(block));
        let blocks: Vec<(usize, usize)> = (0..ny).flat_map(|j| (0..nx).map(move |i| (i, j))).collect();
        let fits = par::map(threads, &blocks, |&(i, j)| {
            let (x0, y0) = (i * block, j * block);
            let (x1, y1) = ((x0 + block).min(w), (y0 + block).min(h));
            let total = (x1 - x0) * (y1 - y0);
            let stride = ((total as f64 / 3000.0).sqrt().ceil() as usize).max(1);
            let mut vals = vec![];
            for y in (y0..y1).step_by(stride) {
                for x in (x0..x1).step_by(stride) {
                    let v = px[y * w + x];
                    if v.is_finite() {
                        let (u, t) = (
                            (x as f64 - (x0 + x1) as f64 / 2.0) / block as f64,
                            (y as f64 - (y0 + y1) as f64 / 2.0) / block as f64,
                        );
                        vals.push((u, t, v as f64));
                    }
                }
            }
            if (vals.len() as f64) < 0.25 * (total as f64 / (stride * stride) as f64) {
                return None;
            }
            block_fit(&vals)
        });
        let mut sky: Vec<f32> = fits.iter().map(|f| f.map_or(f32::NAN, |f| f.0 as f32)).collect();
        let mut sigma: Vec<f32> = fits.iter().map(|f| f.map_or(f32::NAN, |f| f.1 as f32)).collect();
        let mut good: Vec<f64> = sigma.iter().filter(|s| s.is_finite() && **s > 0.0).map(|s| *s as f64).collect();
        let mut skies: Vec<f64> = sky.iter().filter(|s| s.is_finite()).map(|s| *s as f64).collect();
        if good.is_empty() {
            return None;
        }
        let (typical_sigma, typical_sky) = (par::median(&mut good) as f32, par::median(&mut skies) as f32);
        // A block without noise (a flat region of zeros) takes the typical one: it has no data to say otherwise.
        for s in &mut sigma {
            if s.is_finite() && *s <= 0.0 {
                *s = f32::NAN;
            }
        }
        // Holes take the average of their neighbours, until every block has a value.
        for _ in 0..(nx + ny) {
            if sigma.iter().all(|s| s.is_finite()) && sky.iter().all(|s| s.is_finite()) {
                break;
            }
            let (os, ok) = (sigma.clone(), sky.clone());
            for j in 0..ny {
                for i in 0..nx {
                    for (old, new) in [(&os, &mut sigma), (&ok, &mut sky)] {
                        if old[j * nx + i].is_finite() {
                            continue;
                        }
                        let near: Vec<f32> = [(i.wrapping_sub(1), j), (i + 1, j), (i, j.wrapping_sub(1)), (i, j + 1)]
                            .iter()
                            .filter(|(a, b)| *a < nx && *b < ny)
                            .map(|(a, b)| old[b * nx + a])
                            .filter(|v| v.is_finite())
                            .collect();
                        if !near.is_empty() {
                            new[j * nx + i] = near.iter().sum::<f32>() / near.len() as f32;
                        }
                    }
                }
            }
        }
        Some(Self { w, h, block, nx, ny, sky, sigma, typical_sigma, typical_sky })
    }

    fn weights(&self, v: f64, n: usize) -> (usize, usize, f32) {
        let g = (v / self.block as f64 - 0.5).clamp(0.0, (n - 1) as f64);
        let i = g.floor() as usize;
        (i, (i + 1).min(n - 1), (g - i as f64) as f32)
    }

    fn at(&self, table: &[f32], x: usize, y: usize) -> f32 {
        let ((i0, i1, fx), (j0, j1, fy)) =
            (self.weights(x as f64 + 0.5, self.nx), self.weights(y as f64 + 0.5, self.ny));
        let t = |i, j| table[j * self.nx + i];
        let top = t(i0, j0) * (1.0 - fx) + t(i1, j0) * fx;
        let bottom = t(i0, j1) * (1.0 - fx) + t(i1, j1) * fx;
        top * (1.0 - fy) + bottom * fy
    }

    pub fn sigma_at(&self, x: usize, y: usize) -> f32 {
        self.at(&self.sigma, x.min(self.w - 1), y.min(self.h - 1))
    }
    pub fn sky_at(&self, x: usize, y: usize) -> f32 {
        self.at(&self.sky, x.min(self.w - 1), y.min(self.h - 1))
    }

    pub fn sigma_map(&self, threads: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; self.w * self.h];
        par::rows(threads, self.w, &mut out, |y, row| {
            for (x, v) in row.iter_mut().enumerate() {
                *v = self.sigma_at(x, y);
            }
        });
        out
    }
}
