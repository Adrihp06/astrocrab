//! The check animation: every exposure put on the same patch of sky, north up and east left, with the tracks marked. The
//! pixels come only from the FITS files; nothing is asked of any network, and nothing but the animation is written.
use super::frames::Exposure;
use super::geometry::Plane;
use crate::cutout::picture::{glyph, tone};

pub struct Marker {
    pub label: String,
    /// 241 to 246
    pub colour: u8,
    /// Position of the object in each exposure of the animation (east and north, arcseconds), if it has one
    pub at: Vec<Option<(f64, f64)>>,
    /// Whether a source was measured there, or only predicted
    pub measured: Vec<bool>,
}

pub const NO_DATA: u8 = 240;
pub const RED: u8 = 241;
pub const YELLOW: u8 = 242;
pub const CYAN: u8 = 243;
pub const WHITE: u8 = 244;
pub const GREEN: u8 = 245;
pub const MAGENTA: u8 = 246;
const BACK: u8 = 247;

pub fn palette() -> [[u8; 3]; 256] {
    let mut p = [[0u8; 3]; 256];
    for (i, c) in p.iter_mut().enumerate().take(240) {
        let g = (i as f32 * 255.0 / 239.0).round() as u8;
        *c = [g, g, g];
    }
    p[NO_DATA as usize] = [34, 22, 52];
    p[RED as usize] = [255, 60, 60];
    p[YELLOW as usize] = [255, 214, 10];
    p[CYAN as usize] = [40, 220, 255];
    p[WHITE as usize] = [245, 245, 245];
    p[GREEN as usize] = [60, 230, 120];
    p[MAGENTA as usize] = [255, 80, 220];
    p[BACK as usize] = [0, 0, 0];
    p
}

pub struct Grid {
    pub width: usize,
    pub height: usize,
    /// Arcseconds per output pixel
    pub scale: f64,
    pub xi0: f64,
    pub eta0: f64,
}

impl Grid {
    /// Output pixel of a plane position: east to the left, north up.
    pub fn pixel(&self, xi: f64, eta: f64) -> (f64, f64) {
        ((self.xi0 - xi) / self.scale, (self.eta0 - eta) / self.scale)
    }
    fn plane_at(&self, u: f64, v: f64) -> (f64, f64) {
        (self.xi0 - u * self.scale, self.eta0 - v * self.scale)
    }
}

/// The grid that holds `corners` (plane positions), at the finest scale of the exposures (or `zoom` times finer, to fill a
/// small cut) unless that is more than `max_side`.
pub fn grid_for(corners: &[(f64, f64)], finest: f64, max_side: usize, margin: f64, zoom: f64) -> Option<Grid> {
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (x, y) in corners {
        (x0, x1, y0, y1) = (x0.min(*x), x1.max(*x), y0.min(*y), y1.max(*y));
    }
    if !(x1 > x0 || y1 > y0) && corners.len() < 2 {
        return None;
    }
    let (x0, x1, y0, y1) = (x0 - margin, x1 + margin, y0 - margin, y1 + margin);
    let scale = (finest / zoom).max((x1 - x0).max(y1 - y0) / max_side as f64);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some(Grid {
        width: (((x1 - x0) / scale).ceil() as usize).max(8),
        height: (((y1 - y0) / scale).ceil() as usize).max(8),
        scale,
        xi0: x1,
        eta0: y1,
    })
}

