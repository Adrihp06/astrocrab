//! The same piece of sky, from a public survey. What each service answers today is told in docs/cutout.md.
use crate::geo::Position;
use crate::model::Error;
use crate::net::{Answer, check_status};
use crate::trace;
use crabfits::Sky;
use reqwest::Url;

#[derive(Debug, PartialEq)]
pub struct Survey {
    pub name: &'static str,
    /// Name and wavelength in nanometres
    bands: &'static [(&'static str, f64)],
    pub years: &'static str,
    pub credit: &'static str,
    /// Size of its pixels, in arcseconds
    pixel: f64,
    service: Service,
}

#[derive(Debug, PartialEq)]
enum Service {
    /// The viewer of the Legacy Surveys, and the layer. Pixels without data are zeros
    Viewer(&'static str),
    /// hips2fits of the CDS, and the start of the name of the survey there. Pixels without data are NaN
    Hips(&'static str),
}

const VIEWER: &str = "https://www.legacysurvey.org/viewer";
const HIPS: &str = "https://alasky.cds.unistra.fr/hips-image-services/hips2fits";
/// Pixels a side that are asked for, at most: 5 MB.
const LARGEST: f64 = 1150.0;

/// The deepest one first.
pub const SURVEYS: &[Survey] = &[
    Survey {
        name: "Legacy Surveys DR10",
        bands: &[("g", 473.0), ("r", 642.0), ("i", 784.0), ("z", 926.0)],
        years: "2013-2021",
        credit: "Legacy Surveys / D. Lang (Perimeter Institute)",
        pixel: 0.262,
        service: Service::Viewer("ls-dr10"),
    },
    Survey {
        name: "Pan-STARRS DR1",
        bands: &[("g", 481.0), ("r", 617.0), ("i", 752.0), ("z", 866.0), ("y", 962.0)],
        years: "2009-2014",
        credit: "PS1 Science Consortium / STScI / CDS",
        pixel: 0.25,
        service: Service::Hips("CDS/P/PanSTARRS/DR1/"),
    },
    Survey {
        name: "DECaPS DR2",
        bands: &[("g", 473.0), ("r", 642.0), ("i", 784.0), ("z", 926.0)],
        years: "2016-2019",
        credit: "DECaPS / Legacy Surveys / D. Lang (Perimeter Institute)",
        pixel: 0.262,
        service: Service::Viewer("decaps2"),
    },
];

/// Wavelength of a filter, in nanometres, from what a header says: `ZTF_r`, `r.00000`, `Bessell V`...
pub fn wavelength(filter: &str) -> Option<f64> {
    filter.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).find_map(|word| {
        Some(match word {
            "u" | "up" => 360.0,
            "b" | "blue" => 445.0,
            "g" | "gp" | "zg" | "green" => 480.0,
            "oiii" => 501.0,
            "v" => 551.0,
            "r" | "rp" | "rc" | "zr" | "red" => 640.0,
            "ha" | "halpha" | "alpha" => 656.0,
            "i" | "ip" | "ic" | "zi" => 770.0,
            "z" | "zs" | "zp" => 900.0,
            "y" => 980.0,
            _ => return None,
        })
    })
}

/// Pixels of a survey, NaN where there is no data. North is up.
#[derive(Debug)]
pub struct Shot {
    pub(crate) header: crabfits::Header,
    pub survey: &'static Survey,
    pub band: &'static str,
    pub side: usize,
    pub pixels: Vec<f32>,
    pub sky: Sky,
    /// Whether it has data at the position itself, and not only around it
    pub at_the_place: bool,
}

#[derive(Debug)]
enum Piece {
    Shot(Box<Shot>),
    /// The survey has nothing here in this band
    Blank,
    /// Nor in any other
    Never,
}

/// What asking one survey, in one band, for a square of sky gave.
#[derive(Debug)]
pub enum Reference {
    Shot(Box<Shot>),
    /// The survey answered and has no data in that band here
    Blank,
    /// The survey answered and has no tiles here in any band
    Never,
}

impl Survey {
    /// Native size of the pixels, in arcseconds.
    pub fn pixel(&self) -> f64 {
        self.pixel
    }

