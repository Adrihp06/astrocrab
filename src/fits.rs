//! Where a FITS image looks at, and when. Only its header is read, never the pixels.
use crate::geo::Position;
use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom};

const BLOCK: usize = 2880;
/// Headers and extensions beyond this are not from an image of the sky.
const MAX_BLOCKS: usize = 2000;
const MAX_EXTENSIONS: usize = 200;

type Header = HashMap<String, String>;

#[derive(Debug, Clone)]
pub struct Image {
    pub width: f64,
    pub height: f64,
    /// Middle of the exposure
    pub date: Option<DateTime<Utc>>,
    sky: Sky,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub centre: Position,
    pub width_pixels: f64,
    pub height_pixels: f64,
    pub arcsec_per_pixel: f64,
    /// Circle that holds the whole image
    pub radius_arcsec: f64,
    pub date: Option<String>,
}

/// From pixels to the sky: tangent projection, with SIP or TPV distortion.
#[derive(Debug, Clone)]
struct Sky {
    centre: Position,
    pixel: [f64; 2],
    matrix: [[f64; 2]; 2],
    /// Coefficients (power of u, power of v, value) of each axis
    sip: [Vec<(i32, i32, f64)>; 2],
    tpv: Option<[[f64; 17]; 2]>,
}

fn header(r: &mut impl Read) -> Result<Option<Header>, String> {
    let mut h = Header::new();
    let mut block = [0u8; BLOCK];
    for n in 0..MAX_BLOCKS {
        if let Err(e) = r.read_exact(&mut block) {
            return if n == 0 { Ok(None) } else { Err(format!("cut header: {e}")) };
        }
        for card in block.as_chunks::<80>().0 {
            if card.iter().any(|b| !b.is_ascii()) {
                return Err("the header is not text".into());
            }
            let card: String = card.iter().map(|b| *b as char).collect();
            let key = card[..8].trim_end();
            if key == "END" {
                return Ok(Some(h));
            }
            if let Some(v) = card[8..].strip_prefix("= ") {
                h.entry(key.to_string()).or_insert_with(|| value(v));
            }
        }
    }
    Err("the header never ends".into())
}

/// Text without its quotes, or whatever comes before the comment.
fn value(v: &str) -> String {
    let v = v.trim_start();
    match v.strip_prefix('\'') {
        Some(text) => {
            let mut out = String::new();
            let mut c = text.chars().peekable();
            while let Some(x) = c.next() {
                if x == '\'' && c.next_if_eq(&'\'').is_none() {
                    break;
                }
                out.push(x);
            }
            out.trim_end().to_string()
        }
        None => v.split('/').next().unwrap_or("").trim().to_string(),
    }
}

