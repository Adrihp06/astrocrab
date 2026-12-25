//! The matched filter: a Gaussian as wide as the images of the stars.
use super::Frame;
use super::mesh::Mesh;

/// Columns filtered at a time: with all their rows, they fit in the cache.
const BLOCK: usize = 512;

pub struct Filter {
    /// Half of the kernel, from its centre
    half: Vec<f32>,
}

/// What one thread needs to filter: the last rows, already filtered along x.
#[derive(Default)]
pub struct Rows {
    kept: Vec<f32>,
    line: Vec<f32>,
    sky: Vec<f32>,
    inverse: Vec<f32>,
    pub out: Vec<f32>,
}

impl Filter {
    /// `noise` is how much wider than white noise the filtered noise is.
    pub fn new(sigma: f32, noise: f32) -> Self {
        let reach = (3.0 * sigma).ceil().max(1.0) as usize;
        let mut half: Vec<f32> = (0..=reach).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
        // White noise of 1 comes out as 1.
        let power = half[0] * half[0] + 2.0 * half[1..].iter().map(|k| k * k).sum::<f32>();
        half.iter_mut().for_each(|k| *k /= power.sqrt() * noise.sqrt());
        Self { half }
    }

    pub fn reach(&self) -> usize {
        self.half.len() - 1
    }

    /// Filters the rows `ys`, in units of the noise, and gives them one by one.
    pub fn run(
        &self,
        f: &Frame,
        mesh: &Mesh,
        ys: std::ops::Range<usize>,
        r: &mut Rows,
        mut give: impl FnMut(usize, &[f32]),
    ) {
        let (reach, w) = (self.reach(), f.width);
        let rows = 2 * reach + 1;
        r.kept.clear();
        r.kept.resize(rows * w, 0.0);
        r.line.clear();
        r.line.resize(w + 2 * reach, 0.0);
        for v in [&mut r.sky, &mut r.inverse, &mut r.out] {
            v.resize(w, 0.0);
        }
        // Row `y` of the image is kept in place `y % rows`. Out of the image there is only sky.
        for y in ys.start.saturating_sub(reach)..ys.end + reach {
            let kept = &mut r.kept[y % rows * w..][..w];
            if y < f.height {
                mesh.row(y, 0..w, &mut r.sky, &mut r.inverse);
                let cells = r.line[reach..].iter_mut().zip(f.row(y)).zip(&r.sky).zip(&r.inverse);
                for (((o, p), s), i) in cells {
                    let v = (p - s) * i;
                    *o = if v.abs() < f32::MAX { v } else { 0.0 };
                }
                self.along(&r.line, kept);
            } else {
                kept.fill(0.0);
            }
            if y < ys.start + reach {
                continue;
            }
            let middle = y - reach;
            for from in (0..w).step_by(BLOCK) {
                let to = (from + BLOCK).min(w);
                let out = &mut r.out[from..to];
                let row = |y: usize| &r.kept[y % rows * w..][from..to];
                out.iter_mut().zip(row(middle)).for_each(|(o, a)| *o = a * self.half[0]);
                for (d, k) in self.half.iter().enumerate().skip(1) {
                    let below = row(middle + d);
                    if middle >= d {
                        out.iter_mut().zip(row(middle - d)).zip(below).for_each(|((o, a), b)| *o += (a + b) * k);
                    } else {
                        out.iter_mut().zip(below).for_each(|(o, b)| *o += b * k);
                    }
                }
            }
            give(middle, &r.out);
        }
    }

    /// One row. `line` has `reach` more pixels at each end.
    fn along(&self, line: &[f32], out: &mut [f32]) {
        let (reach, w) = (self.reach(), out.len());
        for from in (0..w).step_by(BLOCK) {
            let out = &mut out[from..(from + BLOCK).min(w)];
            let at = &line[from + reach..];
            out.iter_mut().zip(at).for_each(|(o, a)| *o = a * self.half[0]);
            for (d, k) in self.half.iter().enumerate().skip(1) {
                let (left, right) = (&line[from + reach - d..], &line[from + reach + d..]);
                out.iter_mut().zip(left).zip(right).for_each(|((o, a), b)| *o += (a + b) * k);
            }
        }
    }
}