    /// Bands and their wavelengths in nanometres.
    pub fn bands(&self) -> &'static [(&'static str, f64)] {
        self.bands
    }

    /// Does the survey's name or short name match what the user typed (`legacy`, `panstarrs`, `ps1`, `decaps`...)?
    pub fn is_called(&self, key: &str) -> bool {
        let key: String = key.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let name: String = self.name.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        !key.is_empty() && (name.starts_with(&key) || (key == "ps1" && name.starts_with("panstarrs")))
    }

    /// Where the pixels of an answer have no data, or a hint of what the service is.
    pub fn zeros_are_gaps(&self) -> bool {
        matches!(self.service, Service::Viewer(_))
    }
}

/// One survey in one band, a square `size` arcseconds wide around a position at the native size of its pixels. It is
/// never asked for a coarser pixel: a side that does not fit is the caller's to reduce (see `largest_side`).
pub async fn reference(
    ask: &impl AsyncFn(Url) -> Result<Answer, Error>,
    s: &'static Survey,
    band: &'static str,
    pos: Position,
    size: f64,
) -> Result<Reference, Error> {
    if size > largest_side(s) + 1e-9 {
        return Err(contract(format!("a square of {size:.1} arcseconds does not fit at the native pixel size")));
    }
    Ok(match piece(ask, s, band, pos, size).await? {
        Piece::Shot(s) => Reference::Shot(s),
        Piece::Blank => Reference::Blank,
        Piece::Never => Reference::Never,
    })
}

/// The widest square, in arcseconds, that one request gives at the native size of the pixels.
pub fn largest_side(s: &Survey) -> f64 {
    s.pixel * (LARGEST - 10.0)
}

