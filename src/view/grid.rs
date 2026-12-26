//! The place in the sky of any pixel, for a page that cannot run the WCS: a grid of positions that the WCS computed, which the
//! page interpolates. The grid is only kept if the interpolation was checked against the WCS and found to be good to a small
//! part of a pixel; otherwise the page makes no claim about the sky for a pixel that is not a measured source.
use crate::geo::Position;
use crabfits::Sky;

/// The largest error accepted, in pixels, anywhere that was checked.
pub const TOLERANCE_PIXELS: f64 = 0.02;
const STEPS: [usize; 6] = [3, 5, 9, 17, 33, 65];

pub struct Grid {
    pub nx: usize,
    pub ny: usize,
    pub width: f64,
    pub height: f64,
    pub ra0: f64,
    /// Right ascension of each node less `ra0`, in degrees, between -180 and 180; by rows of `nx` nodes from y = 1
    pub dra: Vec<f64>,
    pub dec: Vec<f64>,
    /// Largest distance between the WCS and the interpolation at the places checked
    pub error_arcsec: f64,
}

impl Grid {
    /// The position of the interpolation at FITS pixel (x, y): outside the pixel centres of the image, the nearest edge.
    /// The page does the same arithmetic.
    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        let f = |v: f64, n: usize, size: f64| {
            let t = ((v - 1.0) / (size - 1.0)).clamp(0.0, 1.0) * (n - 1) as f64;
            let i = (t.floor() as usize).min(n - 2);
            (i, t - i as f64)
        };
        let ((i, s), (j, t)) = (f(x, self.nx, self.width), f(y, self.ny, self.height));
        let node = |a: &[f64], i: usize, j: usize| a[j * self.nx + i];
        let mix = |a: &[f64]| {
            (node(a, i, j) * (1.0 - s) + node(a, i + 1, j) * s) * (1.0 - t)
                + (node(a, i, j + 1) * (1.0 - s) + node(a, i + 1, j + 1) * s) * t
        };
        ((self.ra0 + mix(&self.dra)).rem_euclid(360.0), mix(&self.dec))
    }
}

fn round(v: f64) -> f64 {
    (v * 1e9).round() / 1e9
}

/// The grid with the fewest nodes that is good enough, or the reason that there is none.
pub fn build(sky: &Sky, width: f64, height: f64, arcsec_per_pixel: f64) -> Result<Grid, String> {
    if width < 2.0 || height < 2.0 {
        return Err("the image is too small to interpolate".into());
    }
    let (ra0, _) = sky.to_sky((width + 1.0) / 2.0, (height + 1.0) / 2.0);
    let mut worst = f64::INFINITY;
    for n in STEPS {
        let (nx, ny) = (n.min(width as usize), n.min(height as usize));
        if nx < 2 || ny < 2 {
            continue;
        }
        let (mut dra, mut dec) = (Vec::with_capacity(nx * ny), Vec::with_capacity(nx * ny));
        for j in 0..ny {
            for i in 0..nx {
                let (x, y) = (
                    1.0 + i as f64 * (width - 1.0) / (nx - 1) as f64,
                    1.0 + j as f64 * (height - 1.0) / (ny - 1) as f64,
                );
                let (ra, d) = sky.to_sky(x, y);
                if !ra.is_finite() || !d.is_finite() {
                    return Err("the WCS has no position in part of the image".into());
                }
                dra.push(round((ra - ra0 + 540.0).rem_euclid(360.0) - 180.0));
                dec.push(round(d));
            }
        }
        let mut grid = Grid { nx, ny, width, height, ra0: round(ra0), dra, dec, error_arcsec: 0.0 };
        // Inside each cell: its centre and the middle of each half, where a smooth function is furthest from its chord.
        let mut error: f64 = 0.0;
        for j in 0..ny - 1 {
            for i in 0..nx - 1 {
                for (a, b) in [(0.5, 0.5), (0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let x = 1.0 + (i as f64 + a) * (width - 1.0) / (nx - 1) as f64;
                    let y = 1.0 + (j as f64 + b) * (height - 1.0) / (ny - 1) as f64;
                    let (ra, d) = sky.to_sky(x, y);
                    let (ia, id) = grid.at(x, y);
                    error = error.max(Position { ra, dec: d }.separation(&Position { ra: ia, dec: id }));
                }
            }
        }
        grid.error_arcsec = error;
        if error <= TOLERANCE_PIXELS * arcsec_per_pixel {
            return Ok(grid);
        }
        worst = error;
    }
    Err(format!(
        "the WCS is too distorted to interpolate to {TOLERANCE_PIXELS} pixels: the best grid was off by {worst:.4} arcseconds"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interpolation_is_the_wcs_to_a_small_part_of_a_pixel_everywhere() {
        let image = crate::fits::open("site/sky.fits").unwrap();
        let (w, h) = (image.width, image.height);
        let spp = crate::identify::scale(image.sky(), (w + 1.0) / 2.0, (h + 1.0) / 2.0);
        let g = build(image.sky(), w, h, spp).unwrap();
        assert!(g.error_arcsec <= TOLERANCE_PIXELS * spp);
        // Places that were not checked: a lattice that no node or cell centre falls on
        let mut worst: f64 = 0.0;
        for i in 0..97 {
            for j in 0..89 {
                let (x, y) = (1.0 + i as f64 * (w - 1.0) / 96.0 + 0.0137, 1.0 + j as f64 * (h - 1.0) / 88.0 + 0.0071);
                let (x, y) = (x.min(w), y.min(h));
                let (ra, dec) = image.sky().to_sky(x, y);
                let (ia, id) = g.at(x, y);
                worst = worst.max(Position { ra, dec }.separation(&Position { ra: ia, dec: id }));
            }
        }
        assert!(worst < TOLERANCE_PIXELS * spp, "{worst} arcseconds");
        // Outside the pixel centres it is the nearest edge, never an extrapolation
        assert_eq!(g.at(-50.0, 3.0), g.at(1.0, 3.0));
    }

    #[test]
    fn a_wcs_that_cannot_be_interpolated_gives_no_grid() {
        let image = crate::fits::open("site/sky.fits").unwrap();
        // Asking for more than the grids can give
        assert!(build(image.sky(), image.width, image.height, 1e-9).is_err());
        assert!(build(image.sky(), 1.0, 10.0, 0.26).is_err());
    }
}
