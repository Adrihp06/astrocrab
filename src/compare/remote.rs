//! The reference from a public survey: the survey and band closest to the science image, a square that covers its
//! footprint as far as one request allows, and a plain account of what part of the image that is.
use super::frame::{Built, Frame, Load};
use crate::cutout::survey::{self, Reference, SURVEYS, Survey};
use crate::geo::Position;
use crate::net::Net;
use crate::trace;
use serde_json::{Value, json};

pub struct Fetched {
    pub frame: Frame,
    pub survey: &'static Survey,
    pub band: &'static str,
    pub band_assumed: bool,
    /// Side of the square that was asked for, arcseconds, and whether the footprint of the science image needed more
    pub side_arcsec: f64,
    pub footprint_arcsec: f64,
    pub capped: bool,
    pub centre: Position,
    pub corners: [Position; 4],
}

pub enum Failure {
    /// The survey answered and has no data here
    NoCoverage(String),
    /// The survey or the network did not give an answer
    NoAnswer(String),
    Other(String),
}

/// Side, in arcseconds, of the north-up square that holds the science image, and its centre.
fn footprint(sci: &Frame) -> (Position, f64) {
    let (cx, cy) = ((sci.w as f64 + 1.0) / 2.0, (sci.h as f64 + 1.0) / 2.0);
    let c = sci.sky.to_sky(cx, cy);
    let centre = Position { ra: c.0, dec: c.1 };
    let mut extent: f64 = 0.0;
    let (w, h) = (sci.w as f64, sci.h as f64);
    for (x, y) in [
        (0.5, 0.5),
        (w + 0.5, 0.5),
        (0.5, h + 0.5),
        (w + 0.5, h + 0.5),
        (0.5, cy),
        (w + 0.5, cy),
        (cx, 0.5),
        (cx, h + 0.5),
    ] {
        let (ra, dec) = sci.sky.to_sky(x, y);
        let p = Position { ra, dec };
        let (sep, pa) = (centre.separation(&p), centre.direction(&p).to_radians());
        extent = extent.max((sep * pa.sin()).abs()).max((sep * pa.cos()).abs());
    }
    (centre, 2.0 * extent)
}

pub fn fetch(sci: &Frame, key: &str, band: Option<&str>, load: &Load, verbose: bool) -> Result<Fetched, Failure> {
    if verbose {
        trace::tell_live();
    }
    let surveys: Vec<&'static Survey> = if key.eq_ignore_ascii_case("auto") {
        SURVEYS.iter().collect()
    } else {
        match SURVEYS.iter().find(|s| s.is_called(key)) {
            Some(s) => vec![s],
            None => {
                let names: Vec<String> = SURVEYS.iter().map(|s| s.name.to_string()).collect();
                return Err(Failure::Other(format!("--survey {key:?} is none of: auto, {}", names.join(", "))));
            }
        }
    };
    let (centre, footprint_arcsec) = footprint(sci);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::Other(e.to_string()))?;
    let net = Net::new().map_err(Failure::Other)?;
    let ask = async |url| net.get(url, crate::engine::MAX_BYTES, 40, true).await;
    let (mut failed, mut blank) = (vec![], vec![]);
    for s in surveys {
        let (name, assumed) = match band {
            Some(b) => match s.bands().iter().find(|x| x.0.eq_ignore_ascii_case(b)) {
                Some(x) => (x.0, false),
                None => {
                    blank.push(format!("{} has no band {b}", s.name));
                    continue;
                }
            },
            None => match sci.wave {
                Some(w) => (
                    s.bands()
                        .iter()
                        .min_by(|a, b| (a.1 - w).abs().total_cmp(&(b.1 - w).abs()))
                        .map(|b| b.0)
                        .unwrap_or("r"),
                    false,
                ),
                None => (s.bands().iter().find(|b| b.0 == "r").map_or(s.bands()[0].0, |b| b.0), true),
            },
        };
        // The native pixel is never coarsened: a larger footprint is cut to what one request gives.
        let largest = survey::largest_side(s);
        let side = (footprint_arcsec + 6.0 * s.pixel()).min(largest);
        let work = survey::reference(&ask, s, name, centre, side);
        let answer = runtime.block_on(trace::follow("compare", work)).0;
        match answer {
            Ok(Reference::Shot(shot)) => {
                let sk = shot.sky.clone();
                let pix = shot.side;
                let corner = |x: f64, y: f64| {
                    let (ra, dec) = sk.to_sky(x, y);
                    Position { ra, dec }
                };
                let corners = [
                    corner(0.5, 0.5),
                    corner(pix as f64 + 0.5, 0.5),
                    corner(pix as f64 + 0.5, pix as f64 + 0.5),
                    corner(0.5, pix as f64 + 0.5),
                ];
                let wave = s.bands().iter().find(|b| b.0 == name).map(|b| b.1);
                let built = Built {
                    role: "reference",
                    name: format!("{} band {}", s.name, name),
                    sha256: None,
                    part: None,
                    plane: None,
                    w: pix,
                    h: pix,
                    px: shot.pixels.clone(),
                    sky: sk,
                    header: None,
                    filter: Some(name.to_string()),
                    wave,
                    date: None,
                    date_key: None,
                    exposure_s: None,
                    unit: if s.zeros_are_gaps() { Some("nanomaggy".into()) } else { None },
                    gain: None,
                    saturation: None,
                    zero: None,
                    notes: vec![format!(
                        "{} observed {}: a stack of many exposures, with no single date",
                        s.name, s.years
                    )],
                    credit: Some(s.credit.to_string()),
                };
                let frame = super::frame::build(built, load).map_err(Failure::Other)?;
                return Ok(Fetched {
                    frame,
                    survey: s,
                    band: name,
                    band_assumed: assumed,
                    side_arcsec: side,
                    footprint_arcsec,
                    capped: footprint_arcsec + 6.0 * s.pixel() > largest + 1e-9,
                    centre,
                    corners,
                });
            }
            Ok(Reference::Blank) => blank.push(format!("{} has no data in band {name} here", s.name)),
            Ok(Reference::Never) => blank.push(format!("{} has no tiles here", s.name)),
            Err(e) => failed.push(format!("{}: {}", s.name, crate::model::clean(e.message()))),
        }
    }
    if !failed.is_empty() {
        let mut all = failed;
        all.extend(blank);
        return Err(Failure::NoAnswer(all.join("; ")));
    }
    Err(Failure::NoCoverage(blank.join("; ")))
}

impl Fetched {
    pub fn json(&self) -> Value {
        json!({
            "survey": self.survey.name, "band": self.band, "band_assumed": self.band_assumed, "years": self.survey.years,
            "credit": self.survey.credit, "pixel_arcsec": self.survey.pixel(),
            "requested_side_arcsec": self.side_arcsec, "footprint_side_arcsec": self.footprint_arcsec,
            "footprint_cut_to_one_request": self.capped,
            "centre": {"ra": self.centre.ra, "dec": self.centre.dec},
            "tile_corners": self.corners.iter().map(|c| json!({"ra": c.ra, "dec": c.dec})).collect::<Vec<_>>(),
        })
    }
}
