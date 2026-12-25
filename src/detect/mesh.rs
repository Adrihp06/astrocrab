//! Sky level and noise of each zone of the image, whatever the sources in it.
use super::{Frame, each};

/// Side of the zones, in pixels: wide for a star, narrow for the changes of the sky.
const SIDE: usize = 64;
const BINS: usize = 256;

/// Zones added at each side, so that the borders are not special.
const PAD: usize = 2;

/// Sky and noise in the centres of the zones. Between them, the sky follows a cubic (Catmull-Rom) and the noise a line.
pub struct Mesh {
    x: Axis,
    y: Axis,
    sky: Vec<f32>,
    /// One over the noise (1 sigma) of a pixel
    inverse: Vec<f32>,
    /// Typical sky and noise
    pub middle: (f32, f32),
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
    fn step(&self) -> f32 {
        self.size as f32 / self.n as f32
    }
    /// The last centre before a pixel, counting the added ones, and how far the pixel is towards the next one, from 0 to 1.
    fn place(&self, at: f32) -> (usize, f32) {
        let u = ((at + 0.5) / self.step() + PAD as f32 - 0.5).clamp(1.0, (self.n + PAD) as f32 - 0.001);
        (u as usize, u.fract())
    }
}

/// How much each of four points in a row counts between the second and the third.
fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [-t + 2.0 * t2 - t3, 2.0 - 5.0 * t2 + 3.0 * t3, t + 4.0 * t2 - 3.0 * t3, t3 - t2].map(|v| v / 2.0)
}

fn line(t: f32) -> [f32; 4] {
    [0.0, 1.0 - t, t, 0.0]
}

/// Adds zones around: they go on with the slope of the last two, or repeat the last one.
fn pad(v: &[f32], nx: usize, slope: bool) -> Vec<f32> {
    let one = |row: Vec<f32>| {
        let n = row.len();
        let next = |a: f32, b: f32, k: usize| if slope && n > 1 { a + (a - b) * k as f32 } else { a };
        let before = (1..=PAD).rev().map(|k| next(row[0], row[1.min(n - 1)], k));
        let after = (1..=PAD).map(|k| next(row[n - 1], row[n.saturating_sub(2)], k));
        before.chain(row.iter().copied()).chain(after).collect::<Vec<_>>()
    };
    let turn = |v: &[f32], nx: usize| -> Vec<Vec<f32>> {
        (0..nx).map(|x| v.iter().skip(x).step_by(nx).copied().collect()).collect()
    };
    let columns: Vec<f32> = turn(v, nx).into_iter().flat_map(one).collect();
    let ny = columns.len() / nx;
    turn(&columns, ny).into_iter().flat_map(one).collect()
}

impl Mesh {
    /// No mesh if no zone has pixels that differ. It also gives the value that fills whole zones, if there is one, and the part
    /// of the zones where that happens.
    pub fn new(f: &Frame, threads: usize) -> (Option<Self>, Option<(f32, f64)>) {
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
        let levels: Vec<Level> = rows.into_iter().flatten().collect();
        let flat: Vec<f32> =
            levels.iter().filter_map(|l| if let Level::Flat(v) = l { Some(*v) } else { None }).collect();
        let padding = flat.first().map(|v| (*v, flat.len() as f64 / levels.len() as f64));
        let cells = levels.iter().map(|l| if let Level::Sky(s, n) = l { Some((*s, *n)) } else { None }).collect();
        (Self::from_cells(f, (x, y), cells, threads), padding)
    }

    fn from_cells(f: &Frame, (x, y): (Axis, Axis), mut cells: Vec<Option<(f32, f32)>>, threads: usize) -> Option<Self> {
        let good = cells.iter().map(Option::is_some).collect();
        let mut smoothed = smooth(&fill(cells.clone(), x.n)?, x.n);
        // Where the sky is steep, its slope looks like noise: those zones are measured again without it.
        for _ in 0..2 {
            let steep: Vec<_> = (0..cells.len())
                .filter(|i| cells[*i].is_some())
                .filter_map(|i| slope(&smoothed, &x, &y, i).map(|s| (i, s)))
                .collect();
            if steep.is_empty() {
                break;
            }
            let again = each(threads, steep, Vec::new, |buffer: &mut Vec<f32>, (k, (sx, sy))| {
                let (i, j) = (k % x.n, k / x.n);
                buffer.clear();
                for row in y.edge(j)..y.edge(j + 1) {
                    let line = &f.row(row)[x.edge(i)..x.edge(i + 1)];
                    let from = |axis: &Axis, i: usize, at: usize| at as f32 + 0.5 - (i as f32 + 0.5) * axis.step();
                    let first = from(&y, j, row) * sy + from(&x, i, x.edge(i)) * sx;
                    buffer.extend(line.iter().enumerate().map(|(n, v)| v - first - sx * n as f32));
                }
                (k, level(buffer))
            });
            for (k, l) in again {
                if let Level::Sky(s, n) = l {
                    cells[k] = Some((s, n));
                }
            }
            smoothed = smooth(&fill(cells.clone(), x.n)?, x.n);
        }
        let (sky, noise): (Vec<f32>, Vec<f32>) = smoothed.into_iter().unzip();
        let middle = |mut v: Vec<f32>| {
            let n = v.len() / 2;
            *v.select_nth_unstable_by(n, f32::total_cmp).1
        };
        let typical = (middle(sky.clone()), middle(noise.clone()));
        let inverse: Vec<f32> = noise.iter().map(|n| 1.0 / n).collect();
        let (sky, inverse) = (pad(&centred(&sky, x.n), x.n, true), pad(&inverse, x.n, false));
        Some(Self { x, y, sky, inverse, middle: typical, good })
    }

