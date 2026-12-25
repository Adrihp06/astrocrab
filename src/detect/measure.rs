//! Position, flux, size and shape of each source, with a Gaussian that adapts to it.
use super::Frame;
use super::mesh::Mesh;
use super::segment::{Blob, Peak};
use std::f64::consts::PI;

/// Second moments along x, both and y, in square pixels.
pub type Moments = [f64; 3];

const LARGEST: f64 = 40.0;

fn determinant(m: &Moments) -> f64 {
    m[0] * m[2] - m[1] * m[1]
}

fn invert(m: &Moments) -> Moments {
    let d = determinant(m);
    [m[2] / d, -m[1] / d, m[0] / d]
}

/// Variances along the long and the short axis, and the angle of the long one from x to y, in radians.
pub fn axes(m: &Moments) -> (f64, f64, f64) {
    let (half, diff) = ((m[0] + m[2]) / 2.0, (m[0] - m[2]) / 2.0);
    let r = diff.hypot(m[1]);
    (half + r, half - r, 0.5 * m[1].atan2(diff))
}

/// A small square of the image without its sky, NaN where there is no data.
#[derive(Default)]
pub struct Stamp {
    /// Pixel of the image in the corner
    x: i64,
    y: i64,
    side: usize,
    v: Vec<f32>,
    /// Whether some pixel has no data
    holes: bool,
}

const TEETH: usize = 64;

/// A Gaussian along one axis: first pixel and values.
struct Comb {
    from: usize,
    len: usize,
    w: [f32; TEETH],
}

impl Comb {
    /// `None` if it does not fit here.
    fn new(centre: f64, sigma: f64, side: usize) -> Option<Self> {
        let from = (centre - 4.0 * sigma).ceil().max(0.0);
        let to = (centre + 4.0 * sigma).floor().min(side as f64 - 1.0);
        let len = if to >= from { (to - from) as usize + 1 } else { 0 };
        if len == 0 || len > TEETH {
            return None;
        }
        let mut w = [0.0; TEETH];
        let (a, d) = (1.0 / (sigma * sigma), from - centre);
        let (mut v, mut k, step) = ((-0.5 * a * d * d).exp(), (-a * (d + 0.5)).exp(), (-a).exp());
        for o in &mut w[..len] {
            *o = v as f32;
            v *= k;
            k *= step;
        }
        Some(Self { from: from as usize, len, w })
    }
    fn weights(&self) -> &[f32] {
        &self.w[..self.len]
    }
}

/// The two of a round Gaussian.
fn combs(s: &Stamp, o: &Shape) -> Option<(Comb, Comb)> {
    if o.m[1] != 0.0 || o.m[0] != o.m[2] {
        return None;
    }
    let sigma = o.m[0].sqrt();
    Some((Comb::new(o.x - s.x as f64, sigma, s.side)?, Comb::new(o.y - s.y as f64, sigma, s.side)?))
}

/// The sum of the products, and the same times the place, four at a time.
pub fn dot(w: &[f32], v: &[f32], start: f32) -> (f32, f32) {
    let (mut a, mut b) = ([0.0f32; 4], [0.0f32; 4]);
    let mut at = [start, start + 1.0, start + 2.0, start + 3.0];
    let ((w4, wr), (v4, vr)) = (w.as_chunks::<4>(), v.as_chunks::<4>());
    for (w, v) in w4.iter().zip(v4) {
        for i in 0..4 {
            let p = w[i] * v[i];
            a[i] += p;
            b[i] += p * at[i];
            at[i] += 4.0;
        }
    }
    for (i, (w, v)) in wr.iter().zip(vr).enumerate() {
        a[i] += w * v;
        b[i] += w * v * at[i];
    }
    (a[0] + a[1] + a[2] + a[3], b[0] + b[1] + b[2] + b[3])
}

