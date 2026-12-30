use crate::error::{Error, Result, damaged, unsupported};
use crate::header::Header;

/// From pixels to the sky and back: tangent (or, for WISE and others, orthographic SIN) projection, with SIP or TPV
/// distortion if there is any.
///
/// Other projections and frames are refused, never approximated.
#[derive(Debug, Clone)]
pub struct Sky {
    /// Right ascension and declination of the reference point, in degrees
    centre: [f64; 2],
    pixel: [f64; 2],
    matrix: [[f64; 2]; 2],
    /// Coefficients (power of u, power of v, value) of each axis
    sip: [Vec<(i32, i32, f64)>; 2],
    tpv: Option<[[f64; 17]; 2]>,
    /// Orthographic (SIN) instead of tangent projection, without the slant terms of the standard
    orthographic: bool,
}

impl Sky {
    /// From the keywords of a header.
    pub fn new(h: &Header) -> Result<Self> {
        let text = |k: &str| h.text(k).unwrap_or_default();
        let n = |k: &str| h.float(k);
        let need = |k: &str| n(k)?.ok_or_else(|| Error::Damaged(format!("{k} is missing")));
        if !h.has("CTYPE1") {
            return Err(Error::Request("the image does not say where it points (no CTYPE1)".into()));
        }
        for key in ["CUNIT1", "CUNIT2"] {
            if !matches!(text(key).trim().to_ascii_lowercase().as_str(), "" | "deg" | "degree" | "degrees") {
                return unsupported(format!("{key} is not in degrees"));
            }
        }
        // A 2D WCS cannot account for changes in sky coordinates along
        // another axis. Use the logical axes for tile-compressed images.
        let axis_key = if h.is_true("ZIMAGE") { "ZNAXIS" } else { "NAXIS" };
        let axes = h.size(axis_key)?.unwrap_or(2);
        if axes > 999 {
            return damaged("too many WCS axes");
        }
        for i in 3..=axes {
            for j in 1..=2 {
                for key in [format!("CD{j}_{i}"), format!("PC{j}_{i}"), format!("PC{j:03}{i:03}")] {
                    if n(&key)?.is_some_and(|x| x != 0.) {
                        return unsupported(format!(
                            "{key} couples a sky coordinate to the cube axis. A 2D WCS is unsafe here"
                        ));
                    }
                }
            }
        }
        let types = [text("CTYPE1"), text("CTYPE2")];
        let swapped = types[0].starts_with("DEC-");
        let (ra, dec) = if swapped { (&types[1], &types[0]) } else { (&types[0], &types[1]) };
        let kind = ra.strip_prefix("RA---").filter(|k| dec.strip_prefix("DEC--") == Some(*k));
        let Some(kind @ ("TAN" | "TAN-SIP" | "TPV" | "SIN" | "SIN-SIP")) = kind else {
            return unsupported(format!("projection {:?} (only TAN, TAN-SIP, TPV, SIN and SIN-SIP)", types[0]));
        };
        let orthographic = kind.starts_with("SIN");
        // The slant of the orthographic projection is another projection: not approximated.
        if orthographic && (1..=2).any(|k| n(&format!("PV2_{k}")).is_ok_and(|v| v.is_some_and(|v| v != 0.0))) {
            return unsupported("slant orthographic projection (PV2_1, PV2_2)");
        }
        let frame = h.text("RADESYS").or(h.text("RADECSYS")).unwrap_or_default();
        let year = n("EQUINOX")?.or(n("EPOCH")?).unwrap_or(2000.0);
        if !matches!(frame.trim(), "" | "ICRS" | "FK5") || (frame.trim() != "ICRS" && year != 2000.0) {
            return unsupported(format!("coordinates in {frame} {year} (only ICRS and J2000)"));
        }
        if n("LONPOLE")?.is_some_and(|p| (p - 180.0).abs() > 1e-6) {
            return unsupported("rotated pole (LONPOLE)");
        }
        let mut matrix = [[0.0; 2]; 2];
        let cd = (1..=2).any(|i| (1..=2).any(|j| h.has(&format!("CD{i}_{j}"))));
        let pc = |i: usize, j: usize| Ok::<_, Error>(n(&format!("PC{i}_{j}"))?.or(n(&format!("PC00{i}00{j}"))?));
        let any_pc = pc(1, 1)?.or(pc(1, 2)?).or(pc(2, 1)?).or(pc(2, 2)?).is_some();
        if cd {
            for (i, row) in matrix.iter_mut().enumerate() {
                for (j, x) in row.iter_mut().enumerate() {
                    *x = n(&format!("CD{}_{}", i + 1, j + 1))?.unwrap_or(0.0);
                }
            }
        } else {
            let scale = [need("CDELT1")?, need("CDELT2")?];
            // The turn belongs to the axis of the declination.
            let turn = n(if swapped { "CROTA1" } else { "CROTA2" })?.unwrap_or(0.0);
            if swapped && turn != 0.0 {
                return unsupported("a turned image with swapped axes");
            }
            let (s, c) = turn.to_radians().sin_cos();
            for i in 0..2 {
                for j in 0..2 {
                    matrix[i][j] = if any_pc {
                        scale[i] * pc(i + 1, j + 1)?.unwrap_or(if i == j { 1.0 } else { 0.0 })
                    } else {
                        [[scale[0] * c, -scale[1] * s], [scale[0] * s, scale[1] * c]][i][j]
                    };
                }
            }
        }
        let determinant = matrix[0][0] * matrix[1][1] - matrix[0][1] * matrix[1][0];
        if !determinant.is_finite() || determinant == 0.0 {
            return damaged("the scale of the image is zero");
        }
        let mut sip = [vec![], vec![]];
        for (axis, name) in ["A", "B"].iter().enumerate() {
            let order = n(&format!("{name}_ORDER"))?.unwrap_or(0.0);
            if !(0.0..=9.0).contains(&order) {
                return damaged("impossible SIP order");
            }
            for p in 0..=order as i32 {
                for q in 0..=order as i32 - p {
                    if let Some(v) = n(&format!("{name}_{p}_{q}"))? {
                        sip[axis].push((p, q, v));
                    }
                }
            }
        }
        // Older programs write the TPV terms under the plain name.
        let pv = |i: usize, k: usize| n(&format!("PV{i}_{k}"));
        let mut tpv = None;
        if kind == "TPV" || (kind == "TAN" && (pv(1, 1)?.is_some() || pv(2, 1)?.is_some())) {
            let mut all = [[0.0; 17]; 2];
            for (i, row) in all.iter_mut().enumerate() {
                for (k, x) in row.iter_mut().enumerate() {
                    *x = pv(i + 1, k)?.unwrap_or(if k == 1 { 1.0 } else { 0.0 });
                }
                if (17..=39).any(|k| pv(i + 1, k).is_ok_and(|v| v.is_some_and(|v| v != 0.0))) {
                    return unsupported("TPV distortion above fourth order");
                }
            }
            if swapped {
                return unsupported("TPV with swapped axes");
            }
            tpv = Some(all);
        }
        let (mut centre, pixel) = ([need("CRVAL1")?, need("CRVAL2")?], [need("CRPIX1")?, need("CRPIX2")?]);
        if swapped {
            centre.swap(0, 1);
            matrix.swap(0, 1);
        }
        if centre[1].abs() > 90.0 {
            return damaged("a declination beyond the pole");
        }
        Ok(Self { centre: [centre[0].rem_euclid(360.0), centre[1]], pixel, matrix, sip, tpv, orthographic })
    }

