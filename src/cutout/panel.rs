//! A square of sky with north up and east to the left, whatever the turn of the image it comes from.
use crate::geo::Position;
use crabfits::Sky;
use std::ops::Range;

/// Points between two places that are worked out exactly. In between, straight lines.
const NODE: usize = 16;

/// Which point of the sky is under each point of a panel: the plane that touches the sky at its centre.
pub struct Grid {
    centre: Position,
    /// Points a side: a multiple of `NODE`
    pub side: usize,
    /// Degrees from one to the next
    step: f64,
}

impl Grid {
    /// `size` in arcseconds, and the fewest points a side.
    pub fn new(centre: Position, size: f64, least: usize) -> Self {
        let side = least.next_multiple_of(2 * NODE);
        Self { centre, side, step: size / 3600.0 / side as f64 }
    }

    /// Position under a point, counted from the upper left corner of the panel.
    pub fn at(&self, across: f64, down: f64) -> Position {
        let half = self.side as f64 / 2.0;
        let (e, n) = (((half - across) * self.step).to_radians(), ((half - down) * self.step).to_radians());
        let (s, c) = self.centre.dec.to_radians().sin_cos();
        let away = c - n * s;
        let ra = (self.centre.ra + e.atan2(away).to_degrees()).rem_euclid(360.0);
        Position { ra, dec: (s + n * c).atan2(e.hypot(away)).to_degrees() }
    }

    /// Where an image has each place of the panel.
    pub fn onto(&self, sky: &Sky) -> Places {
        let n = self.side / NODE + 1;
        let node = |i: usize| {
            let p = self.at((i % n * NODE) as f64, (i / n * NODE) as f64);
            sky.to_pixel(p.ra, p.dec).unwrap_or((f64::NAN, f64::NAN))
        };
        Places { side: self.side, nodes: (0..n * n).map(node).collect() }
    }
}

/// Pixels of an image under the points of a panel. As in FITS, the centre of the first one is (1, 1).
pub struct Places {
    side: usize,
    nodes: Vec<(f64, f64)>,
}

impl Places {
    /// Pixel under a point of the panel.
    pub fn at(&self, across: f64, down: f64) -> (f64, f64) {
        let n = self.side / NODE;
        let cell = |v: f64| ((v / NODE as f64) as usize).min(n - 1);
        let (i, j) = (cell(across), cell(down));
        let (a, d) = (across / NODE as f64 - i as f64, down / NODE as f64 - j as f64);
        let mix = |p: (f64, f64), q: (f64, f64), k: f64| (p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k);
        let k = j * (n + 1) + i;
        mix(mix(self.nodes[k], self.nodes[k + 1], a), mix(self.nodes[k + n + 1], self.nodes[k + n + 2], a), d)
    }

    /// Columns and rows of an image that the panel needs, counted from 0.
    pub fn needs(&self, width: usize, height: usize) -> [Range<usize>; 2] {
        let range = |v: &dyn Fn(&(f64, f64)) -> f64, size: usize| {
            let known = || self.nodes.iter().map(v).filter(|v| v.is_finite());
            let (from, to) = (known().fold(f64::INFINITY, f64::min), known().fold(f64::NEG_INFINITY, f64::max));
            let to = (to + 1.0).clamp(0.0, size as f64) as usize;
            ((from - 2.0).clamp(0.0, size as f64) as usize).min(to)..to
        };
        [range(&|p| p.0, width), range(&|p| p.1, height)]
    }

    /// The value of the pixel under each point: nothing is mixed, so a single bright pixel stays as it is. With `fine`
    /// over 1, the mean of that many by that many points, for images with pixels smaller than those of the panel.
    /// NaN where there is no data. `pixels` are those of `area`.
    pub fn take(&self, pixels: &[f32], area: &[Range<usize>; 2], fine: usize) -> Vec<f32> {
        let [columns, rows] = area;
        let one = |across: f64, down: f64| {
            let (x, y) = self.at(across, down);
            let (x, y) = ((x - 0.5).floor(), (y - 0.5).floor());
            let inside =
                x >= columns.start as f64 && x < columns.end as f64 && y >= rows.start as f64 && y < rows.end as f64;
            if inside {
                pixels[(y as usize - rows.start) * columns.len() + x as usize - columns.start]
            } else {
                f32::NAN
            }
        };
        let part = |i: usize, k: usize| i as f64 + (k as f64 + 0.5) / fine as f64;
        let mut out = Vec::with_capacity(self.side * self.side);
        for j in 0..self.side {
            for i in 0..self.side {
                let all = (0..fine * fine).map(|k| one(part(i, k % fine), part(j, k / fine))).sum::<f32>();
                out.push(all / (fine * fine) as f32);
            }
        }
        out
    }
}