/// Sums of the pixels times a Gaussian and powers of the distance to its centre.
#[derive(Default, Clone, Copy)]
struct Sums {
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
    yy: f64,
    /// Weight of the pixels without data, from 0 to 1
    missing: f64,
}

/// Calls `f` for each pixel of a stamp where the Gaussian counts: index, distances and weight.
#[inline(always)]
fn gaussian(s: &Stamp, x: f64, y: f64, inverse: &Moments, mut f: impl FnMut(usize, f64, f64, f64)) {
    let [a, b, c] = *inverse;
    let (cx, cy) = (x - s.x as f64, y - s.y as f64);
    // Where it falls to 1/3000.
    const EDGE: f64 = 8.0;
    let tall = (2.0 * EDGE * a / (a * c - b * b)).sqrt();
    let last = s.side as f64 - 1.0;
    let (from, to) = ((cy - tall).ceil().max(0.0), (cy + tall).floor().min(last));
    if from.is_nan() || from > to {
        return;
    }
    let step = (-a).exp();
    for row in from as usize..=to as usize {
        let dy = row as f64 - cy;
        let start = (cx - b * dy / a).round().clamp(0.0, last);
        let weight = |dx: f64| (-0.5 * (a * dx * dx + 2.0 * b * dx * dy + c * dy * dy)).exp();
        let dx = start - cx;
        let w0 = weight(dx);
        // From one pixel to the next the weight changes by a factor, and that factor by another that is constant.
        let (mut w, mut k) = (w0, (-a * dx - a / 2.0 - b * dy).exp());
        for i in start as usize..s.side {
            if w < 3.35e-4 && i > start as usize {
                break;
            }
            f(row * s.side + i, i as f64 - cx, dy, w);
            w *= k;
            k *= step;
        }
        let (mut w, mut k) = (w0, (a * dx - a / 2.0 + b * dy).exp());
        for i in (0..start as usize).rev() {
            w *= k;
            k *= step;
            if w < 3.35e-4 {
                break;
            }
            f(row * s.side + i, i as f64 - cx, dy, w);
        }
    }
}

impl Stamp {
    /// Cuts the image around a pixel. Out of it there is no data.
    pub fn cut(&mut self, f: &Frame, mesh: &Mesh, x: f64, y: f64, half: usize) {
        self.side = 2 * half + 1;
        (self.x, self.y) = (x.round() as i64 - half as i64, y.round() as i64 - half as i64);
        self.v.clear();
        self.v.resize(self.side * self.side, f32::NAN);
        let (a, b) = (self.x.max(0), (self.x + self.side as i64).min(f.width as i64));
        self.holes = a > self.x || b < self.x + self.side as i64;
        // In a small stamp the sky is a plane.
        let end = self.side as f64 - 1.0;
        let corner = |y: f64| (mesh.at(a as f64, y).0, mesh.at(b as f64, y).0);
        let (first, last) = (corner(self.y as f64), corner(self.y as f64 + end));
        for (j, out) in self.v.chunks_mut(self.side).enumerate() {
            let y = self.y + j as i64;
            if y < 0 || y >= f.height as i64 || a >= b {
                self.holes = true;
                continue;
            }
            let t = (j as f64 / end) as f32;
            let (s0, s1) = if self.side < 40 {
                (first.0 + (last.0 - first.0) * t, first.1 + (last.1 - first.1) * t)
            } else {
                corner(y as f64)
            };
            let slope = (s1 - s0) / (b - a) as f32;
            let row = &f.row(y as usize)[a as usize..b as usize];
            for (i, (o, p)) in out[(a - self.x) as usize..].iter_mut().zip(row).enumerate() {
                let v = p - (s0 + slope * i as f32);
                *o = if v.is_finite() { v } else { f32::NAN };
                self.holes |= !v.is_finite();
            }
        }
    }