    /// Square root of local sky area, in arcseconds per pixel. Estimate
    /// the distortion Jacobian across one pixel, before celestial rotation.
    /// This stays well defined when a pixel straddles either celestial pole.
    /// Returns NaN on or beyond the limb of an orthographic projection.
    pub fn arcsec_per_pixel(&self, x: f64, y: f64) -> f64 {
        let (e, n) = self.plane(x, y);
        let r2 = e.to_radians().powi(2) + n.to_radians().powi(2);
        // d(solid angle) / d(projected area) = cos(c)^3 for TAN and
        // 1 / cos(c) for SIN, where c is the angle from the reference.
        let jacobian = if self.orthographic {
            if r2 >= 1.0 {
                return f64::NAN;
            }
            1.0 / (1.0 - r2).sqrt()
        } else {
            1.0 / ((1.0 + r2) * (1.0 + r2).sqrt())
        };
        let diff = |dx, dy| {
            let a = self.plane(x + dx, y + dy);
            let b = self.plane(x - dx, y - dy);
            (a.0 - b.0, a.1 - b.1)
        };
        let ((ax, ay), (bx, by)) = (diff(0.5, 0.0), diff(0.0, 0.5));
        3600.0 * ((ax * by - ay * bx).abs() * jacobian).sqrt()
    }