/// The exposure sampled on the grid: bilinear, or the mean of a block if the grid is coarser than the pixels.
pub fn reproject(ex: &Exposure, pixels: &[f32], plane: &Plane, g: &Grid) -> Vec<f32> {
    let (w, h) = (ex.image.width as usize, ex.image.height as usize);
    let block = ((g.scale / ex.scale) / 2.0).round() as i64;
    let mut out = vec![f32::NAN; g.width * g.height];
    for v in 0..g.height {
        for u in 0..g.width {
            let (xi, eta) = g.plane_at(u as f64 + 0.5, v as f64 + 0.5);
            let (ra, dec) = plane.deproject(xi, eta);
            let Some((x, y)) = ex.image.sky().to_pixel(ra, dec) else { continue };
            if !(x >= 0.5 && y >= 0.5 && x <= w as f64 + 0.5 && y <= h as f64 + 0.5) {
                continue;
            }
            let at = |i: i64, j: i64| -> f32 {
                if i < 1 || j < 1 || i > w as i64 || j > h as i64 {
                    f32::NAN
                } else {
                    pixels[(j as usize - 1) * w + i as usize - 1]
                }
            };
            out[v * g.width + u] = if block >= 1 {
                let (cx, cy) = (x.round() as i64, y.round() as i64);
                let (mut s, mut n) = (0.0f64, 0u32);
                for j in cy - block..=cy + block {
                    for i in cx - block..=cx + block {
                        let p = at(i, j);
                        if p.is_finite() {
                            s += p as f64;
                            n += 1;
                        }
                    }
                }
                if n > 0 { (s / n as f64) as f32 } else { f32::NAN }
            } else {
                let (fx, fy) = (x.floor() as i64, y.floor() as i64);
                let (dx, dy) = ((x - fx as f64) as f32, (y - fy as f64) as f32);
                let (a, b, c, d) = (at(fx, fy), at(fx + 1, fy), at(fx, fy + 1), at(fx + 1, fy + 1));
                (a * (1.0 - dx) * (1.0 - dy)) + (b * dx * (1.0 - dy)) + (c * (1.0 - dx) * dy) + (d * dx * dy)
            };
        }
    }
    out
}

/// Grey levels 0 to 239 with the same curve for the exposure, and `NO_DATA` where there is no data.
pub fn to_indices(values: &[f32]) -> Vec<u8> {
    let t = tone(values);
    values
        .iter()
        .map(|v| match (&t, v.is_finite()) {
            (Some(t), true) => (t.grey(*v) as u32 * 240 / 256) as u8,
            _ => NO_DATA,
        })
        .collect()
}

fn put(buf: &mut [u8], w: usize, h: usize, x: i64, y: i64, c: u8) {
    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
        buf[y as usize * w + x as usize] = c;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn text(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize, s: &str, c: u8, size: usize) {
    for (n, ch) in s.chars().enumerate() {
        for (j, row) in glyph(ch).into_iter().enumerate() {
            for i in (0..5).filter(|i| row >> (4 - i) & 1 == 1) {
                for a in 0..size {
                    for b in 0..size {
                        put(buf, w, h, (x + n * 6 * size + i * size + a) as i64, (y + j * size + b) as i64, c);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ring(buf: &mut [u8], w: usize, h: usize, cx: f64, cy: f64, r: f64, c: u8, dashed: bool) {
    let steps = (r * 8.0).ceil() as usize + 8;
    for k in 0..steps {
        if dashed && k % 2 == 1 {
            continue;
        }
        let a = k as f64 / steps as f64 * std::f64::consts::TAU;
        put(buf, w, h, (cx + r * a.cos()).round() as i64, (cy + r * a.sin()).round() as i64, c);
    }
}

/// Draws the markers of one exposure (`k`) over its picture, and the title.
pub fn decorate(buf: &mut [u8], g: &Grid, k: usize, markers: &[Marker], title: &str) {
    let (w, h) = (g.width, g.height);
    for m in markers {
        // Where it was before: small dots
        for (j, at) in m.at.iter().enumerate().take(k) {
            if let Some((xi, eta)) = at {
                let (u, v) = g.pixel(*xi, *eta);
                put(buf, w, h, u.round() as i64, v.round() as i64, m.colour);
                let _ = j;
            }
        }
        if let Some(Some((xi, eta))) = m.at.get(k) {
            let (u, v) = g.pixel(*xi, *eta);
            ring(buf, w, h, u, v, 9.0, m.colour, !m.measured.get(k).copied().unwrap_or(false));
            if !m.label.is_empty() {
                let (lx, ly) = ((u + 11.0).max(0.0) as usize, (v - 14.0).max(0.0) as usize);
                text(buf, w, h, lx, ly, &m.label, m.colour, 2);
            }
        }
    }
    let bar = title.chars().count() * 12 + 8;
    for y in 0..18.min(h) {
        for x in 0..bar.min(w) {
            buf[y * w + x] = BACK;
        }
    }
    text(buf, w, h, 4, 2, title, WHITE, 2);
}