    /// Takes a Gaussian source out.
    pub fn remove(&mut self, o: &Shape) {
        let top = (o.flux / (2.0 * PI * determinant(&o.m).sqrt())) as f32;
        if let Some((across, down)) = combs(self, o) {
            for (j, k) in down.weights().iter().enumerate() {
                let row = &mut self.v[(down.from + j) * self.side + across.from..][..across.len];
                row.iter_mut().zip(across.weights()).for_each(|(v, w)| *v -= top * k * w);
            }
            return;
        }
        let mut v = std::mem::take(&mut self.v);
        gaussian(self, o.x, o.y, &invert(&o.m), |i, _, _, w| v[i] -= top * w as f32);
        self.v = v;
    }

    fn sums(&self, o: &Shape) -> Sums {
        let mut s = Sums::default();
        // Where there is no data, what the source would have there.
        let area = PI * determinant(&o.m).sqrt();
        let top = o.flux / (2.0 * area);
        gaussian(self, o.x, o.y, &invert(&o.m), |i, dx, dy, w| {
            let mut v = self.v[i] as f64;
            if v.is_nan() {
                v = top * w;
                s.missing += w * w / area;
            }
            let v = v * w;
            s.n += v;
            s.x += v * dx;
            s.y += v * dy;
            s.xx += v * dx * dx;
            s.xy += v * dx * dy;
            s.yy += v * dy * dy;
        });
        s
    }

    /// Light through a round window, and its centre from that of the window.
    fn look(&self, o: &Shape) -> Sums {
        let Some((across, down)) = combs(self, o).filter(|_| !self.holes) else { return self.sums(o) };
        let mut s = Sums::default();
        let (dx, dy) = (across.from as f64 + self.x as f64 - o.x, down.from as f64 + self.y as f64 - o.y);
        for (j, k) in down.weights().iter().enumerate() {
            let row = &self.v[(down.from + j) * self.side + across.from..][..across.len];
            let (n, x) = dot(across.weights(), row, dx as f32);
            s.n += (k * n) as f64;
            s.x += (k * x) as f64;
            s.y += (k * n) as f64 * (dy + j as f64);
        }
        s
    }

    /// The largest pixel next to a place.
    fn peak(&self, x: f64, y: f64) -> f32 {
        let (cx, cy) = (x.round() as i64 - self.x, y.round() as i64 - self.y);
        let inside = |v: i64| (0..self.side as i64).contains(&v);
        let near = (cy - 1..=cy + 1).flat_map(|j| (cx - 1..=cx + 1).map(move |i| (i, j)));
        near.filter(|(i, j)| inside(*i) && inside(*j))
            .map(|(i, j)| self.v[j as usize * self.side + i as usize])
            .fold(f32::MIN, f32::max)
    }

    /// Sum in a circle, if all of it has data.
    fn circle(&self, x: f64, y: f64, radius: f64) -> Option<f64> {
        let m = [radius * radius, 0.0, radius * radius];
        let (sum, _) = self.ellipse(x, y, &m, 1.0, |v| v)?;
        Some(sum)
    }

    /// Sum in the ellipse of radius `k` times the shape, and its pixels. Pixels cut by the border count in part.
    fn ellipse(&self, x: f64, y: f64, m: &Moments, k: f64, none: impl Fn(f64) -> f64) -> Option<(f64, f64)> {
        let [a, b, c] = invert(m);
        let (cx, cy) = (x - self.x as f64, y - self.y as f64);
        let (wide, tall) = (k * m[0].sqrt() + 1.0, k * m[2].sqrt() + 1.0);
        let last = self.side as f64 - 1.0;
        if cx - wide < 0.0 || cy - tall < 0.0 || cx + wide > last || cy + tall > last {
            return None;
        }
        let (mut sum, mut n) = (0.0, 0.0);
        for j in (cy - tall).ceil() as usize..=(cy + tall) as usize {
            for i in (cx - wide).ceil() as usize..=(cx + wide) as usize {
                let (dx, dy) = (i as f64 - cx, j as f64 - cy);
                let r = (a * dx * dx + 2.0 * b * dx * dy + c * dy * dy).sqrt();
                // Pixels to the border, along the line to the centre.
                let far = dx.hypot(dy);
                let left = if r > 0.0 { far * (k / r - 1.0) } else { 1.0 };
                let part = (left + 0.5).clamp(0.0, 1.0);
                if part > 0.0 {
                    let v = none(self.v[j * self.side + i] as f64);
                    if v.is_nan() {
                        return None;
                    }
                    sum += part * v;
                    n += part;
                }
            }
        }
        Some((sum, n))
    }
}