    /// Right ascension and declination, in degrees, of a pixel.
    ///
    /// As in the standard and in DS9, the centre of the first pixel is (1, 1): add 1 to the place of a pixel
    /// in the vectors of this library.
    pub fn to_sky(&self, x: f64, y: f64) -> (f64, f64) {
        let (e, n) = self.plane(x, y);
        // Back from the tangent plane.
        let (e, n) = (e.to_radians(), n.to_radians());
        let (s0, c0) = self.centre[1].to_radians().sin_cos();
        if self.orthographic {
            // On the sphere of the projection; a point outside it (beyond 90 degrees) is put on its edge.
            let w = (1.0 - e * e - n * n).max(0.0).sqrt();
            let ra = (self.centre[0] + e.atan2(w * c0 - n * s0).to_degrees()).rem_euclid(360.0);
            return (ra, (w * s0 + n * c0).clamp(-1.0, 1.0).asin().to_degrees());
        }
        let down = c0 - n * s0;
        let ra = (self.centre[0] + e.atan2(down).to_degrees()).rem_euclid(360.0);
        (ra, (s0 + n * c0).atan2(e.hypot(down)).to_degrees())
    }

    /// Pixel where a position of the sky (degrees) falls, which may be out of the image. `None` if it is on
    /// the other side of the sky, or where the distortion makes no sense.
    pub fn to_pixel(&self, ra: f64, dec: f64) -> Option<(f64, f64)> {
        let (s0, c0) = self.centre[1].to_radians().sin_cos();
        let (s, c) = dec.to_radians().sin_cos();
        let (sa, ca) = (ra - self.centre[0]).to_radians().sin_cos();
        let near = s * s0 + c * c0 * ca;
        if near.is_nan() || near <= 1e-9 {
            return None;
        }
        let (e, n) = if self.orthographic {
            ((c * sa).to_degrees(), (s * c0 - c * s0 * ca).to_degrees())
        } else {
            ((c * sa / near).to_degrees(), ((s * c0 - c * s0 * ca) / near).to_degrees())
        };
        // First without distortion, and then Newton's method.
        let m = &self.matrix;
        let determinant = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let back =
            |e: f64, n: f64| ((m[1][1] * e - m[0][1] * n) / determinant, (m[0][0] * n - m[1][0] * e) / determinant);
        let (u, v) = back(e, n);
        let (mut x, mut y) = (u + self.pixel[0], v + self.pixel[1]);
        if self.tpv.is_none() && self.sip.iter().all(Vec::is_empty) {
            return Some((x, y));
        }
        for _ in 0..30 {
            let (pe, pn) = self.plane(x, y);
            let (xe, xn) = self.plane(x + 0.5, y);
            let (ye, yn) = self.plane(x, y + 0.5);
            let (a, b, c, d) = (2.0 * (xe - pe), 2.0 * (ye - pe), 2.0 * (xn - pn), 2.0 * (yn - pn));
            let (de, dn, whole) = (e - pe, n - pn, a * d - b * c);
            let (dx, dy) = ((d * de - b * dn) / whole, (a * dn - c * de) / whole);
            (x, y) = (x + dx, y + dy);
            if !(x.is_finite() && y.is_finite()) {
                return None;
            }
            if dx.hypot(dy) < 1e-7 {
                return Some((x, y));
            }
        }
        None
    }

