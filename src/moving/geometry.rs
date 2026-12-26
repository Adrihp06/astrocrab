//! Positions of moving things are fitted on a plane tangent to the sky, in arcseconds, so that the crossing of RA = 0 and
//! the shrinking of RA near the poles are never a problem of the fit.
use crate::geo::Position;

#[derive(Debug, Clone, Copy)]
pub struct Plane {
    a0: f64,
    d0: f64,
}

impl Plane {
    /// The point where the plane touches the sky: the mean of the directions, not of the numbers (they jump at RA = 0).
    pub fn around(points: &[(f64, f64)]) -> Option<Self> {
        let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
        for (ra, dec) in points {
            let (a, d) = (ra.to_radians(), dec.to_radians());
            x += d.cos() * a.cos();
            y += d.cos() * a.sin();
            z += d.sin();
        }
        let norm = (x * x + y * y + z * z).sqrt();
        // Directions that cancel out (a field on the whole sky) have no middle.
        (norm > 1e-3 * points.len() as f64 && !points.is_empty())
            .then(|| Self { a0: y.atan2(x), d0: (z / norm).asin() })
    }

    pub fn centre(&self) -> Position {
        Position { ra: self.a0.to_degrees().rem_euclid(360.0), dec: self.d0.to_degrees() }
    }

    /// East and north, in arcseconds. `None` more than about 80 degrees from the point of contact, where the plane is useless.
    pub fn project(&self, ra: f64, dec: f64) -> Option<(f64, f64)> {
        let (a, d) = (ra.to_radians(), dec.to_radians());
        let da = a - self.a0;
        let c = self.d0.sin() * d.sin() + self.d0.cos() * d.cos() * da.cos();
        if c < 0.17 {
            return None;
        }
        let xi = d.cos() * da.sin() / c;
        let eta = (self.d0.cos() * d.sin() - self.d0.sin() * d.cos() * da.cos()) / c;
        Some((xi.to_degrees() * 3600.0, eta.to_degrees() * 3600.0))
    }

    pub fn deproject(&self, xi: f64, eta: f64) -> (f64, f64) {
        let (x, y) = ((xi / 3600.0).to_radians(), (eta / 3600.0).to_radians());
        let rho = x.hypot(y);
        let c = rho.atan();
        let (sc, cc) = c.sin_cos();
        let dec = (cc * self.d0.sin() + if rho > 0.0 { y * sc * self.d0.cos() / rho } else { 0.0 }).asin();
        let ra = self.a0 + (x * sc).atan2(rho * self.d0.cos() * cc - y * self.d0.sin() * sc);
        (ra.to_degrees().rem_euclid(360.0), dec.to_degrees())
    }
}

/// Direction of a motion, in degrees from north towards east, from 0 to 360.
pub fn position_angle(east: f64, north: f64) -> f64 {
    east.atan2(north).to_degrees().rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plane_works_across_ra_zero_and_back() {
        let p = Plane::around(&[(359.99, 10.0), (0.01, 10.0)]).unwrap();
        assert!(p.centre().ra < 0.001 || p.centre().ra > 359.999, "{:?}", p.centre());
        let (x1, _) = p.project(359.995, 10.0).unwrap();
        let (x2, _) = p.project(0.005, 10.0).unwrap();
        assert!(x1 < 0.0 && x2 > 0.0 && (x2 - x1 - 36.0 * 0.9848).abs() < 0.2, "{x1} {x2}");
        let (ra, dec) = p.deproject(x2, 12.5);
        let (back, _) = (p.project(ra, dec).unwrap(), 0);
        assert!((back.0 - x2).abs() < 1e-6 && (back.1 - 12.5).abs() < 1e-6);
        assert!((0.0..360.0).contains(&ra));
    }

    #[test]
    fn angles() {
        assert!((position_angle(1.0, 0.0) - 90.0).abs() < 1e-12 && (position_angle(-1.0, 0.0) - 270.0).abs() < 1e-12);
        assert!(position_angle(0.0, 1.0).abs() < 1e-12);
    }

    #[test]
    fn opposite_directions_have_no_middle() {
        assert!(Plane::around(&[(0.0, 0.0), (180.0, 0.0)]).is_none());
    }
}