/// A source as a Gaussian.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub x: f64,
    pub y: f64,
    pub flux: f64,
    pub m: Moments,
}

impl Shape {
    pub fn round(x: f64, y: f64, sigma: f64) -> Self {
        Self { x, y, flux: 0.0, m: [sigma * sigma, 0.0, sigma * sigma] }
    }

    /// Moves it to the centre of a light of width `stars`, without changing its shape. It gives the weight without data.
    pub fn settle(&mut self, s: &Stamp, stars: f64) -> Option<f64> {
        let start = (self.x, self.y);
        let reach = 1.0 + 2.0 * (self.m[0] + self.m[2]).sqrt();
        let step = 1.0 + stars * stars / self.m[0];
        for _ in 0..25 {
            let sums = s.look(self);
            if sums.n.is_nan() || sums.n <= 0.0 || sums.missing > 0.8 {
                return None;
            }
            // The window hides part of the movement: half, if it is as wide as the light.
            let (dx, dy) = (step * sums.x / sums.n, step * sums.y / sums.n);
            self.flux = 2.0 * sums.n;
            let limit = self.m[0].max(self.m[2]).sqrt();
            let k = (limit / dx.hypot(dy).max(1e-9)).min(1.0);
            (self.x, self.y) = (self.x + dx * k, self.y + dy * k);
            if (self.x - start.0).hypot(self.y - start.1) > reach {
                return None;
            }
            if dx.hypot(dy) < 1e-3 {
                return Some(sums.missing);
            }
        }
        None
    }

    /// Finds its place, size and shape: the Gaussian that, as a weight, sees half of itself (Bernstein & Jarvis 2002).
    pub fn adapt(&mut self, s: &Stamp, smallest: f64) -> bool {
        let start = (self.x, self.y);
        for _ in 0..40 {
            let q = s.sums(self);
            if q.n.is_nan() || q.n <= 0.0 {
                return false;
            }
            let (dx, dy) = (q.x / q.n, q.y / q.n);
            let seen = [q.xx / q.n - dx * dx, q.xy / q.n - dx * dy, q.yy / q.n - dy * dy];
            self.flux = 2.0 * q.n;
            // The light is a Gaussian of 1 / (1 / seen - 1 / weight). That is a long step, taken only when it is a safe one.
            let twice = [2.0 * seen[0], 2.0 * seen[1], 2.0 * seen[2]];
            let mut next = twice;
            if determinant(&seen) > 0.0 && seen[0] > 0.0 {
                let (a, b) = (invert(&seen), invert(&self.m));
                let light = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                if light[0] > 0.0 && determinant(&light) > 0.0 {
                    let long = invert(&light);
                    let (now, then) = (axes(&self.m), axes(&long));
                    if then.0 < 2.0 * now.0 && then.1 > 0.5 * now.1 {
                        next = long;
                    }
                }
            }
            let (large, small, _) = axes(&next);
            if !(small > smallest * smallest && large < LARGEST * LARGEST) {
                return false;
            }
            let change = (0..3).map(|i| (next[i] - self.m[i]).abs()).sum::<f64>() / (self.m[0] + self.m[2]);
            self.m = next;
            (self.x, self.y) = (self.x + 2.0 * dx, self.y + 2.0 * dy);
            if (self.x - start.0).hypot(self.y - start.1) > 2.0 * large.sqrt() + 1.0 {
                return false;
            }
            // The stamp has to hold it.
            if 3.0 * large.sqrt() > s.side as f64 / 2.0 {
                return false;
            }
            if change < 2e-3 && dx.hypot(dy) < 1e-3 {
                return true;
            }
        }
        false
    }
}