    /// Degrees to the east and to the north in the tangent plane.
    fn plane(&self, x: f64, y: f64) -> (f64, f64) {
        let (u, v) = (x - self.pixel[0], y - self.pixel[1]);
        let bent = |c: &[(i32, i32, f64)]| c.iter().map(|(p, q, k)| k * u.powi(*p) * v.powi(*q)).sum::<f64>();
        let (u, v) = (u + bent(&self.sip[0]), v + bent(&self.sip[1]));
        let m = &self.matrix;
        let (mut e, mut n) = (m[0][0] * u + m[0][1] * v, m[1][0] * u + m[1][1] * v);
        if let Some([a, b]) = &self.tpv {
            let polynomial = |c: &[f64; 17], x: f64, y: f64| {
                let r = x.hypot(y);
                let (x2, y2) = (x * x, y * y);
                let terms = [
                    1.0,
                    x,
                    y,
                    r,
                    x2,
                    x * y,
                    y2,
                    x2 * x,
                    x2 * y,
                    x * y2,
                    y2 * y,
                    r * r * r,
                    x2 * x2,
                    x2 * x * y,
                    x2 * y2,
                    x * y2 * y,
                    y2 * y2,
                ];
                c.iter().zip(terms).map(|(c, t)| c * t).sum::<f64>()
            };
            (e, n) = (polynomial(a, e, n), polynomial(b, n, e));
        }
        (e, n)
    }
}

#[cfg(test)]
mod area_tests {
    use super::Sky;

    #[test]
    fn local_area_is_invariant_under_rotation_to_poles_and_reflection() {
        let mut sky = Sky {
            centre: [359.999, 89.9999],
            pixel: [512.5, 400.5],
            matrix: [[-1.2 / 3600., 0.9 / 3600.], [0.9 / 3600., 1.2 / 3600.]],
            sip: [vec![], vec![]],
            tpv: None,
            orthographic: false,
        };
        for dec in [90., 89.9999, 0., -89.999, -90.] {
            sky.centre[1] = dec;
            for sin in [false, true] {
                sky.orthographic = sin;
                assert!((sky.arcsec_per_pixel(512.5, 400.5) - 1.5).abs() < 1e-10);
                let (ra, dec) = sky.to_sky(512.5, 400.5);
                assert!(ra.is_finite() && dec.is_finite());
            }
        }
        sky.matrix = [[2.0 / 3600., 0.1 / 3600.], [0., 0.5 / 3600.]];
        assert!((sky.arcsec_per_pixel(512.5, 400.5) - 1.0).abs() < 1e-10);
        sky.matrix = [[1., 0.], [0., 1.]];
        // An orthographic point 30 degrees from the centre, projected radius 0.5 radians.
        let offset = 0.5_f64.to_degrees();
        let k = sky.arcsec_per_pixel(512.5 + offset, 400.5);
        assert!((k - 3600. / 0.75_f64.sqrt().sqrt()).abs() < 1e-7);
        assert!(sky.arcsec_per_pixel(512.5 + 60., 400.5).is_nan());
        sky.orthographic = false;
        let k = sky.arcsec_per_pixel(512.5 + offset, 400.5);
        assert!((k - 3600. / 1.25_f64.powf(0.75)).abs() < 1e-7);
        sky.sip[0].push((2, 0, 0.01));
        let k = sky.arcsec_per_pixel(517.5, 400.5);
        let r2 = 5.25_f64.to_radians().powi(2);
        assert!((k - 3600. * 1.1_f64.sqrt() / (1. + r2).powf(0.75)).abs() < 1e-7);
    }
}