/// Arcseconds from a pixel to the next one at a place of the image, in the direction where they are closest.
pub fn finest(sky: &Sky, x: f64, y: f64) -> f64 {
    let at = |x: f64, y: f64| {
        let (ra, dec) = sky.to_sky(x, y);
        Position { ra, dec }
    };
    let here = at(x, y);
    let step = |p: Position| {
        let (s, c) = here.direction(&p).to_radians().sin_cos();
        let far = here.separation(&p);
        (far * s, far * c)
    };
    let ((a, b), (c, d)) = (step(at(x + 1.0, y)), step(at(x, y + 1.0)));
    // The smaller singular value.
    let (whole, area) = (a * a + b * b + c * c + d * d, (a * d - b * c).abs());
    ((whole - (whole * whole - 4.0 * area * area).max(0.0).sqrt()) / 2.0).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(name: &str) -> Sky {
        let path = format!("{}/crabfits/tests/samples/{name}_sky.fits", env!("CARGO_MANIFEST_DIR"));
        let f = crabfits::open(path).unwrap();
        let i = f.parts().iter().position(|p| p.header.has("CRVAL1")).unwrap();
        f.sky(i).unwrap()
    }

    #[test]
    fn every_kind_of_image_is_placed_within_a_hundredth_of_a_pixel() {
        for name in ["ztf", "sip", "sdss", "ps1", "cdelt"] {
            let sky = sky(name);
            for (x, y) in [(3.0, 5.0), (700.0, 1100.0), (1990.0, 1400.0)] {
                let (ra, dec) = sky.to_sky(x, y);
                let g = Grid::new(Position { ra, dec }, 600.0, 480);
                let places = g.onto(&sky);
                let middle = places.at(240.0, 240.0);
                assert!((middle.0 - x).hypot(middle.1 - y) < 1e-4, "{name}: {middle:?}, not {x} {y}");
                for (across, down) in [(0.5, 0.5), (479.5, 8.0), (100.3, 333.3), (250.0, 471.9)] {
                    let p = g.at(across, down);
                    let (exact, line) = (sky.to_pixel(p.ra, p.dec).unwrap(), places.at(across, down));
                    let off = (exact.0 - line.0).hypot(exact.1 - line.1);
                    assert!(off < 0.01, "{name}: {off} pixels at {across} {down}");
                }
            }
        }
    }

    #[test]
    fn north_is_up_and_east_is_left() {
        for centre in [Position { ra: 0.001, dec: 60.0 }, Position { ra: 200.0, dec: -89.99 }] {
            let g = Grid::new(centre, 60.0, 100);
            let half = g.side as f64 / 2.0;
            for (across, down, angle) in [(half, 0.0, 0.0), (0.0, half, 90.0), (half, 2.0 * half, 180.0)] {
                let p = g.at(across, down);
                assert!((centre.separation(&p) - 30.0).abs() < 1e-3);
                let turn = (centre.direction(&p) - angle + 540.0) % 360.0 - 180.0;
                assert!(turn.abs() < 1e-6, "{turn}");
            }
        }
    }

    /// Wherever it falls and whatever the turn, one bright pixel covers its own area of the panel, whole.
    #[test]
    fn a_single_bright_pixel_is_never_lost_nor_softened() {
        let sky = sky("sdss");
        let least = 60.0 / finest(&sky, 500.0, 500.0);
        for k in 0..200 {
            let (x, y) = (400.0 + k as f64 * 0.37, 500.0 + k as f64 * 0.73);
            let (ra, dec) = sky.to_sky(x, y);
            let g = Grid::new(Position { ra, dec }, 60.0, (2.0 * least).ceil() as usize);
            let places = g.onto(&sky);
            let area = places.needs(2048, 1489);
            let mut pixels = vec![0.0; area[0].len() * area[1].len()];
            let (i, j) = (x.round() as usize - 1 - area[0].start + k % 7, y.round() as usize - 1 - area[1].start);
            pixels[j * area[0].len() + i] = 1000.0;
            let panel = places.take(&pixels, &area, 1);
            let bright = panel.iter().filter(|v| **v > 0.0).count();
            assert!(bright > 0 && panel.iter().all(|v| [0.0, 1000.0].contains(v)), "{bright}");
        }
    }

    #[test]
    fn what_is_out_of_the_image_has_no_data() {
        let sky = sky("ztf");
        let (ra, dec) = sky.to_sky(1.0, 1500.0);
        let g = Grid::new(Position { ra, dec }, 60.0, 480);
        let places = g.onto(&sky);
        let area = places.needs(3072, 3080);
        assert_eq!(area[0].start, 0);
        let v = places.take(&vec![1.0; area[0].len() * area[1].len()], &area, 1);
        let out = v.iter().filter(|v| v.is_nan()).count() as f64 / v.len() as f64;
        assert!((out - 0.49).abs() < 0.02, "{out}");
    }
}