/// What is measured in a source before knowing how the stars of the image are.
#[derive(Debug, Clone, Copy)]
pub struct Raw {
    pub peak: Peak,
    /// Seen through a window like a star
    pub star: Shape,
    /// With its own shape, if it has a clear one
    pub own: Option<Shape>,
    /// Sum in an ellipse of 2.5 Kron radii, and its pixels
    pub kron: Option<(f64, f64)>,
    /// Sum in a wide circle, only for good stars
    pub total: Option<f64>,
    /// Largest pixel, and how many are almost like it
    pub top: f32,
    pub flat: u32,
    pub noise: f32,
    pub flags: super::Flags,
}

/// Radius, in widths of a star, of the circle that is taken as all its light.
pub const WHOLE: f64 = 7.5;

pub struct Bench<'a> {
    pub frame: &'a Frame<'a>,
    pub mesh: &'a Mesh,
    /// Width of the window for stars, as the sigma of a Gaussian
    pub sigma: f64,
    /// Width of the stars
    pub stars: f64,
}

#[derive(Default)]
pub struct Tools {
    stamp: Stamp,
    models: Vec<Shape>,
    /// The sources close to each one, one list after another, and where each list starts
    near: Vec<u32>,
    starts: Vec<u32>,
    moved: Vec<bool>,
}

