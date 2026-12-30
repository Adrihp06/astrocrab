//! Positions, separations and proper motion. Angles in degrees unless stated.
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use std::collections::HashMap;

/// Cartesian candidate filter on the unit sphere. Check the actual separation before accepting any pair.
pub(crate) struct SkyGrid {
    width: f64,
    cells: HashMap<[i64; 3], Vec<usize>>,
}

impl SkyGrid {
    pub fn new(radius: f64) -> Self {
        let angle = (radius / 3600.).to_radians().min(std::f64::consts::PI);
        Self { width: 2. * (angle / 2.).sin() + 1e-14, cells: HashMap::new() }
    }

    fn key(&self, p: Position) -> [i64; 3] {
        let (s, c) = p.ra.to_radians().sin_cos();
        let (z, r) = p.dec.to_radians().sin_cos();
        [c * r, s * r, z].map(|v| (v / self.width).floor() as i64)
    }

    pub fn add(&mut self, p: Position, i: usize) {
        self.cells.entry(self.key(p)).or_default().push(i);
    }

    pub fn nearby(&self, p: Position) -> impl Iterator<Item = usize> + '_ {
        let [a, b, c] = self.key(p);
        (a - 1..=a + 1).flat_map(move |x| {
            (b - 1..=b + 1).flat_map(move |y| {
                (c - 1..=c + 1).flat_map(move |z| self.cells.get(&[x, y, z]).into_iter().flatten().copied())
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Position {
    pub ra: f64,
    pub dec: f64,
}

/// Three-character IAU observatory code. Close asteroids look displaced from one place to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observatory([u8; 3]);

impl Observatory {
    pub const EARTH_CENTRE: Self = Self(*b"500");
    pub fn code(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("500")
    }
}

impl std::str::FromStr for Observatory {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_uppercase().as_bytes() {
            [a, b, c] if [a, b, c].iter().all(|x| x.is_ascii_alphanumeric()) => Ok(Self([*a, *b, *c])),
            _ => Err(format!("not an IAU observatory code: {s:?}")),
        }
    }
}

impl Position {
    pub fn new(ra: f64, dec: f64) -> Result<Self, String> {
        if !ra.is_finite() || !dec.is_finite() {
            return Err("coordinate is not a number".into());
        }
        if !(0.0..=360.0).contains(&ra) || !(-90.0..=90.0).contains(&dec) {
            return Err(format!("coordinate out of range: {ra} {dec}"));
        }
        Ok(Self { ra: ra % 360.0, dec })
    }

    /// Decimal degrees, or sexagesimal (RA in hours: 12:29:06.7 or 12h29m06.7s).
    pub fn parse(ra: &str, dec: &str) -> Result<Self, String> {
        let r = if is_sexagesimal(ra) { sexagesimal(ra)? * 15.0 } else { number(ra)? };
        let d = if is_sexagesimal(dec) { sexagesimal(dec)? } else { number(dec)? };
        Self::new(r, d)
    }

    /// Separation in arcseconds (haversine, stable at small distances).
    pub fn separation(&self, other: &Self) -> f64 {
        let (d1, d2) = (self.dec.to_radians(), other.dec.to_radians());
        let sd = ((d2 - d1) / 2.0).sin();
        let sr = ((other.ra - self.ra).to_radians() / 2.0).sin();
        let h = (sd * sd + d1.cos() * d2.cos() * sr * sr).clamp(0.0, 1.0);
        (2.0 * h.sqrt().asin()).to_degrees() * 3600.0
    }

    /// Direction towards another position, in degrees from north to east.
    pub fn direction(&self, other: &Self) -> f64 {
        let (d1, d2) = (self.dec.to_radians(), other.dec.to_radians());
        let (s, c) = (other.ra - self.ra).to_radians().sin_cos();
        (s * d2.cos()).atan2(d1.cos() * d2.sin() - d1.sin() * d2.cos() * c).to_degrees()
    }

    /// Applies proper motion (mas/yr; the RA term already includes cos dec).
    /// Works on the tangent plane, so it also holds next to the poles.
    pub fn moved(&self, pmra: f64, pmdec: f64, years: f64) -> Self {
        let mas = (1.0_f64 / 3_600_000.0).to_radians();
        let (x, y) = (pmra * years * mas, pmdec * years * mas);
        let (sa, ca) = self.ra.to_radians().sin_cos();
        let (sd, cd) = self.dec.to_radians().sin_cos();
        let v = [cd * ca - x * sa - y * sd * ca, cd * sa + x * ca - y * sd * sa, sd + y * cd];
        Self { ra: v[1].atan2(v[0]).to_degrees().rem_euclid(360.0), dec: v[2].atan2(v[0].hypot(v[1])).to_degrees() }
    }
}

/// Catalogue astrometry. The east component includes cos(dec). The catalogue
/// position is immutable so reading a saved report never applies the shift twice.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Motion {
    pub reference: Position,
    pub ref_epoch: f64,
    pub pmra: f64,
    pub pmdec: f64,
}

impl Motion {
    pub fn from_columns(
        reference: Position,
        epoch: Option<f64>,
        east: Option<f64>,
        north: Option<f64>,
    ) -> Result<Option<Self>, String> {
        if east.is_none() && north.is_none() {
            return Ok(None);
        }
        let (Some(ref_epoch), Some(pmra), Some(pmdec)) = (epoch, east, north) else {
            return Err("proper motion needs ref_epoch (Julian year), pmra and pmdec (mas/yr) together".into());
        };
        if !(1500.0..=2500.0).contains(&ref_epoch) || !pmra.is_finite() || !pmdec.is_finite() || pmra.hypot(pmdec) > 1e6
        {
            return Err("invalid reference epoch or proper motion in mas/yr".into());
        }
        Ok(Some(Self { reference, ref_epoch, pmra, pmdec }))
    }

    pub fn at(self, year: f64) -> Position {
        self.reference.moved(self.pmra, self.pmdec, year - self.ref_epoch)
    }
}

/// Julian epoch from the UTC image time. There is no precision time-scale
/// conversion or parallax model in this positional correction.
pub fn julian_epoch(t: DateTime<Utc>) -> f64 {
    2000. + (julian_date(t) - 2451545.) / 365.25
}

fn number(s: &str) -> Result<f64, String> {
    s.trim().parse().map_err(|_| format!("not a number: {s:?}"))
}

fn is_sexagesimal(s: &str) -> bool {
    s.trim().contains([':', ' ', 'h', 'd', '°'])
}

/// Value in the leading unit (hours or degrees).
pub fn sexagesimal(s: &str) -> Result<f64, String> {
    let clean = s.trim().replace(['h', 'd', 'm', 's', '°', '\'', '"', ':'], " ");
    let negative = clean.starts_with('-');
    let parts: Vec<f64> =
        clean.trim_start_matches(['+', '-']).split_whitespace().map(number).collect::<Result<_, _>>()?;
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|p| !p.is_finite() || *p < 0.0) {
        return Err(format!("invalid sexagesimal coordinate: {s:?}"));
    }
    if parts.iter().skip(1).any(|p| *p >= 60.0) {
        return Err(format!("minutes or seconds out of range: {s:?}"));
    }
    let v = parts.iter().rev().fold(0.0, |a, p| a / 60.0 + p);
    Ok(if negative { -v } else { v })
}

/// Angle such as `30s`, `10m` or `1.5d`, in arcseconds. A bare number means arcseconds.
pub fn parse_angle(s: &str) -> Result<f64, String> {
    let t = s.trim();
    let (n, k) = match t.chars().last() {
        Some('s') => (&t[..t.len() - 1], 1.0),
        Some('m') => (&t[..t.len() - 1], 60.0),
        Some('d') => (&t[..t.len() - 1], 3600.0),
        _ => (t, 1.0),
    };
    let v = number(n)? * k;
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(format!("invalid angle: {s:?}")) }
}

pub fn decimal_year(t: DateTime<Utc>) -> f64 {
    let start = |y| {
        NaiveDate::from_ymd_opt(y, 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).map_or(0, |d| d.and_utc().timestamp())
    };
    let (a, b) = (start(t.year()), start(t.year() + 1));
    f64::from(t.year()) + (t.timestamp() - a) as f64 / (b - a) as f64
}

pub fn julian_date(t: DateTime<Utc>) -> f64 {
    t.timestamp_millis() as f64 / 86_400_000.0 + 2_440_587.5
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(ra: f64, dec: f64) -> Position {
        Position::new(ra, dec).unwrap()
    }

    #[test]
    fn separation_across_ra_zero_and_the_pole() {
        assert!((p(359.9999, 0.0).separation(&p(0.0001, 0.0)) - 0.72).abs() < 1e-6);
        assert!((p(0.0, 89.9999).separation(&p(180.0, 89.9999)) - 0.72).abs() < 1e-6);
        assert!((p(10.0, 60.0).separation(&p(10.001, 60.0)) - 1.8).abs() < 1e-3);
    }

    #[test]
    fn directions_go_from_north_to_east() {
        for (other, angle) in [(p(10.0, 1.0), 0.0), (p(11.0, 0.0), 90.0), (p(9.0, 0.0), -90.0)] {
            assert!((p(10.0, 0.0).direction(&other) - angle).abs() < 1e-9);
        }
    }

    #[test]
    fn sexagesimal_keeps_the_sign_at_zero_degrees() {
        let a = Position::parse("12:29:06.6997", "+02:03:08.598").unwrap();
        assert!(a.separation(&p(187.277915, 2.052388)) < 0.05);
        assert!((Position::parse("0", "-00:30:00").unwrap().dec + 0.5).abs() < 1e-12);
        for (r, d) in [("12:61:00", "0"), ("NaN", "0"), ("361", "0"), ("0", "91")] {
            assert!(Position::parse(r, d).is_err());
        }
    }

    #[test]
    fn barnards_star_moves() {
        // Gaia DR3 (2016.0) back to J2000, against the Hipparcos/SIMBAD position.
        let j2000 = p(269.448_502_5, 4.739_420_1).moved(-801.551, 10362.394, -16.0);
        assert!(j2000.separation(&p(269.452_077, 4.693_364)) < 0.3, "{j2000:?}");
        let q = p(0.0, 90.0 - 0.5 / 3600.0).moved(0.0, 1000.0, 1.0);
        assert!((q.ra - 180.0).abs() < 1e-3 && (q.dec - (90.0 - 0.5 / 3600.0)).abs() < 1e-7);
    }

    #[test]
    fn observatory_codes() {
        assert_eq!("z84".parse::<Observatory>().unwrap().code(), "Z84");
        assert!(["95", "9500", "9&0", ""].iter().all(|x| x.parse::<Observatory>().is_err()));
    }

    #[test]
    fn dates_and_angles() {
        assert_eq!(julian_date("2023-02-25T00:00:00Z".parse().unwrap()), 2_460_000.5);
        assert!((decimal_year("2024-07-02T00:00:00Z".parse().unwrap()) - 2024.5).abs() < 1e-3);
        assert_eq!((parse_angle("10m"), parse_angle("30"), parse_angle("1.5d")), (Ok(600.0), Ok(30.0), Ok(5400.0)));
        assert!(parse_angle("-3m").is_err() && parse_angle("m").is_err());
    }
}
