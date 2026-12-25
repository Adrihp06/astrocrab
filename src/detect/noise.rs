//! How the noise adds up. In a resampled or stacked image each pixel is like its neighbours, and a sum of many is much noisier
//! than the pixels say. So it is measured: the same sums that the program does on sources, done all over the image.
use super::measure::dot;
use super::mesh::Mesh;
use super::{Frame, each};

/// Zones of the image where it is measured, or one of each four in a small image.
const ZONES: usize = 240;
const BOXES: [usize; 5] = [1, 2, 4, 8, 16];

/// How many times noisier than with independent pixels each sum is.
#[derive(Debug, Clone, Copy)]
pub struct Noise {
    /// Pixels weighted with a Gaussian like a star
    pub flux: f64,
    /// The same, times the distance to its centre: what moves a position
    pub shift: f64,
    /// Squares of the sides in `BOXES`
    boxes: [f64; 5],
}

impl Noise {
    /// Factor for the plain sum of `n` pixels.
    pub fn sum(&self, n: f64) -> f64 {
        let place = (n.max(1.0).log2() / 2.0).min(BOXES.len() as f64 - 1.0);
        let i = (place as usize).min(BOXES.len() - 2);
        self.boxes[i] + (self.boxes[i + 1] - self.boxes[i]) * (place - i as f64)
    }
}

/// The good zones, evenly spread and no more than `most`.
pub fn some_zones(mesh: &Mesh, most: usize) -> Vec<usize> {
    let good: Vec<usize> = (0..mesh.good.len()).filter(|i| mesh.good[*i]).collect();
    let n = good.len().min(most);
    (0..n).map(|k| good[k * good.len() / n]).collect()
}

/// One zone without its sky, in units of its noise; no data is 0. It says the columns and how many pixels had data.
pub fn flat_zone(f: &Frame, mesh: &Mesh, zone: usize, out: &mut Vec<f32>) -> (usize, usize) {
    let (xs, ys) = mesh.zone(zone);
    let (mut sky, mut inverse) = (vec![0.0; xs.len()], vec![0.0; xs.len()]);
    let mut valid = 0;
    out.clear();
    for y in ys {
        mesh.row(y, xs.clone(), &mut sky, &mut inverse);
        for ((v, s), i) in f.row(y)[xs.clone()].iter().zip(&sky).zip(&inverse) {
            let v = (v - s) * i;
            valid += v.is_finite() as usize;
            out.push(if v.is_finite() { v } else { 0.0 });
        }
    }
    (xs.len(), valid)
}

/// Measures it with a Gaussian of this width.
pub fn measure(f: &Frame, mesh: &Mesh, sigma: f64, threads: usize) -> Noise {
    let reach = (3.0 * sigma).ceil() as usize;
    let gauss: Vec<f32> =
        (0..=2 * reach).map(|i| (-0.5 * ((i as f64 - reach as f64) / sigma).powi(2)).exp() as f32).collect();
    let slope: Vec<f32> = gauss.iter().enumerate().map(|(i, g)| g * (i as f32 - reach as f32)).collect();
    let power = |k: &[f32]| k.iter().map(|v| (v * v) as f64).sum::<f64>().sqrt();
    // Closer than this, the sums say almost the same.
    let step = (1.5 * sigma).round().max(1.0) as usize;
    let found =
        each(threads, some_zones(mesh, (mesh.good.len() / 4).clamp(60, ZONES)), Vec::new, |zone: &mut Vec<f32>, i| {
            let mut out: [Vec<f32>; 7] = Default::default();
            let (w, valid) = flat_zone(f, mesh, i, zone);
            if valid * 20 < zone.len() * 19 {
                return out;
            }
            let h = zone.len() / w;
            if w > 2 * reach && h > 2 * reach {
                let n = (w - 2 * reach).div_ceil(step);
                let mut lines = [vec![], vec![]];
                for row in zone.chunks(w) {
                    for part in row.windows(2 * reach + 1).step_by(step) {
                        let (sum, moment) = dot(&gauss, part, -(reach as f32));
                        lines[0].push(sum);
                        lines[1].push(moment);
                    }
                }
                for (line, out) in lines.iter().zip(&mut out[..2]) {
                    for y in (0..h - 2 * reach).step_by(step) {
                        let start = out.len();
                        out.resize(start + n, 0.0);
                        for (k, row) in gauss.iter().zip(line[y * n..].chunks(n)) {
                            out[start..].iter_mut().zip(row).for_each(|(o, v)| *o += k * v);
                        }
                    }
                }
            }
            for (side, out) in BOXES.iter().zip(&mut out[2..]) {
                for y in (0..(h + 1).saturating_sub(*side)).step_by(*side) {
                    for x in (0..(w + 1).saturating_sub(*side)).step_by(*side) {
                        out.push((y..y + side).map(|y| zone[y * w + x..][..*side].iter().sum::<f32>()).sum());
                    }
                }
            }
            out
        });
    let spread = |which: usize, white: f64| {
        let mut all: Vec<f32> = found.iter().flat_map(|f| &f[which]).copied().collect();
        if all.len() < 200 {
            return 1.0;
        }
        // Only the lower half, and not its end: the upper one has the sources.
        let mut part = |q: f64| {
            let k = (all.len() as f64 * q) as usize;
            *all.select_nth_unstable_by(k, f32::total_cmp).1 as f64
        };
        ((part(0.5) - part(0.25)) / 0.6745 / white).max(0.2)
    };
    let (g, s) = (power(&gauss), power(&slope));
    let mut boxes = [0.0; 5];
    for (i, side) in BOXES.iter().enumerate() {
        boxes[i] = spread(i + 2, *side as f64);
    }
    // A source moves this sum both ways, but it can never be noisier than the first.
    let flux = spread(0, g * g);
    Noise { flux, shift: spread(1, g * s).min(flux), boxes }
}