/// What came out of asking the surveys in order.
#[derive(Debug, Default)]
pub struct Answers {
    pub shot: Option<Shot>,
    /// Those that could not be asked, and why
    pub failed: Vec<(&'static str, Error)>,
}

fn contract(m: impl Into<String>) -> Error {
    Error::Contract(m.into())
}

/// Asks one survey after another, each one in the band closest to that of the image, until one has the place. Then,
/// the other bands of those that have nothing in that one.
pub async fn look(ask: &impl AsyncFn(Url) -> Result<Answer, Error>, pos: Position, size: f64, wave: f64) -> Answers {
    let mut out = Answers::default();
    let mut other_bands = vec![];
    for s in SURVEYS {
        let mut bands = s.bands.to_vec();
        bands.sort_by(|a, b| (a.1 - wave).abs().total_cmp(&(b.1 - wave).abs()));
        match piece(ask, s, bands[0].0, pos, size).await {
            Ok(p) => {
                if !matches!(p, Piece::Never) && matches!(s.service, Service::Viewer(_)) {
                    other_bands.extend(bands[1..].iter().map(|b| (s, b.0)));
                }
                if out.keep(p) {
                    return out;
                }
            }
            Err(e) => out.failed.push((s.name, e)),
        }
    }

    for (s, band) in other_bands {
        if out.failed.iter().any(|f| f.0 == s.name) {
            continue;
        }
        match piece(ask, s, band, pos, size).await {
            Ok(p) => {
                if out.keep(p) {
                    break;
                }
            }
            Err(e) => out.failed.push((s.name, e)),
        }
    }
    out
}

impl Answers {
    /// True if there is nothing better to look for.
    fn keep(&mut self, p: Piece) -> bool {
        let Piece::Shot(s) = p else { return false };
        let done = s.at_the_place;
        if done || self.shot.is_none() {
            self.shot = Some(*s);
        }
        done
    }
}

/// The only door out for a position: numbers formatted here and nothing else.
fn address(s: &Survey, band: &str, pos: Position, side: usize, pixel: f64) -> Result<Url, Error> {
    let fov = format!("{:.8}", pixel * side as f64 / 3600.0);
    let (ra, dec, side) = (format!("{:.6}", pos.ra), format!("{:.6}", pos.dec), side.to_string());
    let r = match s.service {
        Service::Viewer(layer) => {
            let scale = format!("{pixel:.4}");
            Url::parse_with_params(
                &format!("{VIEWER}/fits-cutout"),
                [("ra", &*ra), ("dec", &dec), ("layer", layer), ("pixscale", &scale), ("size", &side), ("bands", band)],
            )
        }
        Service::Hips(start) => {
            let hips = format!("{start}{band}");
            Url::parse_with_params(
                HIPS,
                [
                    ("hips", &*hips),
                    ("ra", &ra),
                    ("dec", &dec),
                    ("width", &side),
                    ("height", &side),
                    ("fov", &fov),
                    ("projection", "TAN"),
                    ("format", "fits"),
                ],
            )
        }
    };
    r.map_err(|e| contract(e.to_string()))
}

/// Apply the same position, scale and filter checks to a locally retained response.
pub(crate) fn retained(
    body: &[u8],
    s: &'static Survey,
    band: &'static str,
    pos: Position,
    size: f64,
) -> Result<Shot, Error> {
    if !size.is_finite() || size <= 0. || size > largest_side(s) {
        return Err(contract("invalid stored field size"));
    }
    let pixel = s.pixel.max(size / (LARGEST - 10.0));
    read(body, s, band, pos, (size / pixel).ceil() as usize + 6, pixel)
}

async fn piece(
    ask: &impl AsyncFn(Url) -> Result<Answer, Error>,
    s: &'static Survey,
    band: &'static str,
    pos: Position,
    size: f64,
) -> Result<Piece, Error> {
    let pixel = s.pixel.max(size / (LARGEST - 10.0));
    // A little more than the panel, so that its border is not taken for one of the survey.
    let side = (size / pixel).ceil() as usize + 6;
    let answer = ask(address(s, band, pos, side, pixel)?).await?;
    if let (500, Service::Viewer(layer)) = (answer.status.as_u16(), &s.service) {
        // It fails like this too where it has nothing. Its list of tiles tells one thing from the other.
        return if tiles(ask, layer, pos).await? == 0 { Ok(Piece::Never) } else { Err(failure(&answer)) };
    }
    check_status(&answer)?;
    let page = answer.page;
    let shot = read(&answer.body, s, band, pos, side, pixel).inspect_err(|e| trace::spoiled(page, e))?;
    Ok(if shot.pixels.iter().all(|p| p.is_nan()) { Piece::Blank } else { Piece::Shot(Box::new(shot)) })
}

fn failure(a: &Answer) -> Error {
    check_status(a).err().unwrap_or_else(|| contract("unexpected answer"))
}

/// How many tiles of the sky a layer has at a position.
async fn tiles(ask: &impl AsyncFn(Url) -> Result<Answer, Error>, layer: &str, pos: Position) -> Result<usize, Error> {
    let half = 0.003;
    // Next to a pole every right ascension is close.
    let wide = (half / pos.dec.to_radians().cos().max(1e-6)).min(179.0);
    let n = |v: f64| format!("{v:.6}");
    let url = Url::parse_with_params(
        &format!("{VIEWER}/bricks/"),
        [
            ("ralo", &*n((pos.ra - wide).rem_euclid(360.0))),
            ("rahi", &n((pos.ra + wide).rem_euclid(360.0))),
            ("declo", &n((pos.dec - half).max(-90.0))),
            ("dechi", &n((pos.dec + half).min(90.0))),
            ("layer", layer),
        ],
    );
    let answer = ask(url.map_err(|e| contract(e.to_string()))?).await?;
    check_status(&answer)?;
    let list = serde_json::from_slice::<serde_json::Value>(&answer.body).ok();
    let n = list.and_then(|v| v["polys"].as_array().map(Vec::len));
    n.ok_or_else(|| {
        let e = contract(format!("{}: its list of tiles cannot be read", answer.host));
        trace::spoiled(answer.page, &e);
        e
    })
}

/// Reads the answer, and refuses it if it is not the piece of sky that was asked for.
fn read(
    body: &[u8],
    survey: &'static Survey,
    band: &'static str,
    pos: Position,
    side: usize,
    pixel: f64,
) -> Result<Shot, Error> {
    let wrong = |e: crabfits::Error| contract(format!("not the image that was asked for: {e}"));
    let f = crabfits::Fits::new(body.to_vec()).map_err(wrong)?.threads(1);
    let image = f.image(0).map_err(wrong)?;
    if image.shape() != [side, side] {
        return Err(contract(format!("an image of {:?} pixels, and not of {side} x {side}", image.shape())));
    }
    let h = &f.parts()[0].header;
    let identified = match survey.service {
        Service::Viewer(layer) => {
            h.text("BANDS").as_deref() == Some(band)
                && h.text("VERSION").as_deref() == Some(if layer == "ls-dr10" { "DR10" } else { "2" })
        }
        Service::Hips(start) => {
            let from = format!("From HiPS {start}{band} ");
            h.cards().any(|c| c.key == "HISTORY" && c.rest.trim_start().starts_with(&from))
        }
    };
    if !identified {
        return Err(contract("unexpected survey or band"));
    }
    let sky = f.sky(0).map_err(wrong)?;
    let at = |x: f64, y: f64| {
        let (ra, dec) = sky.to_sky(x, y);
        Position { ra, dec }
    };
    let (x, y) = sky.to_pixel(pos.ra, pos.dec).ok_or_else(|| contract("an image of another place"))?;
    let middle = (side as f64 + 1.0) / 2.0;
    let scale = super::panel::finest(&sky, x, y);
    let largest = at(x, y).separation(&at(x + 10.0, y)).max(at(x, y).separation(&at(x, y + 10.0))) / 10.0;
    if (x - middle).abs().max((y - middle).abs()) > 1.0
        || !(0.99..=1.01).contains(&(scale / pixel))
        || !(0.99..=1.01).contains(&(largest / pixel))
    {
        return Err(contract("an image of another place or scale"));
    }
    let mut pixels: Vec<f32> = image.read().map_err(wrong)?;
    for p in &mut pixels {
        if !p.is_finite() || (*p == 0.0 && matches!(survey.service, Service::Viewer(_))) {
            *p = f32::NAN;
        }
    }
    if let Some(first) = pixels.iter().find(|p| p.is_finite())
        && pixels.iter().all(|p| p.is_nan() || p == first)
    {
        return Err(contract("the survey image has only one value"));
    }
    let (x, y) = (x.round() as usize - 1, y.round() as usize - 1);
    let at_the_place = (y - 1..=y + 1).all(|y| pixels[y * side + x - 1..=y * side + x + 1].iter().all(|p| !p.is_nan()));
    Ok(Shot { header: h.clone(), survey, band, side, pixels, sky, at_the_place })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    const LEGACY: &[u8] = include_bytes!("../../tests/samples/legacy_cutout.fits");
    const BLANK: &[u8] = include_bytes!("../../tests/samples/ps1_blank.fits");
    const HERE: Position = Position { ra: 150.1, dec: 2.2 };

    fn answer(status: StatusCode, body: &[u8]) -> Answer {
        Answer { status, body: body.to_vec(), host: "recording".into(), page: None }
    }

    #[tokio::test]
    async fn only_the_requested_place_and_band() {
        let ask = async |url: Url| {
            assert_eq!(
                url.query().unwrap(),
                "ra=150.100000&dec=2.200000&layer=ls-dr10&pixscale=0.2620&size=26&bands=r"
            );
            Ok(answer(StatusCode::OK, LEGACY))
        };
        let a = look(&ask, HERE, 5.0, wavelength("ZTF_r").unwrap()).await;
        assert!(a.failed.is_empty() && a.shot.unwrap().at_the_place);
        let read_it = |body: &[u8], band, pos| read(body, &SURVEYS[0], band, pos, 26, 0.262);
        assert!(read_it(LEGACY, "g", HERE).is_err());
        assert!(read_it(LEGACY, "r", Position { ra: 151.0, ..HERE }).is_err());
        assert!(read_it(&LEGACY[..4000], "r", HERE).is_err());
        let mut gap = LEGACY.to_vec();
        gap[2880 + 4 * 12 * 26..2880 + 4 * 14 * 26].fill(0);
        let shot = read_it(&gap, "r", HERE).unwrap();
        assert!(!shot.at_the_place && shot.pixels[0].is_finite());
    }

    #[tokio::test]
    async fn a_server_error_alone_never_means_no_coverage() {
        let pos = Position { ra: 150.0, dec: -40.0 };
        for tiles in [r#"{"polys": []}"#, "<html>", r#"{"polys":[{}]}"#] {
            let ask = async |url: Url| {
                Ok(match url.path() {
                    "/viewer/fits-cutout" => {
                        answer(StatusCode::INTERNAL_SERVER_ERROR, include_bytes!("../../tests/samples/legacy_500.html"))
                    }
                    "/viewer/bricks/" => answer(StatusCode::OK, tiles.as_bytes()),
                    "/hips-image-services/hips2fits" => answer(StatusCode::OK, BLANK),
                    _ => panic!("{url}"),
                })
            };
            let a = look(&ask, pos, 5.0, 640.0).await;
            assert!(a.shot.is_none());
            assert_eq!(a.failed.len(), if tiles.contains("[]") { 0 } else { 2 }, "{a:?}");
        }
    }
}