    /// The four nodes above and below, already mixed for a row.
    fn nodes<'a>(&self, v: &'a [f32], j: usize, w: [f32; 4]) -> impl Fn(usize) -> f32 + 'a {
        let nx = self.x.n + 2 * PAD;
        move |i| (0..4).map(|k| w[k] * v[(j + k - 1) * nx + i]).sum()
    }

    /// Sky and one over the noise in some columns of a row.
    pub fn row(&self, y: usize, xs: std::ops::Range<usize>, sky: &mut [f32], inverse: &mut [f32]) {
        let (j, t) = self.y.place(y as f32);
        let (sky_at, inverse_at) = (self.nodes(&self.sky, j, cubic(t)), self.nodes(&self.inverse, j, line(t)));
        let step = self.x.step();
        let mut from = xs.start;
        while from < xs.end {
            let (i, t) = self.x.place(from as f32);
            // Up to the next centre.
            let to = (from + (((1.0 - t) * step).ceil() as usize).max(1)).min(xs.end);
            let part = from - xs.start..to - xs.start;
            let (a, b, c, d) = (sky_at(i - 1), sky_at(i), sky_at(i + 1), sky_at(i + 2));
            let (k1, k2, k3) = ((c - a) / 2.0, a - 2.5 * b + 2.0 * c - 0.5 * d, 1.5 * (b - c) + (d - a) / 2.0);
            let (n, m) = (inverse_at(i), inverse_at(i + 1) - inverse_at(i));
            let cells = sky[part.clone()].iter_mut().zip(&mut inverse[part]).enumerate();
            for (k, (s, v)) in cells {
                let t = t + k as u16 as f32 / step;
                *s = b + t * (k1 + t * (k2 + t * k3));
                *v = n + m * t;
            }
            from = to;
        }
    }

    /// Sky and noise at one place.
    pub fn at(&self, x: f64, y: f64) -> (f32, f32) {
        let ((i, s), (j, t)) = (self.x.place(x as f32), self.y.place(y as f32));
        let (sky, inverse) = (self.nodes(&self.sky, j, cubic(t)), self.nodes(&self.inverse, j, line(t)));
        let mix = |w: [f32; 4], v: &dyn Fn(usize) -> f32| (0..4).map(|k| w[k] * v(i + k - 1)).sum::<f32>();
        (mix(cubic(s), &sky), 1.0 / mix(line(s), &inverse))
    }

    /// Number of zones, and the pixels of one of them.
    pub fn zone(&self, i: usize) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (i, j) = (i % self.x.n, i / self.x.n);
        (self.x.edge(i)..self.x.edge(i + 1), self.y.edge(j)..self.y.edge(j + 1))
    }
}

/// How much the sky changes per pixel in a zone, by its neighbours, if that is enough to be taken for noise.
fn slope(cells: &[(f32, f32)], x: &Axis, y: &Axis, k: usize) -> Option<(f32, f32)> {
    let (i, j) = (k % x.n, k / x.n);
    let along = |axis: &Axis, at: usize, place: &dyn Fn(usize) -> usize| {
        let (a, b) = (at.saturating_sub(1), (at + 1).min(axis.n - 1));
        if a == b { 0.0 } else { (cells[place(b)].0 - cells[place(a)].0) / ((b - a) as f32 * axis.step()) }
    };
    let (sx, sy) = (along(x, i, &|i| j * x.n + i), along(y, j, &|j| j * x.n + i));
    // The spread of an even slope is its height over the root of 12.
    (sx.hypot(sy) * SIDE as f32 / 3.46 > 0.25 * cells[k].1).then_some((sx, sy))
}

