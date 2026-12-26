//! What is known: ephemerides that the user gives (minor bodies, artificial satellites) and the Solar System services.
//! A track is only ever compared with data that really cover its epochs and its observer, and an identity needs two
//! epochs that agree. The words are kept apart: a measurement is not a match, and a missing match is not a discovery.
use super::frames::parse_date;
use crate::geo::{Observatory, Position};
use crate::model::{Status, clean};
use chrono::DateTime;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

// ---------------------------------------------------------------------------------------------------------------------
// Where the observer is

#[derive(Debug, Clone, PartialEq)]
pub enum Observer {
    Geocentre,
    /// IAU / MPC observatory code, space telescopes included (C51 is WISE)
    Mpc(String),
    Geodetic {
        lat: f64,
        lon: f64,
        height_m: f64,
    },
    /// A telescope in space that no code or position was given for
    Space(String),
    Unknown,
}

/// Telescopes that are not on the ground. Their position is not a place on Earth, and none is assumed.
const SPACE: [&str; 17] = [
    "WISE", "NEOWISE", "HST", "HUBBLE", "JWST", "TESS", "KEPLER", "K2", "SPITZER", "EUCLID", "GAIA", "CHEOPS", "SWIFT",
    "GALEX", "SPHEREX", "SOHO", "STEREO",
];

impl Observer {
    pub fn describe(&self) -> String {
        match self {
            Self::Geocentre => "the centre of the Earth".into(),
            Self::Mpc(c) => format!("observatory code {c}"),
            Self::Geodetic { lat, lon, height_m } => {
                format!("the ground at latitude {lat}, longitude {lon}, {height_m} m")
            }
            Self::Space(n) => format!("a telescope in space ({n}), with no position given"),
            Self::Unknown => "not known".into(),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Geocentre => json!({"kind": "geocentre"}),
            Self::Mpc(c) => json!({"kind": "mpc_code", "code": c}),
            Self::Geodetic { lat, lon, height_m } => {
                json!({"kind": "geodetic", "lat": lat, "lon": lon, "height_m": height_m})
            }
            Self::Space(n) => json!({"kind": "space_without_position", "telescope": n}),
            Self::Unknown => json!({"kind": "unknown"}),
        }
    }

    /// `geocentre`, `mpc:C51` or `geodetic:LAT,LON,HEIGHT_M` (degrees, east positive, metres above the WGS84 ellipsoid).
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let low = s.to_lowercase();
        if matches!(low.as_str(), "geocentre" | "geocenter" | "geocentric") {
            return Ok(Self::Geocentre);
        }
        if matches!(low.as_str(), "unknown" | "not stated") {
            return Ok(Self::Unknown);
        }
        if let Some(c) = low.strip_prefix("mpc:") {
            let o: Observatory = c.trim().parse()?;
            return Ok(Self::from_code(o.code()));
        }
        if let Some(g) = low.strip_prefix("geodetic:") {
            let v: Vec<f64> = g
                .split(',')
                .map(|x| x.trim().parse::<f64>().map_err(|_| format!("{x:?} is not a number")))
                .collect::<Result<_, _>>()?;
            if let [lat, lon, h] = v[..]
                && (-90.0..=90.0).contains(&lat)
                && (-180.0..=360.0).contains(&lon)
                && h.is_finite()
                && (-1000.0..=100_000.0).contains(&h)
            {
                return Ok(Self::Geodetic { lat, lon: if lon > 180.0 { lon - 360.0 } else { lon }, height_m: h });
            }
            return Err("expected geodetic:LATITUDE,LONGITUDE,HEIGHT_M with the latitude from -90 to 90, the longitude east positive, and metres".into());
        }
        Err(format!("{s:?} is not an observer: use geocentre, mpc:CODE, geodetic:LAT,LON,HEIGHT_M or unknown"))
    }

    pub fn from_code(code: &str) -> Self {
        if code == "500" { Self::Geocentre } else { Self::Mpc(code.to_uppercase()) }
    }

    /// The observer of the image, from the options and then the header. The header is not trusted to say "space".
    pub fn of_image(
        option_code: Option<Observatory>,
        site: Option<&str>,
        h: &crabfits::Header,
    ) -> Result<(Self, String), String> {
        if let Some(c) = option_code {
            return Ok((Self::from_code(c.code()), "option --observatory".into()));
        }
        if let Some(s) = site {
            return Ok((Self::parse(&format!("geodetic:{s}"))?, "option --site".into()));
        }
        for key in ["OBSCODE", "MPCCODE"] {
            if let Some(c) = h.text(key).and_then(|t| t.trim().parse::<Observatory>().ok()) {
                return Ok((Self::from_code(c.code()), format!("header {key}")));
            }
        }
        if let (Ok(Some(lat)), Ok(Some(lon)), Ok(Some(height_m))) =
            (h.float("OBSGEO-B"), h.float("OBSGEO-L"), h.float("OBSGEO-H"))
            && (-90.0..=90.0).contains(&lat)
        {
            return Ok((
                Self::Geodetic { lat, lon: if lon > 180.0 { lon - 360.0 } else { lon }, height_m },
                "header OBSGEO-B/L/H".into(),
            ));
        }
        let name = ["TELESCOP", "OBSERVAT"].iter().find_map(|k| h.text(k)).map(|t| clean(&t)).unwrap_or_default();
        let upper = name.to_uppercase();
        if SPACE.iter().any(|s| upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == *s)) {
            return Ok((Self::Space(name), "header TELESCOP".into()));
        }
        Ok((Self::Unknown, "the file does not say".into()))
    }

    /// Whether two observers are the same place. `None` when it cannot be told from what is known.
    pub fn same_place(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Geocentre, Self::Geocentre) => Some(true),
            (Self::Mpc(a), Self::Mpc(b)) => Some(a == b),
            (Self::Geodetic { lat: a, lon: b, height_m: c }, Self::Geodetic { lat: d, lon: e, height_m: f }) => {
                let metres = ((a - d).abs() * 111_000.0).hypot((b - e).abs() * 111_000.0 * a.to_radians().cos());
                Some(metres < 100.0 && (c - f).abs() < 100.0)
            }
            (Self::Geocentre, Self::Mpc(_)) | (Self::Mpc(_), Self::Geocentre) => Some(false),
            (Self::Geocentre, Self::Geodetic { .. }) | (Self::Geodetic { .. }, Self::Geocentre) => Some(false),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Ephemerides given by the user

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    MinorBody,
    ArtificialSatellite,
}

