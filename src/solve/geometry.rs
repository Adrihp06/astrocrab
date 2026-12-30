//! FITS pixel coordinates and gnomonic east/north offsets in arcseconds.
use crate::geo::Position;
use serde::Serialize;

pub(super) type P = [f64; 2];
pub(super) fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
pub(super) fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
pub(super) fn mul(p: P, k: f64) -> P {
    [p[0] * k, p[1] * k]
}
pub(super) fn sq(p: P) -> f64 {
    p[0] * p[0] + p[1] * p[1]
}
pub(super) fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn inverse([a, b]: [P; 2], p: P) -> P {
    mul([cross(p, b), cross(a, p)], 1. / cross(a, b))
}

pub(super) fn centre(points: &[Position]) -> Result<Position, String> {
    let (mut x, mut y, mut z) = (0., 0., 0.);
    for p in points {
        let (s, c) = p.dec.to_radians().sin_cos();
        let (v, u) = p.ra.to_radians().sin_cos();
        x += u * c;
        y += v * c;
        z += s;
    }
    Position::new(y.atan2(x).to_degrees().rem_euclid(360.), z.atan2(x.hypot(y)).to_degrees())
}

pub(super) fn project(origin: Position, sky: &[Position]) -> Result<Vec<P>, String> {
    let (s, c) = origin.dec.to_radians().sin_cos();
    sky.iter()
        .map(|p| {
            let (v, u) = p.dec.to_radians().sin_cos();
            let (a, b) = (p.ra - origin.ra).to_radians().sin_cos();
            let d = s * v + c * u * b;
            if d < 6f64.to_radians().cos() || !d.is_finite() {
                return Err("Supply a local star field within six degrees of its centre".into());
            }
            Ok(mul([u * a, c * v - s * u * b], 1f64.to_degrees() * 3600. / d))
        })
        .collect()
}

pub(super) fn sky(origin: Position, p: P) -> Position {
    let (s, c) = origin.dec.to_radians().sin_cos();
    let [e, n] = mul(p, 1f64.to_radians() / 3600.);
    let down = c - n * s;
    Position {
        ra: (origin.ra + e.atan2(down).to_degrees()).rem_euclid(360.),
        dec: (s + n * c).atan2(e.hypot(down)).to_degrees(),
    }
}

/// Maps centred detector coordinates (pixels) to the tangent plane (arcsec).
/// Terms are 1, x, y, x*x, x*y, y*y in that order.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Plate(pub [P; 6]);

#[derive(Serialize, Debug)]
pub(super) struct Wcs {
    pub projection: &'static str,
    pub frame: &'static str,
    pub crval: P,
    pub crpix: P,
    pub cd: [P; 2],
    pub arcsec_per_pixel: f64,
    pub parity: i8,
    /// Pixel corrections [A, B], each in order u², uv, v².
    pub sip: Option<[[f64; 3]; 2]>,
}

impl Plate {
    pub fn at(self, [x, y]: P) -> P {
        let [a, b, c, d, e, f] = self.0;
        add(a, add(mul(add(b, add(mul(d, x), mul(e, y))), x), mul(add(c, mul(f, y)), y)))
    }

    fn columns(self, [x, y]: P) -> [P; 2] {
        let [_, b, c, d, e, f] = self.0;
        [add(b, add(mul(d, 2. * x), mul(e, y))), add(c, add(mul(e, x), mul(f, 2. * y)))]
    }

    pub fn scale(self) -> f64 {
        cross(self.0[1], self.0[2]).abs().sqrt()
    }

    // Reject extreme scales, excessive shear and quadratic terms which would
    // change the local plate scale substantially towards an unobserved corner.
    pub fn plausible(self, half: P) -> bool {
        let [a, b] = self.columns([0.; 2]);
        let s = self.scale();
        if !(0.001..=600.).contains(&s) || s * sq(half).sqrt() > 21600. {
            return false;
        }
        if sq(a) + sq(b) > 2.007 * s * s {
            return false;
        }
        [half, [half[0], -half[1]]].into_iter().all(|p| {
            let [x, y] = self.columns(p);
            sq(sub(x, a)) + sq(sub(y, b)) < (0.05 * s).powi(2)
        })
    }

