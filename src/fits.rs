//! Where a FITS image looks at, and when. Only its headers are read, never the pixels.
use crate::geo::Position;
use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc};
use crabfits::{Fits, Header, ReadAt, Sky};
use serde::Serialize;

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

pub fn open(path: &str) -> Result<Image, String> {
    crabfits::open(path).map_err(|e| e.to_string()).and_then(|f| image(&f)).map_err(|e| format!("{path}: {e}"))
}

/// The first image of the file that knows its place in the sky.
fn image<S: ReadAt>(f: &Fits<S>) -> Result<Image, String> {
    let parts = f.parts();
    let Some(i) = parts.iter().position(|p| p.header.has("CTYPE1") && p.header.has("CRVAL1")) else {
        return Err("the image does not say where it points (no WCS); solve it first, for instance with \
                    Astrometry.net"
            .into());
    };
    // Compressed images keep their real size apart.
    let size = |n: u8| -> Result<f64, String> {
        let h = &parts[i].header;
        let own =
            h.int(&format!("ZNAXIS{n}")).and_then(|z| if z.is_some() { Ok(z) } else { h.int(&format!("NAXIS{n}")) });
        match own.map_err(|e| e.to_string())? {
            Some(x) if x >= 1 => Ok(x as f64),
            _ => Err("the image has no size".into()),
        }
    };
    let date = date(&parts[i].header.with(&parts[0].header)).map_err(|e| e.to_string())?;
    Ok(Image { width: size(1)?, height: size(2)?, date, sky: f.sky(i).map_err(|e| e.to_string())? })
}

fn date(h: &Header) -> crabfits::Result<Option<DateTime<Utc>>> {
    let mjd = |days: f64| DateTime::from_timestamp_millis(((days - 40587.0) * 86_400_000.0).round() as i64);
    let half = TimeDelta::milliseconds(
        (h.float("EXPTIME")?.or(h.float("EXPOSURE")?).unwrap_or(0.0).clamp(0.0, 86_400.0) * 500.0) as i64,
    );
    for key in ["MJD-OBS", "OBSMJD"] {
        if let Some(t) = h.float(key)?.filter(|d| *d > 0.0).and_then(mjd) {
            return Ok(Some(t + half));
        }
    }
    let Some(text) = h.text("DATE-OBS") else { return Ok(None) };
    let text = text.trim_end_matches('Z');
    let time = |t: &str| NaiveTime::parse_from_str(t, "%H:%M:%S%.f").ok();
    let (day, hour) = match text.split_once('T') {
        Some((d, t)) => (d, time(t)),
        None => (text, ["TIME-OBS", "UT", "UTC-OBS"].iter().find_map(|k| time(&h.text(k)?))),
    };
    // A day without its hour is no use: an asteroid crosses many arcminutes.
    Ok(NaiveDate::parse_from_str(day, "%Y-%m-%d").ok().zip(hour).map(|(d, t)| d.and_time(t).and_utc() + half))
}

impl Image {
    /// Position of a pixel. As in FITS and DS9, the centre of the first one is (1, 1).
    pub fn at(&self, x: f64, y: f64) -> Result<Position, String> {
        let inside = |v: f64, size: f64| (0.5..=size + 0.5).contains(&v);
        if inside(x, self.width) && inside(y, self.height) {
            Ok(self.place(x, y))
        } else {
            Err(format!("pixel {x},{y} is outside the image ({} x {})", self.width, self.height))
        }
    }

    fn place(&self, x: f64, y: f64) -> Position {
        let (ra, dec) = self.sky.to_sky(x, y);
        Position { ra, dec }
    }

    pub fn summary(&self) -> Summary {
        let (x, y) = ((self.width + 1.0) / 2.0, (self.height + 1.0) / 2.0);
        let centre = self.place(x, y);
        let corners =
            [(0.5, 0.5), (0.5, self.height + 0.5), (self.width + 0.5, 0.5), (self.width + 0.5, self.height + 0.5)];
        let radius = corners.iter().map(|(x, y)| centre.separation(&self.place(*x, *y))).fold(0.0, f64::max);
        Summary {
            centre,
            width_pixels: self.width,
            height_pixels: self.height,
            arcsec_per_pixel: (centre.separation(&self.place(x + 1.0, y)) * 1e4).round() / 1e4,
            radius_arcsec: (radius * 10.0).round() / 10.0,
            date: self.date.map(|d| d.to_rfc3339()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> String {
        format!("{}/crabfits/tests/samples/{name}_sky.fits", env!("CARGO_MANIFEST_DIR"))
    }

    /// The positions themselves are tested in the library.
    #[test]
    fn an_image_says_its_place_and_size() {
        let i = open(&sample("ztf")).unwrap();
        assert_eq!((i.width, i.height), (3072.0, 3080.0));
        let off = i.at(100.25, 777.5).unwrap().separation(&Position { ra: 188.099659658, dec: 2.496495337 });
        assert!(off < 0.001, "{off}");
        // This one is compressed.
        let i = open(&sample("ps1")).unwrap();
        assert_eq!((i.width, i.height), (6240.0, 6243.0));
        let i = open(&sample("sip")).unwrap();
        assert!(i.at(2001.0, 10.0).is_err() && i.at(f64::NAN, 10.0).is_err());
        let s = i.summary();
        assert!((s.arcsec_per_pixel - 0.396).abs() < 0.002 && (s.radius_arcsec - 495.0).abs() < 5.0, "{s:?}");
    }

    #[test]
    fn the_date_is_the_middle_of_the_exposure() {
        let date = |n: &str| open(&sample(n)).unwrap().date.map(|d| d.to_rfc3339());
        assert_eq!(date("sip").unwrap(), "2024-05-06T01:02:33.500+00:00");
        assert!(date("ztf").unwrap().starts_with("2022-11-06T13:13:5"));
        assert_eq!((date("sdss"), date("cdelt")), (None, None), "a day without its hour is not a date");
    }

    #[test]
    fn a_file_without_a_place_is_refused() {
        assert!(open(&sample("ztf").replace("ztf_sky", "tables")).unwrap_err().contains("where it points"));
        assert!(open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap_err().contains("not a FITS"));
    }
}