impl Class {
    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
            "minor_body" | "asteroid" | "comet" | "minor_planet" => Some(Self::MinorBody),
            "artificial_satellite" | "satellite" => Some(Self::ArtificialSatellite),
            _ => None,
        }
    }
    /// The most that two samples may be apart for the path between them to be taken as a straight line.
    fn largest_gap_s(self) -> f64 {
        match self {
            Self::MinorBody => 6.0 * 3600.0,
            Self::ArtificialSatellite => 60.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Body {
    pub name: String,
    pub class: Class,
    /// Time in milliseconds since 1970, and the direction
    pub samples: Vec<(i64, [f64; 3])>,
    pub sigma_arcsec: Option<f64>,
}

#[derive(Debug)]
pub struct Ephemeris {
    pub file: String,
    pub observer: Observer,
    pub source: Option<String>,
    pub bodies: Vec<Body>,
    pub rows: usize,
}

fn unit(ra: f64, dec: f64) -> [f64; 3] {
    let (a, d) = (ra.to_radians(), dec.to_radians());
    [d.cos() * a.cos(), d.cos() * a.sin(), d.sin()]
}

fn radec(v: [f64; 3]) -> (f64, f64) {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    ((v[1].atan2(v[0]).to_degrees()).rem_euclid(360.0), (v[2] / n).asin().to_degrees())
}

impl Body {
    /// Direction at a time, if two samples that are close enough surround it. Never extrapolated.
    pub fn at(&self, ms: i64) -> Result<(f64, f64), String> {
        let (first, last) = (self.samples.first().map(|s| s.0), self.samples.last().map(|s| s.0));
        let (Some(first), Some(last)) = (first, last) else { return Err("no samples".into()) };
        if ms < first || ms > last {
            return Err("outside the times that the ephemeris covers".into());
        }
        let k = self.samples.partition_point(|s| s.0 <= ms).clamp(1, self.samples.len() - 1);
        let (a, b) = (&self.samples[k - 1], &self.samples[k.max(1)]);
        let gap = (b.0 - a.0) as f64 / 1000.0;
        if gap > self.class.largest_gap_s() {
            return Err(format!(
                "its samples are {gap:.0} s apart there, more than the {:.0} s up to which a straight path is used",
                self.class.largest_gap_s()
            ));
        }
        let w = if b.0 == a.0 { 0.0 } else { (ms - a.0) as f64 / (b.0 - a.0) as f64 };
        Ok(radec([0, 1, 2].map(|i| a.1[i] + w * (b.1[i] - a.1[i]))))
    }
}

impl Ephemeris {
    /// A CSV with the columns `name,utc,ra_deg,dec_deg` and optionally `kind` and `sigma_arcsec`. Lines that begin with `#`
    /// can say `# observer: geocentre | mpc:CODE | geodetic:LAT,LON,HEIGHT_M`, `# kind: minor_body | artificial_satellite`
    /// (for rows without a kind column) and `# source: ...` (how it was made).
    pub fn read(path: &Path) -> Result<Self, String> {
        let shown = clean(&path.display().to_string());
        let text = std::fs::read_to_string(path).map_err(|e| format!("--ephemeris {shown}: {e}"))?;
        let (mut observer, mut default_kind, mut source) = (Observer::Unknown, None, None);
        for l in text.lines().filter(|l| l.trim_start().starts_with('#')) {
            let l = l.trim_start().trim_start_matches('#').trim();
            if let Some((k, v)) = l.split_once(':') {
                match k.trim().to_lowercase().as_str() {
                    "observer" => {
                        observer = Observer::parse(v).map_err(|e| format!("--ephemeris {shown}: observer: {e}"))?
                    }
                    "kind" => {
                        default_kind = Some(Class::parse(v).ok_or_else(|| {
                            format!(
                                "--ephemeris {shown}: kind {:?} is not minor_body or artificial_satellite",
                                v.trim()
                            )
                        })?)
                    }
                    "source" => source = Some(clean(v)),
                    _ => {}
                }
            }
        }
        let mut r = csv::ReaderBuilder::new().comment(Some(b'#')).trim(csv::Trim::All).from_reader(text.as_bytes());
        let head = r.headers().map_err(|e| format!("--ephemeris {shown}: {e}"))?.clone();
        let col = |n: &str| head.iter().position(|h| h.eq_ignore_ascii_case(n));
        let need = |n: &str| col(n).ok_or(format!("--ephemeris {shown}: no column named {n}"));
        let (name, utc, ra, dec) = (need("name")?, need("utc")?, need("ra_deg")?, need("dec_deg")?);
        let (kind, sigma) = (col("kind"), col("sigma_arcsec"));
        let mut map: BTreeMap<(String, Class), Body> = BTreeMap::new();
        let mut rows = 0;
        for (n, row) in r.records().enumerate() {
            let at = |m: String| format!("--ephemeris {shown}: row {}: {m}", n + 1);
            let row = row.map_err(|e| at(e.to_string()))?;
            let t = parse_date(&row[utc]).map_err(&at)?;
            let num = |c: usize, what: &str| {
                row[c]
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| at(format!("{what} {:?} is not a number", &row[c])))
            };
            let (a, d) = (num(ra, "ra_deg")?, num(dec, "dec_deg")?);
            if !(0.0..=360.0).contains(&a) || !(-90.0..=90.0).contains(&d) {
                return Err(at(format!("position {a} {d} is out of range")));
            }
            let class = match kind.and_then(|k| row.get(k)).filter(|s| !s.is_empty()) {
                Some(k) => Class::parse(k)
                    .ok_or_else(|| at(format!("kind {k:?} is not minor_body or artificial_satellite")))?,
                None => default_kind.ok_or_else(|| at("no kind: add a kind column or a `# kind:` line".into()))?,
            };
            let s = match sigma.and_then(|k| row.get(k)).filter(|s| !s.is_empty()) {
                Some(s) => Some(
                    s.parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .ok_or_else(|| at(format!("sigma_arcsec {s:?} is not a number")))?,
                ),
                None => None,
            };
            let b = map.entry((clean(&row[name]), class)).or_insert_with(|| Body {
                name: clean(&row[name]),
                class,
                samples: vec![],
                sigma_arcsec: None,
            });
            b.samples.push((t.timestamp_millis(), unit(a, d)));
            b.sigma_arcsec = match (b.sigma_arcsec, s) {
                (Some(a), Some(c)) => Some(a.max(c)),
                (a, c) => a.or(c),
            };
            rows += 1;
        }
        if rows == 0 {
            return Err(format!("--ephemeris {shown}: no rows"));
        }
        let mut bodies: Vec<Body> = map.into_values().collect();
        for b in &mut bodies {
            b.samples.sort_by_key(|s| s.0);
            if b.samples.windows(2).any(|w| w[0].0 == w[1].0) {
                return Err(format!("--ephemeris {shown}: {} has two rows at the same time", b.name));
            }
        }
        Ok(Self { file: shown, observer, source, bodies, rows })
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison

/// What a track gives to be compared: where it was seen, and when.
pub struct Seen {
    pub frame: usize,
    pub ms: i64,
    pub ra: f64,
    pub dec: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Epoch {
    /// Number of the exposure, from 1
    pub frame: usize,
    pub utc: String,
    pub residual_arcsec: Option<f64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Two or more epochs agree, and none that was covered disagrees
    Agrees,
    /// Only one epoch agrees: a coincidence, not an identification
    OneEpoch,
    /// The data cover the epochs and do not agree
    Disagrees,
    NotEvaluable,
}

#[derive(Debug, Clone, Serialize)]
pub struct Contrast {
    /// Where the data come from: a file name, or a service
    pub from: String,
    pub name: String,
    pub class: Option<Class>,
    pub verdict: Verdict,
    pub why: String,
    pub epochs: Vec<Epoch>,
    /// Whether the data were made for the very place the image was taken from (stated on both sides). Without it a
    /// positional agreement is only a compatibility
    pub observer_confirmed: bool,
    /// What the file says about where its data come from (`# source:`), copied as written
    pub source_note: Option<String>,
}

pub struct Rule {
    /// Arcseconds
    pub tolerance: f64,
    /// Velocity of the track, arcseconds per second, east and north, and its sigma per component
    pub v: (f64, f64),
    pub sigma_v: f64,
}

/// Compares one track with every body of one ephemeris. Only the bodies that come near at some epoch, or that cannot be
/// evaluated, are listed.
pub fn against_file(e: &Ephemeris, seen: &[Seen], image_observer: &Observer, rule: &Rule) -> (Vec<Contrast>, usize) {
    let mut out = vec![];
    let same = e.observer.same_place(image_observer);
    for b in &e.bodies {
        let mut epochs = vec![];
        let mut positions: Vec<(i64, (f64, f64))> = vec![];
        let (mut covered, mut within) = (0usize, 0usize);
        let mut why_not = None;
        for s in seen {
            let utc = DateTime::from_timestamp_millis(s.ms)
                .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                .unwrap_or_default();
            match b.at(s.ms) {
                Ok(p) => {
                    covered += 1;
                    let r = crate::geo::Position { ra: p.0, dec: p.1 }.separation(&Position { ra: s.ra, dec: s.dec });
                    if r <= rule.tolerance + b.sigma_arcsec.unwrap_or(0.0) {
                        within += 1;
                    }
                    positions.push((s.ms, p));
                    epochs.push(Epoch { frame: s.frame + 1, utc, residual_arcsec: Some(r), note: None });
                }
                Err(w) => {
                    why_not.get_or_insert(w.clone());
                    epochs.push(Epoch { frame: s.frame + 1, utc, residual_arcsec: None, note: Some(w) });
                }
            }
        }
        let near_somewhere = epochs.iter().any(|x| x.residual_arcsec.is_some_and(|r| r <= 20.0 * rule.tolerance));
        let mut c = Contrast {
            from: e.file.clone(),
            name: b.name.clone(),
            class: Some(b.class),
            verdict: Verdict::NotEvaluable,
            why: String::new(),
            epochs,
            observer_confirmed: same == Some(true),
            source_note: e.source.clone(),
        };
        if b.class == Class::ArtificialSatellite && same != Some(true) {
            // The direction of a satellite changes by degrees from one place on Earth to another.
            if covered == 0 && !why_not.as_deref().is_some_and(|w| w.contains("samples are")) {
                continue;
            }
            c.why = match same {
                Some(false) => format!(
                    "the ephemeris is for {} and the image for {}: the direction of a satellite depends on where it is seen from",
                    e.observer.describe(),
                    image_observer.describe()
                ),
                _ => format!(
                    "the observer of the ephemeris ({}) or of the image ({}) is not known well enough to compare a satellite",
                    e.observer.describe(),
                    image_observer.describe()
                ),
            };
            out.push(c);
            continue;
        }
        if covered < 2 {
            if covered == 0 && !seen.is_empty() && why_not.is_none() {
                continue;
            }
            // A body that is simply not there at those times is not listed; one whose samples are too far apart is
            let sparse = why_not.as_deref().is_some_and(|w| w.contains("samples are"));
            if !near_somewhere && covered == 0 && !sparse {
                continue;
            }
            c.why = format!(
                "the ephemeris covers {covered} of the {} epochs of the track: two are needed ({})",
                seen.len(),
                why_not.unwrap_or_default()
            );
            out.push(c);
            continue;
        }
        if within == 0 && !near_somewhere {
            // Nothing to say about something that is nowhere near: counted, not listed.
            continue;
        }
        // Velocity of the body between the first and last covered epochs
        let (first, last) = (&positions[0], &positions[positions.len() - 1]);
        let span = (last.0 - first.0) as f64 / 1000.0;
        let dv = if span > 0.0 {
            let plane = super::geometry::Plane::around(&[first.1, last.1]);
            plane
                .and_then(|pl| Some((pl.project(first.1.0, first.1.1)?, pl.project(last.1.0, last.1.1)?)))
                .map(|(a, z)| (((z.0 - a.0) / span - rule.v.0), ((z.1 - a.1) / span - rule.v.1)))
        } else {
            None
        };
        let allowed = (3.0 * rule.sigma_v * 2f64.sqrt())
            .max(2.0 * (rule.tolerance + b.sigma_arcsec.unwrap_or(0.0)) / span.max(1.0));
        let fast = dv.is_none_or(|d| d.0.hypot(d.1) <= allowed);
        if within == covered && fast {
            c.verdict = Verdict::Agrees;
            let worst = c.epochs.iter().filter_map(|e| e.residual_arcsec).fold(0.0, f64::max);
            c.why = format!(
                "{covered} of {covered} covered epochs within {:.1} arcsec (largest separation {worst:.2} arcsec), and the velocity agrees",
                rule.tolerance
            );
            if same != Some(true) {
                c.why += &format!(
                    "; the observer of the ephemeris ({}) is not confirmed to be the image's ({}): for a body this near it can change a position by seconds of arc",
                    e.observer.describe(),
                    image_observer.describe()
                );
            }
        } else if within == 1 {
            c.verdict = Verdict::OneEpoch;
            c.why = format!(
                "only 1 of {covered} covered epochs is within {:.1} arcsec: a coincidence, not an identification",
                rule.tolerance
            );
        } else if within >= 2 || (within == covered && !fast) {
            c.verdict = Verdict::Disagrees;
            c.why = if within == covered {
                format!(
                    "the positions are within {:.1} arcsec but the velocity differs by {:.3} arcsec/s (allowed {allowed:.3})",
                    rule.tolerance,
                    dv.map_or(0.0, |d| d.0.hypot(d.1))
                )
            } else {
                format!(
                    "{within} of {covered} covered epochs are within {:.1} arcsec: the path does not follow the track",
                    rule.tolerance
                )
            };
        } else {
            c.verdict = Verdict::Disagrees;
            c.why = format!("none of {covered} covered epochs is within {:.1} arcsec", rule.tolerance);
        }
        out.push(c);
    }
    (out, e.bodies.len())
}

// ---------------------------------------------------------------------------------------------------------------------
// Services

/// One answer of a service for one epoch of a track.
#[derive(Debug, Clone)]
pub struct Answer {
    pub frame: usize,
    pub status: Status,
    pub detail: Option<String>,
    /// Name, class and position of what the service lists inside the question
    pub rows: Vec<(String, Option<String>, Position)>,
}

fn tokens(n: &str) -> Vec<String> {
    n.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(String::from).collect()
}

/// The same body under the names of two services: one is inside the other ("Nemesis" and "128 Nemesis (A874 NA)").
pub fn same_name(a: &str, b: &str) -> bool {
    let (x, y) = (tokens(a), tokens(b));
    !x.is_empty() && !y.is_empty() && (x.iter().all(|t| y.contains(t)) || y.iter().all(|t| x.contains(t)))
}

/// From the answers of a service at several epochs of one track. `seen[i]` is the track position at epoch i.
pub fn from_service(source: &str, seen: &[Seen], answers: &[&Answer], tolerance: f64) -> Vec<Contrast> {
    let ok = |a: &&&Answer| matches!(a.status, Status::Match | Status::Empty);
    let answered: Vec<&&Answer> = answers.iter().filter(ok).collect();
    let when = |frame: usize| {
        seen.iter()
            .find(|s| s.frame == frame)
            .map(|s| {
                DateTime::from_timestamp_millis(s.ms)
                    .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    };
    let mut epochs_base: Vec<Epoch> = answers
        .iter()
        .map(|a| Epoch {
            frame: a.frame + 1,
            utc: when(a.frame),
            residual_arcsec: None,
            note: match a.status {
                Status::Match | Status::Empty => None,
                _ => Some(format!(
                    "{:?}{}",
                    a.status,
                    a.detail.as_deref().map(|d| format!(": {}", clean(d))).unwrap_or_default()
                )),
            },
        })
        .collect();
    if answered.len() < 2 {
        epochs_base.sort_by_key(|e| e.frame);
        return vec![Contrast {
            from: source.into(),
            name: "(none)".into(),
            class: Some(Class::MinorBody),
            verdict: Verdict::NotEvaluable,
            why: format!(
                "{source} answered at {} of {} epochs: two are needed, and an unanswered question says nothing about the sky",
                answered.len(),
                answers.len()
            ),
            epochs: epochs_base,
            observer_confirmed: true,
            source_note: None,
        }];
    }
    // Names that came near at an epoch, with the separation
    let mut names: Vec<(String, Vec<(usize, f64)>)> = vec![];
    for a in &answered {
        let Some(s) = seen.iter().find(|s| s.frame == a.frame) else { continue };
        for (n, _, p) in &a.rows {
            let r = p.separation(&Position { ra: s.ra, dec: s.dec });
            if r > tolerance {
                continue;
            }
            match names.iter_mut().find(|(m, _)| same_name(m, n)) {
                Some((_, v)) => v.push((a.frame, r)),
                None => names.push((clean(n), vec![(a.frame, r)])),
            }
        }
    }
    if names.is_empty() {
        return vec![Contrast {
            from: source.into(),
            name: "(none)".into(),
            class: Some(Class::MinorBody),
            verdict: Verdict::Disagrees,
            why: format!(
                "{source} answered at {} epochs and lists nothing within {tolerance:.1} arcsec of the track at any of them: no match in what it knows",
                answered.len()
            ),
            epochs: epochs_base,
            observer_confirmed: true,
            source_note: None,
        }];
    }
    names
        .into_iter()
        .map(|(name, hits)| {
            let epochs: Vec<Epoch> = epochs_base
                .iter()
                .cloned()
                .map(|mut e| {
                    e.residual_arcsec = hits.iter().find(|h| h.0 + 1 == e.frame).map(|h| h.1);
                    e
                })
                .collect();
            let all = hits.len() == answered.len();
            let (verdict, why) = if hits.len() >= 2 && all {
                (
                    Verdict::Agrees,
                    format!("listed within {tolerance:.1} arcsec at all {} epochs that {source} answered", hits.len()),
                )
            } else if hits.len() == 1 {
                (
                    Verdict::OneEpoch,
                    format!(
                        "listed at 1 of {} answered epochs only: a coincidence, not an identification",
                        answered.len()
                    ),
                )
            } else {
                (
                    Verdict::Disagrees,
                    format!(
                        "listed at {} of {} answered epochs: it does not follow the track",
                        hits.len(),
                        answered.len()
                    ),
                )
            };
            Contrast {
                from: source.into(),
                name,
                class: Some(Class::MinorBody),
                verdict,
                why,
                epochs,
                observer_confirmed: true,
                source_note: None,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The conclusion

#[derive(Debug, Clone, Serialize)]
pub struct Identity {
    /// `matched` (same observer), `positionally_compatible` (observer not confirmed), `ambiguous`, `one_epoch_only`, `no_match_in_data_consulted`, `track_ambiguous` or `not_evaluated`
    pub status: &'static str,
    pub text: String,
    /// Who says so, when matched
    pub citations: Vec<String>,
}

pub fn conclude(track_ambiguous: bool, contrasts: &[Contrast]) -> Identity {
    let agrees: Vec<&Contrast> = contrasts.iter().filter(|c| c.verdict == Verdict::Agrees).collect();
    if track_ambiguous {
        return Identity {
            status: "track_ambiguous",
            text: "no identity is given: the track itself is ambiguous (another line fits some of the same sources, or two sources fit one epoch)".into(),
            citations: vec![],
        };
    }
    // The same body under two sources is one body; two bodies, or a satellite and a minor body, are not.
    // A body whose data were made for the observer of the image can be matched; one whose observer is not stated, or is
    // another place, can only be compatible in position.
    let mut bodies: Vec<(&Contrast, Vec<String>)> = vec![];
    for c in &agrees {
        match bodies.iter_mut().find(|(b, _)| b.class == c.class && same_name(&b.name, &c.name)) {
            Some((b, from)) => {
                from.push(c.from.clone());
                if c.observer_confirmed && !b.observer_confirmed {
                    *b = c;
                }
            }
            None => bodies.push((c, vec![c.from.clone()])),
        }
    }
    let kind = |c: &Contrast| match c.class {
        Some(Class::ArtificialSatellite) => "artificial satellite",
        _ => "minor body",
    };
    let origin = |c: &Contrast| match &c.source_note {
        Some(n) => format!("data supplied in {} (which says: \"{n}\")", c.from),
        None => format!("data supplied in {}", c.from),
    };
    match bodies.len() {
        0 => {}
        1 => {
            let (c, from) = &bodies[0];
            let (status, text) = if c.observer_confirmed {
                (
                    "matched",
                    format!(
                        "consistent with {} ({}) at two or more epochs, from the same observer as the image. This compares the track with {}; it does not prove who the object is, and the program cannot tell whether those data are published or simulated: {}",
                        c.name,
                        kind(c),
                        origin(c),
                        c.why
                    ),
                )
            } else {
                (
                    "positionally_compatible",
                    format!(
                        "positions and velocity are compatible with {} ({}) at two or more epochs, but the observer of those data is not stated to be the observer of the image, so this is not a confirmation. Source: {}. {}",
                        c.name,
                        kind(c),
                        origin(c),
                        c.why
                    ),
                )
            };
            return Identity { status, text, citations: from.clone() };
        }
        _ => {
            return Identity {
                status: "ambiguous",
                text: format!(
                    "no identity is given: {} different bodies agree with the track ({})",
                    bodies.len(),
                    bodies.iter().map(|(c, _)| format!("{} from {}", c.name, c.from)).collect::<Vec<_>>().join("; ")
                ),
                citations: bodies.iter().flat_map(|(_, f)| f.clone()).collect(),
            };
        }
    }
    if contrasts.iter().any(|c| c.verdict == Verdict::OneEpoch) {
        return Identity {
            status: "one_epoch_only",
            text: "no identity is given: a known body is near the track at one epoch only, which is a coincidence"
                .into(),
            citations: vec![],
        };
    }
    if contrasts.iter().any(|c| c.verdict == Verdict::Disagrees) {
        return Identity {
            status: "no_match_in_data_consulted",
            text: "no body in the data consulted follows this track. This says nothing about the sky outside those data, and it is not a discovery".into(),
            citations: vec![],
        };
    }
    Identity {
        status: "not_evaluated",
        text: "the track was not compared with any data that cover it".into(),
        citations: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(name: &str, class: Class, pts: &[(i64, f64, f64)]) -> Body {
        Body {
            name: name.into(),
            class,
            samples: pts.iter().map(|p| (p.0, unit(p.1, p.2))).collect(),
            sigma_arcsec: None,
        }
    }

    fn eph(observer: Observer, b: Vec<Body>) -> Ephemeris {
        Ephemeris { file: "e.csv".into(), observer, source: None, bodies: b, rows: 1 }
    }

    fn seen(n: usize, step_s: f64, rate_deg_s: f64) -> Vec<Seen> {
        (0..n)
            .map(|k| Seen {
                frame: k,
                ms: (k as f64 * step_s * 1000.0) as i64,
                ra: 10.0 + rate_deg_s * k as f64 * step_s,
                dec: 0.0,
            })
            .collect()
    }

    fn rule(v: f64) -> Rule {
        Rule { tolerance: 2.0, v: (v, 0.0), sigma_v: 0.001 }
    }

    #[test]
    fn a_satellite_is_never_compared_from_another_place() {
        // 0.01 deg/s is 36 arcsec/s
        let s = seen(4, 10.0, 0.01);
        let b = body("SAT", Class::ArtificialSatellite, &[(0, 10.0, 0.0), (90_000, 10.9, 0.0)]);
        let e = eph(Observer::Geocentre, vec![b.clone()]);
        let (c, _) = against_file(&e, &s, &Observer::Mpc("568".into()), &rule(36.0));
        assert_eq!(c[0].verdict, Verdict::NotEvaluable, "{c:?}");
        let e = eph(Observer::Unknown, vec![b.clone()]);
        assert_eq!(against_file(&e, &s, &Observer::Unknown, &rule(36.0)).0[0].verdict, Verdict::NotEvaluable);
        // Samples 90 s apart are too far for a satellite, so even the same place cannot be used
        let e = eph(Observer::Mpc("568".into()), vec![b]);
        assert_eq!(against_file(&e, &s, &Observer::Mpc("568".into()), &rule(36.0)).0[0].verdict, Verdict::NotEvaluable);
        let fine: Vec<_> = (0..=30).map(|k| (k * 1000, 10.0 + 0.01 * k as f64, 0.0)).collect();
        let e = eph(Observer::Mpc("568".into()), vec![body("SAT", Class::ArtificialSatellite, &fine)]);
        let c = against_file(&e, &s, &Observer::Mpc("568".into()), &rule(36.0)).0;
        assert_eq!(c[0].verdict, Verdict::Agrees, "{c:?}");
    }

    #[test]
    fn one_epoch_is_not_an_identity() {
        let s = seen(4, 3600.0, 0.0001); // 0.36 arcsec/s... 1296 arcsec/h
        let ms = |k: i64| k * 3_600_000;
        // The body is on the track at the first epoch only
        let b = body(
            "(1) X",
            Class::MinorBody,
            &[(ms(0), 10.0, 0.0), (ms(1), 10.0, 0.5), (ms(2), 10.0, 1.0), (ms(3), 10.0, 1.5)],
        );
        let e = eph(Observer::Mpc("C51".into()), vec![b]);
        let (c, n) = against_file(&e, &s, &Observer::Mpc("C51".into()), &rule(0.36));
        assert_eq!(n, 1);
        assert_eq!(c[0].verdict, Verdict::OneEpoch);
        assert_eq!(conclude(false, &c).status, "one_epoch_only");
    }

    #[test]
    fn two_bodies_on_one_track_are_ambiguous_and_a_pair_of_names_is_one() {
        let s = seen(3, 3600.0, 0.0001);
        let path = |dec: f64| -> Vec<(i64, f64, f64)> {
            (0..3).map(|k| (k * 3_600_000, 10.0 + 0.36 * k as f64, dec)).collect()
        };
        let e = eph(
            Observer::Mpc("C51".into()),
            vec![body("(5) A", Class::MinorBody, &path(0.0)), body("(6) B", Class::MinorBody, &path(0.0003))],
        );
        let c = against_file(&e, &s, &Observer::Mpc("C51".into()), &rule(0.36)).0;
        assert_eq!(c.iter().filter(|c| c.verdict == Verdict::Agrees).count(), 2);
        assert_eq!(conclude(false, &c).status, "ambiguous");
        assert_eq!(conclude(true, &c).status, "track_ambiguous");
        assert!(same_name("Nemesis", "128 Nemesis (A874 NA)") && !same_name("Nemesis", "Hygiea"));
    }

    #[test]
    fn a_missing_answer_is_not_an_empty_sky() {
        let s = seen(3, 3600.0, 0.0);
        let a = |frame, status| Answer { frame, status, detail: None, rows: vec![] };
        let (a0, a1, a2) = (a(0, Status::Failed), a(1, Status::Failed), a(2, Status::Empty));
        let c = from_service("skybot", &s, &[&a0, &a1, &a2], 3.0);
        assert_eq!(c[0].verdict, Verdict::NotEvaluable);
        assert_eq!(conclude(false, &c).status, "not_evaluated");
        let (a0, a1) = (a(0, Status::Empty), a(1, Status::Empty));
        let c = from_service("skybot", &s, &[&a0, &a1, &a2], 3.0);
        assert_eq!(conclude(false, &c).status, "no_match_in_data_consulted");
    }

    #[test]
    fn observers() {
        assert_eq!(Observer::parse("mpc:c51").unwrap(), Observer::Mpc("C51".into()));
        assert_eq!(Observer::parse("mpc:500").unwrap(), Observer::Geocentre);
        assert!(Observer::parse("geodetic:95,0,0").is_err() && Observer::parse("somewhere").is_err());
        let g = Observer::parse("geodetic:37.0,-4.0,100").unwrap();
        assert_eq!(g.same_place(&g.clone()), Some(true));
        assert_eq!(g.same_place(&Observer::Mpc("568".into())), None);
        assert_eq!(Observer::Space("WISE".into()).same_place(&Observer::Space("WISE".into())), None);
    }
}
