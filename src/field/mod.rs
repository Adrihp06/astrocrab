//! Measure once, query each catalogue for the field, then associate individual
//! rows. In particular, do not pass through region::merge or identify each star.
mod catalogue;
mod cross;
mod discover;
mod export;
mod extended;
mod image;
mod local;
mod matching;
mod online;
mod review;
pub(crate) use review::{check_measurements, validate};
mod stars;

use crate::{annotate, geo::Position};
use catalogue::Catalogue;
use matching::Detection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Format {
    Table,
    Json,
    Csv,
}

#[derive(clap::Args)]
pub struct Options {
    /// FITS file with a WCS. Omit only to acquire a catalogue with --centre and --radius
    #[arg(value_name = "FILE", required_unless_present = "centre")]
    image: Option<String>,
    /// Cone centre in degrees, RA,DEC. Catalogue only, without measuring any image
    #[arg(long, value_name="RA,DEC", value_parser=centre, requires="radius", conflicts_with_all=["image","part"])]
    centre: Option<Position>,
    /// Cone radius in arcseconds, up to 7200
    #[arg(long, value_name="ARCSEC", requires="centre", value_parser=radius)]
    radius: Option<f64>,
    /// FITS HDU number, from 0
    #[arg(long)]
    part: Option<usize>,
    /// Plane number, from 1, with axis 3 changing fastest
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Use only supplied files. This is the default
    #[arg(long, conflicts_with = "online")]
    offline: bool,
    /// Ask the configured catalogues once across the field. Can be combined with files
    #[arg(long)]
    online: bool,
    /// Extend --online with VizieR tables covering the field centre and Virtual Observatory
    /// cone services in the registry. Slow. Can contact many more servers
    #[arg(long, requires = "online", conflicts_with = "offline")]
    all: bool,
    /// Retain the fit footprint and residuals from solve --report for this calibrated FITS
    #[arg(long, value_name = "JSON", requires = "image", conflicts_with = "centre")]
    solution: Option<PathBuf>,
    /// Local CSV or the JSON of field, annotate or region. Repeat for more files
    #[arg(long, value_name = "FILE")]
    catalogue: Vec<PathBuf>,
    /// Minimum detection signal to noise
    #[arg(long, value_parser=annotate::sigmas, default_value_t=5.)]
    threshold: f32,
    /// Minimum number of connected pixels
    #[arg(long, value_parser=clap::value_parser!(u32).range(1..), default_value_t=3)]
    min_size: u32,
    /// Match radius in arcseconds. Default is the larger of 3 pixels and twice --wcs-error
    #[arg(long, value_name="ARCSEC",value_parser=annotate::radius)]
    match_radius: Option<f64>,
    /// Assumed systematic position error, in arcseconds
    #[arg(long, value_name="ARCSEC",value_parser=annotate::error, default_value_t=0.5)]
    wcs_error: f64,
    /// Detection threads
    #[arg(long, value_parser=clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Write a new field report with measurements, records and associations
    #[arg(long, value_name = "NEW.json")]
    report: Option<PathBuf>,
    /// Save a reusable catalogue including source status and coverage
    #[arg(long, value_name = "NEW.json")]
    save_catalogue: Option<PathBuf>,
    /// Save reference star candidates for astrometry, with selection and provenance
    #[arg(long, value_name = "NEW.json")]
    save_stars: Option<PathBuf>,
    /// Write all associations, unmatched detections and catalogue-only records
    #[arg(long, value_name = "NEW.csv")]
    csv: Option<PathBuf>,
    /// List only compact unmatched sources selected for review in the terminal table.
    /// Full CSV and JSON reports retain all detections and exclusion reasons.
    #[arg(long, requires = "image", conflicts_with = "centre")]
    discover: bool,
    /// Prefer a single survey with 24 stars for fitting. Pad online image queries
    /// by up to 100 pixels for later plate refinement, within the two-degree limit
    #[arg(long, requires = "save_stars")]
    reserve_check: bool,
    /// Standard output format
    #[arg(long, value_enum, default_value = "table")]
    format: Format,
    /// Maximum detections in the terminal table
    #[arg(long, default_value_t = 40)]
    limit: usize,
}

fn centre(s: &str) -> Result<Position, String> {
    let (a, d) = s.split_once(',').ok_or("expected RA,DEC in degrees")?;
    Position::parse(a.trim(), d.trim())
}

fn radius(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|v| (0.01..=7200.).contains(v)).ok_or("expected between 0.01 and 7200 arcseconds".into())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Cone {
    ra: f64,
    dec: f64,
    radius_arcsec: f64,
}

impl Cone {
    fn new(pos: Position, radius_arcsec: f64) -> Self {
        Self { ra: pos.ra, dec: pos.dec, radius_arcsec }
    }

    fn pos(self) -> Position {
        Position { ra: self.ra, dec: self.dec }
    }

    fn validate(self) -> Result<Self, String> {
        Position::new(self.ra, self.dec)?;
        if !(0.0..=648_000.).contains(&self.radius_arcsec) {
            return Err("invalid saved query radius".into());
        }
        Ok(self)
    }

    fn contains(self, point: Position, margin: f64) -> bool {
        self.pos().separation(&point) + margin <= self.radius_arcsec + 1e-8
    }

