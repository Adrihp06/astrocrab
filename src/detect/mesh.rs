//! Sky level and noise of each zone of the image, whatever the sources in it.
use super::{Frame, each};

/// Side of the zones, in pixels: wide for a star, narrow for the changes of the sky.
const SIDE: usize = 64;
const BINS: usize = 256;

/// Sky and noise in the centres of the zones; between them, a straight line in each direction.
pub struct Mesh {
    x: Axis,
    y: Axis,
    sky: Vec<f32>,
    /// One over the noise (1 sigma) of a pixel
    inverse: Vec<f32>,
    /// Zones with a sky of their own, neither filled nor empty
    pub good: Vec<bool>,
}

/// The zones along one side of the image.
struct Axis {
    size: usize,
    n: usize,
}

impl Axis {
    fn new(size: usize) -> Self {
        Self { size, n: ((size + SIDE / 2) / SIDE).max(1) }
    }
    fn edge(&self, i: usize) -> usize {
        i * self.size / self.n
    }
    fn centre(&self, i: usize) -> f32 {
        (self.edge(i) + self.edge(i + 1) - 1) as f32 / 2.0
    }
    /// Zone whose centre comes before a pixel, and how far the pixel is towards the next one.
    fn place(&self, at: f32) -> (usize, usize, f32) {
        let mut i = ((at.max(0.0) as usize * self.n) / self.size).min(self.n - 1);
        if self.centre(i) > at {
            i = i.saturating_sub(1);
        }
        if i + 1 >= self.n {
            return (i, i, 0.0);
        }
        let (a, b) = (self.centre(i), self.centre(i + 1));
        (i, i + 1, ((at - a) / (b - a)).clamp(0.0, 1.0))
    }
}

impl Mesh {
    /// `None` if no zone has pixels that differ.
    pub fn new(f: &Frame, threads: usize) -> Option<Self> {
        let (x, y) = (Axis::new(f.width), Axis::new(f.height));
        let rows = each(threads, (0..y.n).collect(), Vec::new, |buffer: &mut Vec<f32>, j| {
            let zone = |i: usize| {
                buffer.clear();
                for row in y.edge(j)..y.edge(j + 1) {
                    buffer.extend_from_slice(&f.row(row)[x.edge(i)..x.edge(i + 1)]);
                }
                level(buffer)
            };
            (0..x.n).map(zone).collect::<Vec<_>>()
        });
        let cells: Vec<Option<(f32, f32)>> = rows.into_iter().flatten().collect();
        let good = cells.iter().map(Option::is_some).collect();
        let cells = smooth(&fill(cells, x.n)?, x.n);
        let (sky, inverse) = cells.into_iter().map(|(s, n)| (s, 1.0 / n)).unzip();
        Some(Self { x, y, sky, inverse, good })
    }

    /// Sky and one over the noise in a whole row.
    pub fn row(&self, y: usize, sky: &mut [f32], inverse: &mut [f32]) {
        let (j0, j1, t) = self.y.place(y as f32);
        for (nodes, out) in [(&self.sky, sky), (&self.inverse, inverse)] {
            let node = |i: usize| {
                let (a, b) = (nodes[j0 * self.x.n + i], nodes[j1 * self.x.n + i]);
                a + (b - a) * t
            };
            let last = self.x.n - 1;
            let first = self.x.centre(0) as usize;
            out[..=first].fill(node(0));
            for i in 0..last {
                let (a, b) = (self.x.centre(i), self.x.centre(i + 1));
                let (from, to) = (a as usize + 1, b as usize + 1);
                let (v, slope) = (node(i), (node(i + 1) - node(i)) / (b - a));
                let start = v + slope * (from as f32 - a);
                for (k, o) in out[from..to].iter_mut().enumerate() {
                    *o = start + slope * k as u16 as f32;
                }
            }
            out[self.x.centre(last) as usize + 1..].fill(node(last));
        }
    }

    /// Sky and noise at one place.
    pub fn at(&self, x: f64, y: f64) -> (f32, f32) {
        let ((i0, i1, s), (j0, j1, t)) = (self.x.place(x as f32), self.y.place(y as f32));
        let mix = |v: &[f32]| {
            let line = |j: usize| {
                let (a, b) = (v[j * self.x.n + i0], v[j * self.x.n + i1]);
                a + (b - a) * s
            };
            let (a, b) = (line(j0), line(j1));
            a + (b - a) * t
        };
        (mix(&self.sky), 1.0 / mix(&self.inverse))
    }

    /// Number of zones, and the pixels of one of them.
    pub fn zone(&self, i: usize) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (i, j) = (i % self.x.n, i / self.x.n);
        (self.x.edge(i)..self.x.edge(i + 1), self.y.edge(j)..self.y.edge(j + 1))
    }

    /// Sky and noise of the zone in the middle of the list.
    pub fn middle(&self) -> (f32, f32) {
        let middle = |v: &[f32]| {
            let mut v = v.to_vec();
            let n = v.len() / 2;
            *v.select_nth_unstable_by(n, f32::total_cmp).1
        };
        (middle(&self.sky), 1.0 / middle(&self.inverse))
    }
}