impl Tools {
    fn near(&self, i: usize) -> &[u32] {
        &self.near[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    fn neighbours(&mut self, reach: f64) {
        self.near.clear();
        self.starts.clear();
        self.starts.push(0);
        // They come more or less in order of y.
        let slack = 4.0 * reach;
        for (i, me) in self.models.iter().enumerate() {
            let far = |o: &Shape| (o.y - me.y).abs() > reach + slack;
            let near = |o: &Shape| (o.y - me.y).abs() < reach && (o.x - me.x).abs() < reach;
            let before = (0..i).rev().take_while(|k| !far(&self.models[*k]));
            let after = (i + 1..self.models.len()).take_while(|k| !far(&self.models[*k]));
            self.near.extend(before.chain(after).filter(|k| near(&self.models[*k])).map(|k| k as u32));
            self.starts.push(self.near.len() as u32);
        }
    }
}

impl Bench<'_> {
    /// Measures the sources of a blob.
    pub fn measure(&self, blob: &Blob, peaks: &[Peak], t: &mut Tools, out: &mut Vec<Raw>) {
        let first = out.len();
        let flags = self.blob_flags(blob, peaks.len());
        let near = (4.0 * self.sigma).ceil() as usize + 1;
        for p in peaks {
            let (x, y) = (p.x as f64, p.y as f64);
            let noise = self.mesh.at(x, y).1;
            let star = Shape::round(x, y, self.sigma);
            out.push(Raw { peak: *p, star, own: None, kron: None, total: None, top: 0.0, flat: 0, noise, flags });
        }
        // Each source is measured without the others: first as they come, and then better and better. Only those near one that
        // changed are measured again.
        let rounds = if peaks.len() > 1 { 6 } else { 1 };
        t.models.clear();
        t.models.extend(out[first..].iter().map(|r| r.star));
        t.neighbours(near as f64 + 4.0 * self.sigma + 1.0);
        t.moved.clear();
        t.moved.resize(peaks.len(), true);
        for round in 0..rounds {
            for (i, r) in out[first..].iter_mut().enumerate() {
                if round > 0 && !t.near(i).iter().any(|o| t.moved[*o as usize]) {
                    t.moved[i] = false;
                    continue;
                }
                self.cut(t, i, near);
                let mut s = Shape::round(r.peak.x as f64, r.peak.y as f64, self.sigma);
                if round > 0 {
                    // It starts where it was, close to the end.
                    (s.x, s.y) = (r.star.x, r.star.y);
                }
                if s.settle(&t.stamp, self.stars).is_none() {
                    s = Shape::round(r.peak.x as f64, r.peak.y as f64, self.sigma);
                    s.flux = 2.0 * t.stamp.look(&s).n;
                }
                let change = (s.flux - r.star.flux).abs();
                t.moved[i] =
                    change > 0.2 * r.noise as f64 * self.sigma || (s.x - r.star.x).hypot(s.y - r.star.y) > 0.003;
                r.star = s;
                r.top = t.stamp.peak(s.x, s.y);
                r.flat = t.stamp.v.iter().filter(|v| **v > 0.9 * r.top).count() as u32;
                self.mark(r, &s, peaks.len() == 1, &t.stamp);
                // Stars next to others are taken as stars: a shape of their own would eat the neighbour.
                let light = s.flux.max(0.0) * (0.5 + 0.5 * (self.stars / self.sigma).powi(2));
                t.models[i] = Shape { flux: light, ..Shape::round(s.x, s.y, self.stars) };
            }
        }
        // Two that end in the same place are one.
        for i in (first..out.len()).rev() {
            let twin = |o: &Raw| (o.star.x - out[i].star.x).hypot(o.star.y - out[i].star.y) < 0.5 * self.sigma;
            let near = out[first..i].iter().rev().take_while(|o| out[i].peak.y - o.peak.y < 9 + 4 * self.sigma as u32);
            if let Some(k) = near.enumerate().find(|(_, o)| twin(o)).map(|(k, _)| i - 1 - k) {
                let weak = if out[k].peak.value >= out[i].peak.value { i } else { k };
                out.remove(weak);
                t.models.remove(weak - first);
            }
        }
        if t.models.len() < peaks.len() {
            t.neighbours(near as f64 + 4.0 * self.sigma + 1.0);
        }
        for i in 0..out.len() - first {
            self.shape(&mut out[first + i], i, peaks.len() > 1, t);
        }
    }

    /// Leaves in the stamp the source `i` without its neighbours.
    fn cut(&self, t: &mut Tools, i: usize, half: usize) {
        let me = t.models[i];
        t.stamp.cut(self.frame, self.mesh, me.x, me.y, half);
        if half <= (4.0 * self.sigma).ceil() as usize + 1 {
            for o in &t.near[t.starts[i] as usize..t.starts[i + 1] as usize] {
                t.stamp.remove(&t.models[*o as usize]);
            }
            return;
        }
        let reach = half as f64 + 4.0 * self.sigma;
        let near = |o: &Shape| (o.y - me.y).abs() < reach && (o.x - me.x).abs() < reach;
        for (k, o) in t.models.iter().enumerate() {
            if k != i && near(o) {
                t.stamp.remove(o);
            }
        }
    }

    fn shape(&self, r: &mut Raw, i: usize, blended: bool, t: &mut Tools) {
        let mut half = (4.0 * self.sigma).ceil() as usize + 1;
        // Wider and wider, until the source fits.
        let widest = (4.0 * LARGEST) as usize;
        let footprint = (r.peak.pixels as f64 / PI).sqrt();
        loop {
            self.cut(t, i, half);
            let mut s = r.star;
            if s.adapt(&t.stamp, 0.3) {
                r.own = Some(s);
                break;
            }
            if half as f64 > 2.0 * footprint || half * 2 > widest {
                break;
            }
            half *= 2;
        }
        let Some(own) = r.own else { return };
        let (large, small, _) = axes(&own.m);
        let snr = r.star.flux / (r.noise as f64 * self.sigma * 3.5);
        let whole = WHOLE * self.sigma;
        if !blended && r.flags == super::Flags::default() && snr > 40.0 && small.sqrt() > 0.7 * self.stars {
            self.cut(t, i, whole as usize + 3);
            r.total = t.stamp.circle(r.star.x, r.star.y, whole);
        }
        if (large * small).powf(0.25) > 1.05 * self.stars {
            r.kron = self.kron(&own, i, t);
        }
    }

    /// Kron's photometry (1980): most of the light of a galaxy is within 2.5 times its mean radius.
    fn kron(&self, own: &Shape, i: usize, t: &mut Tools) -> Option<(f64, f64)> {
        let large = axes(&own.m).0.sqrt();
        self.cut(t, i, (6.0 * large).ceil() as usize + 3);
        let s = &t.stamp;
        let [a, b, c] = invert(&own.m);
        let (mut top, mut below) = (0.0, 0.0);
        for (k, v) in s.v.iter().enumerate() {
            let (dx, dy) = ((k % s.side) as f64 + s.x as f64 - own.x, (k / s.side) as f64 + s.y as f64 - own.y);
            let r = (a * dx * dx + 2.0 * b * dx * dy + c * dy * dy).sqrt();
            if r < 6.0 && !v.is_nan() {
                top += r * *v as f64;
                below += *v as f64;
            }
        }
        let radius = if below > 0.0 { (2.5 * top / below).clamp(3.0, 6.0) } else { 3.0 };
        // Without data, nothing is added: the flag says it.
        s.ellipse(own.x, own.y, &own.m, radius, |v| if v.is_nan() { 0.0 } else { v })
    }

    /// What is wrong with the pixels of a source.
    fn mark(&self, r: &mut Raw, s: &Shape, alone: bool, stamp: &Stamp) {
        let (w, h) = (self.frame.width as f64 - 1.0, self.frame.height as f64 - 1.0);
        let border = s.x.min(s.y).min(w - s.x).min(h - s.y);
        // As far as its light goes: the size of its blob, if it has one of its own.
        let own = if alone { (r.peak.pixels as f64 / PI).sqrt() } else { 0.0 };
        r.flags.edge = border < own.max(2.0 * self.stars);
        r.flags.bad = stamp.holes && stamp.missing_near(s, self.frame);
        let limit = self.frame.saturation.map_or(f32::INFINITY, |m| m - self.mesh.at(s.x, s.y).0);
        r.flags.saturated = r.top >= limit;
    }

    /// What can be said of a whole blob.
    fn blob_flags(&self, blob: &Blob, sources: usize) -> super::Flags {
        let mut flags = super::Flags { blended: sources > 1, ..Default::default() };
        let (mut n, mut s) = (0.0, [0.0; 5]);
        for (x, y) in blob.pixels() {
            let (x, y) = (x as f64 - blob.runs[0].from as f64, (y - blob.runs[0].y) as f64);
            n += 1.0;
            for (s, v) in s.iter_mut().zip([x, y, x * x, x * y, y * y]) {
                *s += v;
            }
        }
        let (x, y) = (s[0] / n, s[1] / n);
        let (large, small, _) = axes(&[s[2] / n - x * x, s[3] / n - x * y, s[4] / n - y * y]);
        // An even bar of length L has a variance of L² / 12.
        let (long, thin) = ((12.0 * large).sqrt(), (12.0 * small.max(0.0) + 1.0).sqrt());
        flags.trail = long > 12.0 * self.sigma && long > 4.0 * thin && thin < 8.0 * self.sigma + 2.0;
        flags
    }
}

impl Stamp {
    /// Whether some pixel close to the centre has no data, being inside the image.
    fn missing_near(&self, o: &Shape, f: &Frame) -> bool {
        let mut any = false;
        let m = [o.m[0] / 1.8, o.m[1] / 1.8, o.m[2] / 1.8];
        gaussian(self, o.x, o.y, &invert(&m), |i, _, _, _| {
            let (x, y) = (self.x + (i % self.side) as i64, self.y + (i / self.side) as i64);
            let inside = (0..f.width as i64).contains(&x) && (0..f.height as i64).contains(&y);
            any |= inside && self.v[i].is_nan();
        });
        any
    }
}