    fn coverage(self, field: Self) -> &'static str {
        if self.contains(field.pos(), field.radius_arcsec) {
            "full"
        } else if self.pos().separation(&field.pos()) > self.radius_arcsec + field.radius_arcsec {
            "outside"
        } else {
            "partial"
        }
    }
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    version: u8,
    astrocrab_version: &'static str,
    generated_utc: String,
    image: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    calibration: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plate_check: Option<Value>,
    field: Cone,
    settings: Value,
    units: Value,
    counts: Value,
    discover: Value,
    detections: Vec<Detection>,
    catalogue: Catalogue,
    notes: Vec<String>,
}

fn analyse(o: &Options, verbose: bool) -> Result<Report, String> {
    let mut notes = vec![
        "An association is a positional candidate. A missing match is never evidence of a discovery.".into(),
        "Coverage compares query cones. Survey footprints, depth, masks and completeness are not verified.".into(),
        "Solar System ephemerides are outside this stationary field search.".into(),
    ];
    let measured = match (&o.image, o.centre, o.radius) {
        (Some(path), None, None) => Some(image::measure(o, path, &mut notes)?),
        (None, Some(_), Some(_)) => {
            if !o.online && o.catalogue.is_empty() {
                return Err("catalogue acquisition needs --online or --catalogue".into());
            }
            if o.plane != 1 || o.match_radius.is_some() {
                return Err("--plane and --match-radius need an image".into());
            }
            None
        }
        _ => return Err("provide a FITS file or both --centre and --radius".into()),
    };
    let field = measured.as_ref().map(|m| m.field).unwrap_or_else(|| Cone::new(o.centre.unwrap(), o.radius.unwrap()));
    if o.online && field.radius_arcsec > 7200. {
        return Err(format!(
            "the field needs a {:.1} arcsecond radius, exceeding the online limit of 7200. Use a local catalogue.",
            field.radius_arcsec
        ));
    }
    let im = measured.as_ref().map(|m| &m.image);
    let epoch = im.and_then(|m| crate::observations::epoch(&m.header));
    let calibration = o
        .solution
        .as_deref()
        .map(|path| {
            let m = measured.as_ref().ok_or("--solution needs an image")?;
            crate::solve::read_solution(path, &m.image, m.summary["sha256"].as_str().ok_or("Missing FITS digest")?)
        })
        .transpose()?;
    let mut catalogue = Catalogue::new(o);
    for path in &o.catalogue {
        local::append(&mut catalogue, path, field, epoch)?;
    }
    if o.online {
        let mut query = field;
        if o.reserve_check
            && let Some(m) = &measured
        {
            let margin = (0.25 * m.image.width.min(m.image.height)).clamp(10., 100.)
                * m.summary["arcsec_per_pixel"].as_f64().unwrap_or(0.);
            query.radius_arcsec = (field.radius_arcsec + margin).min(7200.);
        }
        online::ask(&mut catalogue, query, verbose, o.all)?;
        if o.all {
            notes.push("Extended search. Discovery uses the field centre. Extra tables carry positional evidence only. Inspect the response and coverage of each service.".into());
        }
    }
    catalogue.prepare(field, im, epoch, &mut notes);
    let plate_check = measured.as_ref().and_then(|m| {
        cross::assess(
            &m.image,
            calibration.as_ref(),
            &catalogue,
            m.detections.iter().filter_map(|d| cross::star(d.x, d.y, &d.measured, d.flags.is_empty())),
        )
    });
    let (image, mut detections, radius) =
        measured.map_or((Value::Null, vec![], None), |m| (m.summary, m.detections, Some(m.radius)));
    if let Some(s) = calibration.as_ref() {
        matching::mark_support(&mut detections, s);
    }
    if let Some(radius) = radius {
        matching::associate(&mut detections, &mut catalogue, radius, o.wcs_error)?;
        cross::limit(plate_check.as_ref(), &mut detections);
    }
    let discover = radius.map_or(Value::Null, |radius| {
        discover::rank(&mut detections, &catalogue, &image, plate_check.as_ref(), radius, o.wcs_error)
    });
    let counts = matching::counts(&detections, &catalogue);
    if counts["extrapolated"] != 0 {
        notes.push("Outside the fit stars, sky coordinates are extrapolated. Candidate offsets use the same radius but no significance is assigned.".into());
    }
    if counts["responses"] == 0 {
        notes.push("No usable catalogue response. Detections are unobserved by this search.".into());
    }
    let settings = json!({
        "online":o.online,"extended":o.all,"threshold":o.threshold,"min_size":o.min_size,"match_radius_arcsec":radius,
        "wcs_error_arcsec":o.wcs_error,"epoch_year":epoch,
        "group_radius_arcsec":radius.map(matching::group_radius),
        "association":"all candidates within the spherical radius, nearest within each source, shared rows retained",
    });
    let units = json!({"ra":"deg","dec":"deg","match_ra":"deg","match_dec":"deg",
        "x":"FITS pixels, first centre 1","y":"FITS pixels, first centre 1",
        "offset_arcsec":"arcsec","proper_motion":"mas/yr, east includes cos(dec)","epoch_year":"Julian year",
        "magnitude":"mag, band when provided","flux":"image units"});
    Ok(Report {
        schema: "astrocrab.field",
        version: 1,
        astrocrab_version: env!("CARGO_PKG_VERSION"),
        generated_utc: chrono::Utc::now().to_rfc3339(),
        image,
        calibration,
        plate_check,
        field,
        settings,
        units,
        counts,
        discover,
        detections,
        catalogue,
        notes,
    })
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    export::preflight(o)?;
    let report = analyse(o, verbose)?;
    export::write(o, &report)?;
    Ok(if report.catalogue.has_gaps() || cross::conflict(report.plate_check.as_ref()) {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    })
}
