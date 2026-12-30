//! Smooth local sky and scatter. The grid centres are the actual centres
//! of equal subdivisions, including the two partial edge pixels.
use crate::aperture::{median, robust};
use crate::compare::par;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Node {
    pub sky: f32,
    pub noise: f32,
    pub samples: usize,
}
#[derive(Serialize)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub cell_width_px: f64,
    pub cell_height_px: f64,
    pub fallback_cells: usize,
    pub nodes: Vec<Node>,
}

fn location(i: usize, size: usize, n: usize) -> (usize, usize, f32) {
    let v = ((i as f64 + 0.5) * n as f64 / size as f64 - 0.5).clamp(0., (n - 1) as f64);
    let at = v as usize;
    (at, (at + 1).min(n - 1), (v - at as f64) as f32)
}
fn local(mut v: Vec<f64>) -> Option<Node> {
    for _ in 0..3 {
        if v.len() < 48 {
            return None;
        }
        let (m, s) = robust(&mut v);
        if !s.is_finite() || s <= 0. || s > f32::MAX as f64 {
            return None;
        }
        let before = v.len();
        v.retain(|x| (x - m).abs() <= 3.0 * s);
        if v.len() == before {
            return Some(Node { sky: m as f32, noise: s as f32, samples: v.len() });
        }
    }
    let (m, s) = robust(&mut v);
    (v.len() >= 48 && s > 0. && s <= f32::MAX as f64).then_some(Node {
        sky: m as f32,
        noise: s as f32,
        samples: v.len(),
    })
}
impl Grid {
    pub fn fit(p: &[f32], w: usize, h: usize, cell: usize, level: Option<f32>, threads: usize) -> Result<Self, String> {
        let nx = ((w + cell / 2) / cell).max(1);
        let ny = ((h + cell / 2) / cell).max(1);
        let jobs: Vec<_> = (0..nx * ny).collect();
        let estimates = par::map(threads, &jobs, |&i| {
            let (x, y) = (i % nx, i / nx);
            let (left, right) = (x * w / nx, (x + 1) * w / nx);
            let (bottom, top) = (y * h / ny, (y + 1) * h / ny);
            // Stratified sampling. Change the phase across rows and columns
            // to avoid sampling the same detector pattern in every block.
            let step = ((right - left).min(top - bottom) / 48).max(1);
            let mut v = Vec::with_capacity(((right - left) / step + 1) * ((top - bottom) / step + 1));
            for j in (bottom..top).step_by(step) {
                for k in (left..right).step_by(step) {
                    let u = (k + (j / step * 7 + k / step * 13 + i) % step).min(right - 1);
                    let t = (j + (k / step * 11 + j / step * 3 + i) % step).min(top - 1);
                    let a = p[t * w + u];
                    if a.is_finite() {
                        v.push(a as f64)
                    }
                }
            }
            local(v)
        });
        let mut sky: Vec<_> = estimates.iter().flatten().map(|s| s.sky as f64).collect();
        let mut noise: Vec<_> = estimates.iter().flatten().map(|s| s.noise as f64).collect();
        if sky.is_empty() {
            return Err("no sky cell with at least 48 usable samples and measurable noise".into());
        }
        let fallback_cells = jobs.len() - sky.len();
        let fallback = Node { sky: median(&mut sky) as f32, noise: median(&mut noise) as f32, samples: 0 };
        let nodes = estimates
            .into_iter()
            .map(|v| {
                let mut n = v.unwrap_or(fallback);
                if let Some(b) = level {
                    n.sky = b
                }
                n
            })
            .collect();
        Ok(Self {
            columns: nx,
            rows: ny,
            cell_width_px: w as f64 / nx as f64,
            cell_height_px: h as f64 / ny as f64,
            nodes,
            fallback_cells,
        })
    }

    pub fn value(&self, x: usize, y: usize, w: usize, h: usize) -> (f32, f32) {
        let col = location(x, w, self.columns);
        self.eval(col, location(y, h, self.rows))
    }