    /// The zero of the fitted plane gives CRPIX. Translating a quadratic
    /// exactly to this origin leaves a Jacobian (CD) and second order terms.
    /// Apply inverse CD to those terms to express SIP in detector pixels.
    pub fn wcs(self, origin: Position, centre: P, frame: &'static str) -> Result<Wcs, String> {
        let mut p = [0.; 2];
        for _ in 0..8 {
            p = sub(p, inverse(self.columns(p), self.at(p)));
        }
        if !sq(p).is_finite() || sq(p) > sq(centre) || sq(self.at(p)).sqrt() > 1e-6 {
            return Err("Cannot place a stable tangent point on the fitted plane".into());
        }
        let cols @ [a, b] = self.columns(p);
        let sip = self.0[3..].iter().any(|v| *v != [0.; 2]).then(|| {
            let [d, e, f] = [self.0[3], self.0[4], self.0[5]].map(|q| inverse(cols, q));
            [[d[0], e[0], f[0]], [d[1], e[1], f[1]]]
        });
        Ok(Wcs {
            projection: if sip.is_some() { "TAN-SIP" } else { "TAN" },
            frame,
            crval: [origin.ra, origin.dec],
            crpix: add(centre, p),
            cd: [[a[0], b[0]], [a[1], b[1]]].map(|r| mul(r, 1. / 3600.)),
            arcsec_per_pixel: cross(a, b).abs().sqrt(),
            parity: if cross(a, b) > 0. { 1 } else { -1 },
            sip,
        })
    }
}

/// Solve both coordinates together. Normalize before forming the normal
/// equations, pivot each column, discard ill-conditioned configurations.
pub(super) fn fit(points: impl Iterator<Item = (P, P)>, half: P, quadratic: bool) -> Option<Plate> {
    let n = if quadratic { 6 } else { 3 };
    let mut m = [[0.; 8]; 6];
    for ([x, y], [east, north]) in points {
        let (x, y) = (x / half[0], y / half[1]);
        let row = [1., x, y, x * x, x * y, y * y, east, north];
        for i in 0..n {
            for j in 0..8 {
                m[i][j] += row[i] * row[j];
            }
        }
    }
    let count = m[0][0];
    for i in 0..n {
        let j = (i..n).max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs()))?;
        m.swap(i, j);
        let pivot = m[i][i];
        if pivot.abs() <= count * 1e-6 {
            return None;
        }
        for v in &mut m[i] {
            *v /= pivot;
        }
        let row = m[i];
        for (k, r) in m.iter_mut().take(n).enumerate() {
            if k != i {
                let v = r[i];
                for (col, b) in r.iter_mut().zip(row) {
                    *col -= b * v;
                }
            }
        }
    }
    let [x, y] = half;
    let scales = [1., x, y, x * x, x * y, y * y];
    let mut out = Plate::default();
    for i in 0..n {
        out.0[i] = mul([m[i][6], m[i][7]], 1. / scales[i]);
    }
    out.plausible(half).then_some(out)
}

/// Counterclockwise polygon, without the repeated starting point.
pub(crate) fn footprint(mut p: Vec<P>) -> Vec<P> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let mut hull = vec![];
    for _ in 0..2 {
        let base = hull.len();
        for &v in &p {
            while hull.len() >= base + 2 {
                let n = hull.len();
                let (a, b) = (hull[n - 2], hull[n - 1]);
                if cross(sub(b, a), sub(v, a)) > 0. {
                    break;
                }
                hull.pop();
            }
            hull.push(v);
        }
        hull.pop();
        p.reverse();
    }
    hull
}

/// Fraction of detector area inside the fitted centroids.
pub(crate) fn coverage(p: Vec<P>, half: P) -> f64 {
    let hull = footprint(p);
    hull.iter().zip(hull.iter().cycle().skip(1)).map(|(&a, &b)| cross(a, b)).sum::<f64>().abs()
        / (8. * half[0] * half[1])
}
