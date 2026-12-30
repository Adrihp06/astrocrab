//! Measure noise at the requested aperture, rather than deriving it from the
//! pixel variance under an independence assumption. Report unsupported cells.
use super::{
    background::Grid,
    regions,
    survey::{Field, Map, Plane},
};
use crate::{
    aperture::{median, robust},
    compare::fitsout::{float, history, int},
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn check(zero: Option<f64>, sky: Option<&crabfits::Sky>) -> Result<(f64, &crabfits::Sky), String> {
    let zp = zero.ok_or("--depth-map requires a calibrated zero point in the header or --zero-point")?;
    if !(0.0..=100.0).contains(&zp) {
        return Err("implausible zero point for --depth-map".into());
    }
    Ok((zp, sky.ok_or("--depth-map requires a celestial WCS for the pixel area")?))
}

pub(super) struct Depth {
    values: Vec<f32>,
    support: Vec<f32>,
    side: usize,
    zp: f64,
    pub summary: Value,
}
impl Depth {
    pub fn measure(
        f: &Field,
        p: &[f32],
        grid: &Grid,
        valid: &[u8],
        zero: f64,
        sky: &crabfits::Sky,
    ) -> Result<Self, String> {
        let (w, h) = (f.w, f.h);
        let side = f.options.extra.aperture_px.unwrap_or(10);
        let span = f.mesh.max(8 * side);
        let (nx, ny) = ((w / span).max(1), (h / span).max(1));
        let mut values = vec![f32::NAN; w * h];
        let mut support = vec![0.; w * h];
        let mut medians = vec![];
        let mut boxes = 0usize;
        for row in 0..ny {
            for col in 0..nx {
                let (x0, y0, x1, y1) = (col * w / nx, row * h / ny, (col + 1) * w / nx, (row + 1) * h / ny);
                let mut sample = vec![];
                // Cap work for single-pixel apertures in a very large mesh.
                // All sampled squares are fully supported and disjoint.
                let stride = side * (((x1 - x0) / side).max((y1 - y0) / side).div_ceil(256)).max(1);
                for y in (y0..y1.saturating_sub(side - 1)).step_by(stride) {
                    'aperture: for x in (x0..x1.saturating_sub(side - 1)).step_by(stride) {
                        let mut v = 0.;
                        for j in y..y + side {
                            for i in x..x + side {
                                let at = j * w + i;
                                if valid[at] == 0 {
                                    continue 'aperture;
                                }
                                v += f64::from(p[at]) - f64::from(grid.value(i, j, w, h).0);
                            }
                        }
                        sample.push(v / (side * side) as f64)
                    }
                }
                let n = sample.len();
                boxes += n;
                let sigma = if n >= 24 { robust(&mut sample).1 } else { 0. };
                let area = regions::area(sky, 0.5 * (x0 + x1 + 1) as f64, 0.5 * (y0 + y1 + 1) as f64);
                let mu = area
                    .filter(|_| sigma > 0.)
                    .map(|a| zero - 2.5 * (3. * sigma / a).log10())
                    .filter(|v| v.is_finite());
                if let Some(q) = mu {
                    medians.push(q);
                }
                for y in y0..y1 {
                    for i in y * w + x0..y * w + x1 {
                        support[i] = n as f32;
                        if valid[i] > 0
                            && let Some(q) = mu
                        {
                            values[i] = q as f32;
                        }
                    }
                }
            }
        }
        if medians.is_empty() {
            return Err("no depth cell contains 24 complete sky boxes with a measurable scatter and pixel area. Choose a smaller --aperture-px".into());
        }
        let summary = json!({"aperture_side_px":side,"sigma":3,"zero_point":zero,
            "columns":nx,"rows":ny,"valid_cells":medians.len(),"sky_boxes":boxes,
            "valid_pixels":values.iter().filter(|v|v.is_finite()).count(),
            "median_mag_arcsec2":median(&mut medians),"minimum_boxes":24,
            "estimator":"MAD of complete non-overlapping box means about the fitted sky. Area from the local WCS Jacobian at each cell centre."});
        Ok(Self { values, support, side, zp: zero, summary })
    }
    pub fn save(&self, path: &Path, map: &Map) -> Result<(), String> {
        let mut cards = vec![
            int("BOXSIDE", self.side as i64, "aperture width in pixels"),
            float("ZPINPUT", self.zp, "zero point for the input image"),
            int("NSIGMA", 3, "surface brightness threshold"),
        ];
        cards.extend(history("Depth from 1.4826 x MAD of sky box means. NaN marks unmeasured or masked pixels. This is not a completeness limit."));
        map.write(
            path,
            &[
                Plane { name: "DEPTH", product: "DEPTH", unit: "mag/arcsec^2", data: &self.values },
                Plane { name: "NBOX", product: "NBOX", unit: "count", data: &self.support },
            ],
            &cards,
        )
    }
}