    #[inline]
    fn eval(&self, (i, j, s): (usize, usize, f32), (a, b, t): (usize, usize, f32)) -> (f32, f32) {
        let row = |k| {
            let left: Node = self.nodes[k * self.columns + i];
            let right: Node = self.nodes[k * self.columns + j];
            (left.sky * (1. - s) + right.sky * s, left.noise * (1. - s) + right.noise * s)
        };
        let (p, r) = row(a);
        let (q, u) = row(b);
        (p * (1. - t) + q * t, r * (1. - t) + u * t)
    }

    pub fn standardize(&self, p: &[f32], w: usize, h: usize, threads: usize) -> Vec<f32> {
        let cols: Vec<_> = (0..w).map(|i| location(i, w, self.columns)).collect();
        let mut z = vec![0.; w * h];
        par::rows(threads, w, &mut z, |j, row| {
            let y = location(j, h, self.rows);
            for ((v, &a), &x) in row.iter_mut().zip(&p[j * w..]).zip(&cols) {
                let (bg, s) = self.eval(x, y);
                *v = (a - bg) / s;
            }
        });
        z
    }
}

/// Grow excursions of either sign. Keep a separate copy of the input
/// invalid mask so a missing column never becomes a bright source.
pub fn mask(z: &mut [f32], w: usize, h: usize, clip: f32, grow: usize, saturated: &[u8]) -> Vec<u8> {
    let mut hot = vec![0u8; z.len()];
    for (m, v) in hot.iter_mut().zip(z.iter()) {
        *m = u8::from(v.is_finite() && v.abs() >= clip);
    }
    for (h, &s) in hot.iter_mut().zip(saturated) {
        *h |= s
    }
    dilate(&mut hot, w, h, grow);
    for (v, state) in z.iter_mut().zip(&mut hot) {
        let good = *state == 0 && v.is_finite();
        *state = u8::from(good);
        if !good {
            *v = 0.;
        }
    }
    hot
}

pub(super) fn remove_saturation(p: &mut [f32], w: usize, h: usize, limit: f32, grow: usize) -> usize {
    if !p.iter().any(|&v| v >= limit) {
        return 0;
    }
    let mut hot = p.iter().map(|&v| u8::from(v >= limit)).collect::<Vec<_>>();
    dilate(&mut hot, w, h, grow);
    let mut n = 0;
    for (v, state) in p.iter_mut().zip(hot) {
        if state > 0 {
            *v = f32::NAN;
            n += 1;
        }
    }
    n
}

fn dilate(hot: &mut [u8], w: usize, h: usize, grow: usize) {
    // Two sliding counts dilate a square without a loop per bright pixel.
    let mut pass = vec![0u8; hot.len()];
    let mut columns = vec![0i32; w];
    for y in 0..h {
        let mut count = 0i32;
        let row = &hot[y * w..][..w];
        for &v in &row[..grow.min(w)] {
            count += v as i32
        }
        for (x, out) in pass[y * w..][..w].iter_mut().enumerate() {
            if x + grow < w {
                count += row[x + grow] as i32
            }
            if x > grow {
                count -= row[x - grow - 1] as i32
            }
            *out = u8::from(count > 0);
        }
    }
    for row in pass.chunks_exact(w).take(grow) {
        for (c, &v) in columns.iter_mut().zip(row) {
            *c += v as i32
        }
    }
    for y in 0..h {
        if y + grow < h {
            for (c, &v) in columns.iter_mut().zip(&pass[(y + grow) * w..]) {
                *c += v as i32
            }
        }
        if y > grow {
            for (c, &v) in columns.iter_mut().zip(&pass[(y - grow - 1) * w..]) {
                *c -= v as i32
            }
        }
        for (x, &c) in columns.iter().enumerate() {
            let i = y * w + x;
            hot[i] = u8::from(c > 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masks_do_not_wrap_around_a_row() {
        let mut f = vec![0.; 35];
        f[7] = -12.;
        f[13] = f32::NAN;
        let mut sat = vec![0; 35];
        sat[32] = 1;
        let out = mask(&mut f, 7, 5, 5., 1, &sat);
        for (i, &v) in out.iter().enumerate() {
            let (x, y) = (i % 7, i / 7);
            assert_eq!(v == 0, (x <= 1 && y < 3) || i == 13 || ((3..=5).contains(&x) && y >= 3));
        }
    }
}