/// Sky and noise of some pixels: they are cut at 3 sigma until nothing changes, and the sky is then the mode as estimated by
/// Bertin & Arnouts (1996). `None` if most have no data or all are the same.
fn level(all: &mut Vec<f32>) -> Option<(f32, f32)> {
    let wanted = all.len() / 4;
    all.retain(|v| v.is_finite());
    if all.len() < wanted.max(4) {
        return None;
    }
    // A first guess from a few pixels says where to put the histogram.
    let step = (all.len() / 200).max(1);
    let mut few: Vec<f32> = all.iter().step_by(step).copied().collect();
    few.sort_unstable_by(f32::total_cmp);
    let part = |q: usize| few[(few.len() - 1) * q / 100];
    let (centre, mut spread) = (part(50), (part(75) - part(25)) / 1.349);
    if spread <= 0.0 {
        // More than half are equal: the usual distance to them, if there is any.
        spread = all.iter().map(|v| (v - centre).abs()).sum::<f32>() / all.len() as f32;
    }
    if !(spread > 0.0 && spread.is_finite()) {
        return None;
    }
    let (low, scale) = (centre - 6.0 * spread, BINS as f32 / (12.0 * spread));
    let mut bins = [0u32; BINS + 2];
    for v in all.iter() {
        bins[(((v - low) * scale + 1.0).max(0.0) as usize).min(BINS + 1)] += 1;
    }
    let bins = &bins[1..=BINS];
    let (mut from, mut to) = (0.0f64, BINS as f64);
    let (mut mean, mut median, mut sigma) = (0.0, 0.0, 0.0);
    for _ in 0..20 {
        let (a, b) = (from.max(0.0) as usize, (to.ceil() as usize).min(BINS));
        let (mut n, mut s, mut ss) = (0.0, 0.0, 0.0);
        for (i, c) in bins[a..b].iter().enumerate() {
            let (c, at) = (*c as f64, (a + i) as f64 + 0.5);
            n += c;
            s += c * at;
            ss += c * at * at;
        }
        if n < 4.0 {
            return None;
        }
        mean = s / n;
        sigma = (ss / n - mean * mean).max(0.0).sqrt();
        let mut left = n / 2.0;
        median = mean;
        for (i, c) in bins[a..b].iter().enumerate() {
            if *c as f64 >= left {
                median = (a + i) as f64 + left / *c as f64;
                break;
            }
            left -= *c as f64;
        }
        let next = (median - 3.0 * sigma, median + 3.0 * sigma);
        if (next.0 - from).abs() + (next.1 - to).abs() < 0.2 {
            break;
        }
        (from, to) = next;
    }
    if sigma <= 0.0 {
        return None;
    }
    let sky = if (mean - median).abs() < 0.3 * sigma { 2.5 * median - 1.5 * mean } else { median };
    // What is left of a Gaussian cut at 3 sigma is a bit narrower.
    let noise = sigma / 0.9866 / scale as f64;
    (noise > 0.0 && noise.is_finite()).then_some(((low as f64 + sky / scale as f64) as f32, noise as f32))
}

fn around(i: usize, nx: usize, n: usize) -> impl Iterator<Item = usize> {
    let (x, y, ny) = (i % nx, i / nx, n / nx);
    (y.saturating_sub(1)..(y + 2).min(ny)).flat_map(move |v| (x.saturating_sub(1)..(x + 2).min(nx)).map(move |u| v * nx + u))
}

/// Gives the zones without data the mean of their neighbours.
fn fill(mut cells: Vec<Option<(f32, f32)>>, nx: usize) -> Option<Vec<(f32, f32)>> {
    if cells.iter().all(Option::is_none) {
        return None;
    }
    while cells.iter().any(Option::is_none) {
        let mean = |i: usize| {
            let near: Vec<_> = around(i, nx, cells.len()).filter_map(|k| cells[k]).collect();
            let n = near.len() as f32;
            (n > 0.0).then(|| near.iter().fold((0.0, 0.0), |a, c| (a.0 + c.0 / n, a.1 + c.1 / n)))
        };
        cells = (0..cells.len()).map(|i| cells[i].or_else(|| mean(i))).collect();
    }
    cells.into_iter().collect()
}

/// Median of each zone and its neighbours, against bright stars that fill a zone.
fn smooth(cells: &[(f32, f32)], nx: usize) -> Vec<(f32, f32)> {
    let middle = |i: usize, of: fn(&(f32, f32)) -> f32| {
        let mut near: Vec<f32> = around(i, nx, cells.len()).map(|k| of(&cells[k])).collect();
        near.sort_unstable_by(f32::total_cmp);
        let n = near.len();
        (near[(n - 1) / 2] + near[n / 2]) / 2.0
    };
    (0..cells.len()).map(|i| (middle(i, |c| c.0), middle(i, |c| c.1))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_and_a_place_say_the_same() {
        let (width, height) = (331, 205);
        let pixels: Vec<f32> =
            (0..width * height).map(|i| ((i * 7919) % 101) as f32 / 10.0 + (i % width) as f32).collect();
        let f = Frame { width, height, pixels: &pixels, gain: None, saturation: None };
        let m = Mesh::new(&f, 2).unwrap();
        let (mut sky, mut inverse) = (vec![0.0; width], vec![0.0; width]);
        for y in [0, 31, 32, 100, 204] {
            m.row(y, &mut sky, &mut inverse);
            for x in [0, 32, 33, 34, 170, 330] {
                let (s, n) = m.at(x as f64, y as f64);
                assert!((s - sky[x]).abs() < 0.01 && (n * inverse[x] - 1.0).abs() < 1e-3, "{x},{y}: {s} {}", sky[x]);
            }
        }
    }
}