fn number(h: &Header, key: &str) -> Result<Option<f64>, String> {
    match h.get(key).map(String::as_str) {
        None | Some("") => Ok(None),
        // Old Fortran programs write exponents with a D.
        Some(v) => match v.replace(['D', 'd'], "E").parse::<f64>() {
            Ok(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(format!("{key} is not a number: {v:?}")),
        },
    }
}

fn data_bytes(h: &Header) -> Result<u64, String> {
    let n = |k: &str| Ok::<_, String>(number(h, k)?.unwrap_or(0.0).abs() as u64);
    let axes = n("NAXIS")?;
    if axes == 0 {
        return Ok(0);
    }
    let mut size = 1u64;
    for i in 1..=axes.min(999) {
        size = size.checked_mul(n(&format!("NAXIS{i}"))?).ok_or("impossible size")?;
    }
    let total = size.checked_add(n("PCOUNT")?).and_then(|s| s.checked_mul(n("BITPIX").ok()? / 8));
    total.and_then(|t| t.checked_next_multiple_of(BLOCK as u64)).ok_or_else(|| "impossible size".into())
}

/// The first image of the file that knows its place in the sky.
pub fn read(r: &mut (impl Read + Seek)) -> Result<Image, String> {
    find(r, |r, n| {
        let n = i64::try_from(n).map_err(std::io::Error::other)?;
        r.seek(SeekFrom::Current(n)).map(|_| ())
    })
}

/// The same for `.fits.gz`. It has to go through the pixels only if the position is in an extension.
fn read_gzip(r: impl Read) -> Result<Image, String> {
    find(&mut flate2::read::MultiGzDecoder::new(r), |r, n| {
        std::io::copy(&mut r.take(n), &mut std::io::sink()).map(|_| ())
    })
}

fn find<R: Read>(r: &mut R, skip: impl Fn(&mut R, u64) -> std::io::Result<()>) -> Result<Image, String> {
    let first = header(r)?.ok_or("empty file")?;
    if first.get("SIMPLE").map(String::as_str) != Some("T") {
        return Err("not a FITS file".into());
    }
    let mut h = first.clone();
    for _ in 0..MAX_EXTENSIONS {
        if h.contains_key("CTYPE1") && h.contains_key("CRVAL1") {
            // Extensions leave what is common to all of them in the first header.
            for (k, v) in &first {
                if !k.starts_with("NAXIS") {
                    h.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            return image(&h);
        }
        skip(r, data_bytes(&h)?).map_err(|e| e.to_string())?;
        match header(r)? {
            Some(x) => h = x,
            None => break,
        }
    }
    Err("the image does not say where it points (no WCS); solve it first, for instance with Astrometry.net".into())
}

pub fn open(path: &str) -> Result<Image, String> {
    let because = |e: String| format!("{path}: {e}");
    let mut f = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| because(e.to_string()))?);
    let gzip = f.fill_buf().map_err(|e| because(e.to_string()))?.starts_with(&[0x1f, 0x8b]);
    if gzip { read_gzip(f) } else { read(&mut f) }.map_err(because)
}

fn image(h: &Header) -> Result<Image, String> {
    // Compressed images keep their real size apart.
    let size = |i: u8| match number(h, &format!("ZNAXIS{i}"))?
        .map_or_else(|| number(h, &format!("NAXIS{i}")), |x| Ok(Some(x)))?
    {
        Some(x) if x >= 1.0 => Ok(x),
        _ => Err("the image has no size".to_string()),
    };
    Ok(Image { width: size(1)?, height: size(2)?, date: date(h)?, sky: Sky::new(h)? })
}

fn date(h: &Header) -> Result<Option<DateTime<Utc>>, String> {
    let mjd = |days: f64| DateTime::from_timestamp_millis(((days - 40587.0) * 86_400_000.0).round() as i64);
    let half = TimeDelta::milliseconds(
        (number(h, "EXPTIME")?.or(number(h, "EXPOSURE")?).unwrap_or(0.0).clamp(0.0, 86_400.0) * 500.0) as i64,
    );
    for key in ["MJD-OBS", "OBSMJD"] {
        if let Some(t) = number(h, key)?.filter(|d| *d > 0.0).and_then(mjd) {
            return Ok(Some(t + half));
        }
    }
    let Some(text) = h.get("DATE-OBS") else { return Ok(None) };
    let text = text.trim_end_matches('Z');
    let time = |t: &str| NaiveTime::parse_from_str(t, "%H:%M:%S%.f").ok();
    let (day, hour) = match text.split_once('T') {
        Some((d, t)) => (d, time(t)),
        None => (text, ["TIME-OBS", "UT", "UTC-OBS"].iter().find_map(|k| time(h.get(*k)?))),
    };
    // A day without its hour is no use: an asteroid crosses many arcminutes.
    Ok(NaiveDate::parse_from_str(day, "%Y-%m-%d").ok().zip(hour).map(|(d, t)| d.and_time(t).and_utc() + half))
}

impl Sky {
    fn new(h: &Header) -> Result<Self, String> {
        let text = |k: &str| h.get(k).map(String::as_str).unwrap_or("");
        let n = |k: &str| number(h, k);
        let need = |k: &str| n(k)?.ok_or_else(|| format!("missing {k}"));
        let types = [text("CTYPE1"), text("CTYPE2")];
        let swapped = types[0].starts_with("DEC-");
        let (ra, dec) = if swapped { (types[1], types[0]) } else { (types[0], types[1]) };
        let kind = ra.strip_prefix("RA---").filter(|k| dec.strip_prefix("DEC--") == Some(*k));
        let Some(kind @ ("TAN" | "TAN-SIP" | "TPV")) = kind else {
            return Err(format!("projection {:?} is not supported (only TAN, TAN-SIP and TPV)", types[0]));
        };
        let frame = h.get("RADESYS").or(h.get("RADECSYS")).map_or("", |s| s.trim());
        let year = n("EQUINOX")?.or(n("EPOCH")?).unwrap_or(2000.0);
        if !matches!(frame, "" | "ICRS" | "FK5") || (frame != "ICRS" && year != 2000.0) {
            return Err(format!("coordinates in {frame} {year} are not supported (only ICRS and J2000)"));
        }
        if n("LONPOLE")?.is_some_and(|p| (p - 180.0).abs() > 1e-6) {
            return Err("rotated pole (LONPOLE) is not supported".into());
        }
        let mut matrix = [[0.0; 2]; 2];
        let cd = (1..=2).any(|i| (1..=2).any(|j| h.contains_key(&format!("CD{i}_{j}"))));
        let pc = |i: usize, j: usize| Ok::<_, String>(n(&format!("PC{i}_{j}"))?.or(n(&format!("PC00{i}00{j}"))?));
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
                return Err("a turned image with swapped axes is not supported".into());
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
            return Err("the scale of the image is zero".into());
        }
        let mut sip = [vec![], vec![]];
        for (axis, name) in ["A", "B"].iter().enumerate() {
            let order = n(&format!("{name}_ORDER"))?.unwrap_or(0.0);
            if !(0.0..=9.0).contains(&order) {
                return Err("impossible SIP order".into());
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
                    return Err("TPV distortion above fourth order is not supported".into());
                }
            }
            if swapped {
                return Err("TPV with swapped axes is not supported".into());
            }
            tpv = Some(all);
        }
        let (mut centre, pixel) = ([need("CRVAL1")?, need("CRVAL2")?], [need("CRPIX1")?, need("CRPIX2")?]);
        if swapped {
            centre.swap(0, 1);
            matrix.swap(0, 1);
        }
        Ok(Self { centre: Position::new(centre[0].rem_euclid(360.0), centre[1])?, pixel, matrix, sip, tpv })
    }

    fn at(&self, x: f64, y: f64) -> Position {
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
        // Back from the tangent plane.
        let (e, n) = (e.to_radians(), n.to_radians());
        let (s0, c0) = self.centre.dec.to_radians().sin_cos();
        let down = c0 - n * s0;
        Position {
            ra: (self.centre.ra + e.atan2(down).to_degrees()).rem_euclid(360.0),
            dec: (s0 + n * c0).atan2(e.hypot(down)).to_degrees(),
        }
    }
}