enum Level {
    Sky(f32, f32),
    /// All the pixels with data are equal
    Flat(f32),
    /// Too few have data
    Nothing,
}

/// Sky and noise of some pixels: they are cut at 3 sigma until nothing changes, and the sky is then the mode as estimated by
/// Bertin & Arnouts (1996).
fn level(all: &mut Vec<f32>) -> Level {
    let wanted = all.len() / 4;
    all.retain(|v| v.is_finite());
    if all.len() < wanted.max(4) {
        return Level::Nothing;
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
    if spread == 0.0 && all.len() >= 256 && all.iter().all(|v| *v == centre) {
        return Level::Flat(centre);
    }
    if !(spread > 0.0 && spread.is_finite()) {
        return Level::Nothing;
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
            return Level::Nothing;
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
        return Level::Nothing;
    }
    let sky = if (mean - median).abs() < 0.3 * sigma { 2.5 * median - 1.5 * mean } else { median };
    // What is left of a Gaussian cut at 3 sigma is a bit narrower.
    let noise = sigma / 0.9866 / scale as f64;
    if !(noise > 0.0 && noise.is_finite()) {
        return Level::Nothing;
    }
    Level::Sky((low as f64 + sky / scale as f64) as f32, noise as f32)
}

fn around(i: usize, nx: usize, n: usize) -> impl Iterator<Item = usize> {
    let (x, y, ny) = (i % nx, i / nx, n / nx);
    (y.saturating_sub(1)..(y + 2).min(ny))
        .flat_map(move |v| (x.saturating_sub(1)..(x + 2).min(nx)).map(move |u| v * nx + u))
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

/// Each zone against the median of its neighbours: a bright star can fill a zone. The noise is always that median. The sky is
/// too, unless it is clearly another one and the noise of the zone is normal: then it is a hill, not a star.
/// At the borders, only the neighbours that have another one opposite count: otherwise a slope would move the median.
fn smooth(cells: &[(f32, f32)], nx: usize) -> Vec<(f32, f32)> {
    let ny = cells.len() / nx;
    let one = |i: usize| {
        let (x, y) = (i % nx, i / nx);
        let (free_x, free_y) = (x > 0 && x + 1 < nx, y > 0 && y + 1 < ny);
        let middle = |of: fn(&(f32, f32)) -> f32, pairs: bool| {
            let pair = |k: &usize| !pairs || ((free_x || k % nx == x) && (free_y || k / nx == y));
            let mut near: Vec<f32> = around(i, nx, cells.len()).filter(pair).map(|k| of(&cells[k])).collect();
            near.sort_unstable_by(f32::total_cmp);
            let n = near.len();
            (near[(n - 1) / 2] + near[n / 2]) / 2.0
        };
        let (sky, noise) = (middle(|c| c.0, true), middle(|c| c.1, false));
        let hill = (cells[i].0 - sky).abs() > 0.35 * noise && cells[i].1 < 1.15 * noise;
        (if hill { cells[i].0 } else { sky }, noise)
    };
    (0..cells.len()).map(one).collect()
}

/// The mean of a zone is not its centre if the sky is curved: 1/24 of the second difference is taken off.
fn centred(sky: &[f32], nx: usize) -> Vec<f32> {
    let ny = sky.len() / nx;
    let bend = |i: usize| {
        let (x, y) = (i % nx, i / nx);
        let along = |inside: bool, step: usize| if inside { sky[i - step] + sky[i + step] - 2.0 * sky[i] } else { 0.0 };
        along(x > 0 && x + 1 < nx, 1) + along(y > 0 && y + 1 < ny, nx)
    };
    (0..sky.len()).map(|i| sky[i] - bend(i) / 24.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_and_a_place_say_the_same() {
        let (width, height) = (331, 205);
        let mut pixels: Vec<f32> =
            (0..width * height).map(|i| ((i * 7919) % 101) as f32 / 10.0 + (i % width) as f32).collect();
        let f = Frame { width, height, pixels: &mut pixels, gain: None, saturation: None };
        let m = Mesh::new(&f, 2).0.unwrap();
        let (mut sky, mut inverse) = (vec![0.0; width], vec![0.0; width]);
        for y in [0, 31, 32, 100, 204] {
            m.row(y, 0..width, &mut sky, &mut inverse);
            for x in [0, 32, 33, 34, 170, 330] {
                let (s, n) = m.at(x as f64, y as f64);
                assert!((s - sky[x]).abs() < 0.01 && (n * inverse[x] - 1.0).abs() < 1e-3, "{x},{y}: {s} {}", sky[x]);
            }
        }
    }
}