impl Image {
    /// Position of a pixel. As in FITS and DS9, the centre of the first one is (1, 1).
    pub fn at(&self, x: f64, y: f64) -> Result<Position, String> {
        let inside = |v: f64, size: f64| (0.5..=size + 0.5).contains(&v);
        if inside(x, self.width) && inside(y, self.height) {
            Ok(self.sky.at(x, y))
        } else {
            Err(format!("pixel {x},{y} is outside the image ({} x {})", self.width, self.height))
        }
    }

    pub fn summary(&self) -> Summary {
        let (x, y) = ((self.width + 1.0) / 2.0, (self.height + 1.0) / 2.0);
        let centre = self.sky.at(x, y);
        let corners =
            [(0.5, 0.5), (0.5, self.height + 0.5), (self.width + 0.5, 0.5), (self.width + 0.5, self.height + 0.5)];
        let radius = corners.iter().map(|(x, y)| centre.separation(&self.sky.at(*x, *y))).fold(0.0, f64::max);
        Summary {
            centre,
            width_pixels: self.width,
            height_pixels: self.height,
            arcsec_per_pixel: (centre.separation(&self.sky.at(x + 1.0, y)) * 1e4).round() / 1e4,
            radius_arcsec: (radius * 10.0).round() / 10.0,
            date: self.date.map(|d| d.to_rfc3339()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/samples/{name}.fits", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }
    fn changed(name: &str, from: &str, to: &str) -> Result<Image, String> {
        assert_eq!(from.len(), to.len());
        let text = String::from_utf8(sample(name)).unwrap();
        assert!(text.contains(from), "{from}");
        read(&mut Cursor::new(text.replace(from, to)))
    }

    /// The expected values come from Astropy 7 (`all_pix2world`). In "cdelt", the first axis is the declination.
    #[test]
    fn pixels_land_where_astropy_says() {
        for (name, size, points) in [
            (
                "ztf",
                (3072.0, 3080.0),
                [
                    (1.0, 1.0, 188.128775602, 2.714633540),
                    (3072.0, 3080.0, 187.259445586, 1.853516444),
                    (100.25, 777.5, 188.099659658, 2.496495337),
                ],
            ),
            (
                "ps1",
                (6240.0, 6243.0),
                [
                    (1.0, 1.0, 187.616373158, 1.983219469),
                    (6240.0, 6243.0, 187.182683354, 2.416483183),
                    (100.25, 777.5, 187.609464146, 2.037140212),
                ],
            ),
            (
                "sdss",
                (2048.0, 1489.0),
                [
                    (1.0, 1.0, 231.779754218, 48.505607736),
                    (2048.0, 1489.0, 232.186410107, 48.576184789),
                    (100.25, 777.5, 231.890024887, 48.460112956),
                ],
            ),
            (
                "sip",
                (2000.0, 1500.0),
                [
                    (1.0, 1.0, 0.348135462, -72.379323637),
                    (2000.0, 1500.0, 359.634983718, -72.208378672),
                    (100.25, 777.5, 0.315503529, -72.293908486),
                ],
            ),
            (
                "cdelt",
                (2000.0, 1500.0),
                [
                    (1.0, 1.0, 10.0, 45.0),
                    (2000.0, 1500.0, 9.787268158, 45.199701732),
                    (100.25, 777.5, 9.890167426, 45.009872364),
                ],
            ),
        ] {
            let i = read(&mut Cursor::new(sample(name))).unwrap();
            assert_eq!((i.width, i.height), size, "{name}");
            for (x, y, ra, dec) in points {
                let off = i.at(x, y).unwrap().separation(&Position { ra, dec });
                assert!(off < 0.001, "{name} {x},{y}: {off}\" away");
            }
        }
    }

    #[test]
    fn compressed_files_say_the_same() {
        use std::io::Write;
        for name in ["ztf", "ps1"] {
            let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            z.write_all(&sample(name)).unwrap();
            let z = z.finish().unwrap();
            let plain = read(&mut Cursor::new(sample(name))).unwrap();
            assert_eq!(read_gzip(&z[..]).unwrap().at(9.0, 9.0), plain.at(9.0, 9.0));
            assert!(read_gzip(&z[..z.len() / 2]).is_err());
        }
    }

    #[test]
    fn the_date_is_the_middle_of_the_exposure() {
        let date = |n: &str| read(&mut Cursor::new(sample(n))).unwrap().date.map(|d| d.to_rfc3339());
        assert_eq!(date("sip").unwrap(), "2024-05-06T01:02:33.500+00:00");
        assert!(date("ztf").unwrap().starts_with("2022-11-06T13:13:5"));
        assert_eq!((date("sdss"), date("cdelt")), (None, None), "a day without its hour is not a date");
    }

    #[test]
    fn what_it_does_not_understand_is_refused() {
        assert!(changed("ps1", "RA---TAN", "RA---ZPN").is_err());
        assert!(changed("sip", "RA---TAN-SIP", "GLON-TAN-SIP").is_err());
        assert!(changed("ztf", "'ICRS    '", "'FK4     '").is_err());
        assert!(changed("sip", "SIMPLE", "SIMPLO").is_err());
        assert!(read(&mut Cursor::new(&sample("sip")[..2000])).is_err());
        assert!(read(&mut Cursor::new(b"")).is_err());
        let i = read(&mut Cursor::new(sample("sip"))).unwrap();
        assert!(i.at(2001.0, 10.0).is_err() && i.at(f64::NAN, 10.0).is_err());
        let s = i.summary();
        assert!((s.arcsec_per_pixel - 0.396).abs() < 0.002 && (s.radius_arcsec - 495.0).abs() < 5.0, "{s:?}");
    }
}
