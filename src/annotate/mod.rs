//! `astrocrab annotate`: what is measured in an image, what only a catalogue lists there, and what cannot be told apart.
//! The method and its limits are in docs/annotate.md.
pub(crate) mod catalogue;
mod detections;
pub(crate) mod draw;
mod export;
mod interchange;
mod layout;
mod marks;
mod saved;

use crate::detect::{self, Frame, Settings};
use crate::fits;
use crate::geo::Position;
use crate::model::{Kind, clean};
pub(crate) use catalogue::at_epoch;
pub use catalogue::{Asked, Cat, ask as ask_services, ask_with as ask_field, load as load_catalogue};
use draw::Shown;
use export::{Matched, Record};
use layout::{Item, View};
use marks::{Class, Det, Glyph, Mark};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Pixels from the edge where a position is flagged.
const EDGE: f64 = 5.0;
/// Characters of a label in the picture; the tables keep the whole text.
const LABEL_CHARS: usize = 28;
/// The largest picture, in points
const LARGEST: usize = 80_000_000;
const SVG_IMAGE_LIMIT: usize = 3_000_000;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Format {
    /// A short table (the default)
    Table,
    /// The CSV that Siril reads: ra, dec, name, diameter, mag, type
    Siril,
    /// The full CSV, with the geometry of the picture
    Csv,
    /// Regions of DS9, in image pixels
    Ds9,
    /// A VOTable 1.4 (TOPCAT, Aladin, Astropy)
    Votable,
    /// An ECSV table (Astropy)
    Ecsv,
    /// A text table for Gnuastro
    Gnuastro,
    /// The report as JSON
    Json,
}

#[derive(clap::Args)]
pub struct Options {
    /// FITS image that knows its place in the sky (.fits, .fits.fz or .fits.gz)
    image: String,
    /// Show only the marks that are of these kinds: catalogue objects of those kinds, the detections that have one as their
    /// only match, and every ambiguity that one of them takes part in, with its other candidates. A galaxy filter also
    /// takes active nuclei, a star filter variables. Detections with no such match are measured but not shown. Without
    /// this option every detection is shown. Pairing always uses every kind (star, galaxy and transient at least), so the
    /// filter never hides a competing candidate
    #[arg(long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,
    /// Show only these classes of marks (the file exports and the table follow it). Without `catalogue`, a CSV --catalogue is
    /// only read for what is near a detection: its other rows are checked and counted, and no mark is made of them
    #[arg(long, value_enum, value_delimiter = ',')]
    show: Vec<Class>,
    /// Part (HDU) of the file to read. By default, the first one that has an image and a place in the sky
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane in a cube, axis 3 varying fastest. A two-dimensional image has plane 1
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// The detections of `astrocrab detect` for this same image, saved as CSV, to use instead of measuring them again. The
    /// table must have the columns that `detect` writes; the image is still read for its place in the sky. Nothing is
    /// completed: --threshold and --min-size then say nothing
    #[arg(long, value_name = "CSV")]
    detections: Option<PathBuf>,
    /// Least signal to noise of a detection
    #[arg(long, default_value_t = 5.0, value_parser = sigmas)]
    threshold: f32,
    /// Fewest connected pixels of a detection
    #[arg(long, default_value_t = 3, value_name = "PIXELS", value_parser = clap::value_parser!(u32).range(1..))]
    min_size: u32,
    /// Use only this part of the image: X0 Y0 X1 Y1, the pixels that bound it, first and last included. The centre of the
    /// first pixel of the image is 1,1
    #[arg(long, num_args = 4, value_names = ["X0", "Y0", "X1", "Y1"])]
    crop: Vec<f64>,
    /// Skip service requests. Local rows supplied by --catalogue are still matched
    #[arg(long, conflicts_with = "online")]
    offline: bool,
    /// Ask the services even when --catalogue is given (their objects are added to those of the file)
    #[arg(long)]
    online: bool,
    /// A catalogue saved before, to use instead of the services: the JSON of `astrocrab region --json` or of
    /// `annotate --report`, a field report, catalogue or reference sample, or a CSV with the columns ra and dec in degrees and, if there are, name, kind or type, class,
    /// mag, band, z, diameter (arcmin), axis_ratio, angle, error_arcsec and source. Nothing else is invented
    #[arg(long, value_name = "FILE")]
    catalogue: Option<PathBuf>,
    /// A detection and a catalogue object closer than this are a match, in arcseconds [default: 3 pixels, or twice the
    /// error of the image's place in the sky if that is larger]
    #[arg(long, value_name = "ARCSEC", value_parser = radius)]
    match_radius: Option<f64>,
    /// Systematic error of the image's position in the sky, in arcseconds (1 sigma). An assumption: nothing in the file
    /// measures it. It only sets the significance of a match
    #[arg(long, default_value_t = 0.5, value_name = "ARCSEC", value_parser = error)]
    wcs_error: f64,
    /// What goes to the standard output
    #[arg(long, value_enum, default_value = "table")]
    format: Format,
    /// Rows of the table in the terminal; the exports always have all
    #[arg(long, default_value_t = 40)]
    limit: usize,
    /// Write the picture as PNG: your image with the marks, at its own resolution times --zoom, north not necessarily up
    #[arg(long, value_name = "PNG")]
    png: Option<PathBuf>,
    /// Write the picture as SVG, in the same points as the PNG
    #[arg(long, value_name = "SVG")]
    svg: Option<PathBuf>,
    /// Write the full CSV
    #[arg(long, value_name = "CSV")]
    csv: Option<PathBuf>,
    /// Write the CSV that Siril reads (Tools > Astrometry > Annotate > Import CSV, or `show -list=`)
    #[arg(long, value_name = "CSV")]
    siril: Option<PathBuf>,
    /// Write regions for DS9, in image pixels
    #[arg(long, value_name = "REG")]
    ds9: Option<PathBuf>,
    /// Write a VOTable 1.4 for TOPCAT, Aladin or Astropy: typed columns with units and UCDs, ICRS degrees and FITS pixels
    #[arg(long, value_name = "VOT")]
    votable: Option<PathBuf>,
    /// Write an ECSV table for Astropy (`Table.read(path, format="ascii.ecsv")`), with the same columns as --votable
    #[arg(long, value_name = "ECSV")]
    ecsv: Option<PathBuf>,
    /// Write a text table that Gnuastro reads (`asttable FILE`), with the same columns as --votable
    #[arg(long, value_name = "TXT")]
    gnuastro: Option<PathBuf>,
    /// Write the report as JSON (schema astrocrab.annotate), which `--catalogue` can read back
    #[arg(long, value_name = "JSON")]
    report: Option<PathBuf>,
    /// Points of the picture for each pixel of the image, 1 to 8 [default: the one that makes it about 900 wide, up to 4]
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=8))]
    zoom: Option<u8>,
    /// Size of the marks that have no size of their own, and of the marks of detections, from 0.25 to 8 times
    #[arg(long, default_value_t = 1.0, value_parser = mark_scale)]
    mark_scale: f64,
    /// Most labels to put in the picture. The ones that do not fit are left out, never drawn over others
    #[arg(long, default_value_t = 300)]
    labels: usize,
    /// Draw the marks over the image, or over a plain background
    #[arg(long, value_enum, default_value = "image")]
    background: Background,
    /// Threads to detect with. By default, all there are
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Background {
    Image,
    None,
}

pub(crate) fn sigmas(s: &str) -> Result<f32, String> {
    s.parse().ok().filter(|x| (2.0..=1000.0).contains(x)).ok_or("expected a number from 2 to 1000".into())
}

pub(crate) fn radius(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|x| (0.01..=600.0).contains(x))
        .ok_or("expected a number of arcseconds from 0.01 to 600".into())
}

pub(crate) fn error(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|x: &f64| x.is_finite() && (0.0..=60.0).contains(x))
        .ok_or("expected 0 to 60 arcseconds".into())
}

fn mark_scale(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x: &f64| (0.25..=8.0).contains(x)).ok_or("expected a number from 0.25 to 8".into())
}

fn round(v: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (v * k).round() / k
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n - 3).chain("...".chars()).collect() }
}

/// Where a position angle (north through east) points in the pixels of the image, in degrees from the x axis towards
/// the y axis.
fn pixel_angle(sky: &crabfits::Sky, x: f64, y: f64, pa: f64) -> Option<f64> {
    let (ra, dec) = sky.to_sky(x, y);
    let d = 2.0 / 3600.0;
    let (s, c) = pa.to_radians().sin_cos();
    let (px, py) = sky.to_pixel(ra + s * d / dec.to_radians().cos(), dec + c * d)?;
    let (dx, dy) = (px - x, py - y);
    (dx.hypot(dy) > 0.0).then(|| dy.atan2(dx).to_degrees())
}

/// The catalogue in the order of the sky, where each object is in the image, and how many are in and out of it if only
/// some were made
type Ordered = (Vec<u32>, Vec<Option<(f64, f64)>>, Option<(usize, usize)>);

/// Public `analyse` returns the full report document and the pixels that were read.
/// The internal viewer consumes its rows as they are measured and keeps only the
/// summary fields here.
pub struct Captured {
    pub(crate) padding: Option<f32>,
    pub(crate) margins: detect::Margins,
    pub(crate) psf: Option<f64>,
    pub doc: Value,
    pub pixels: Vec<f32>,
    pub width: usize,
    pub height: usize,
}

#[derive(clap::Parser)]
struct Parse {
    #[command(flatten)]
    options: Options,
}

/// The options of `annotate` from words as typed after the command, so that other commands use its defaults and checks.
pub fn options_from(args: &[String]) -> Result<Options, String> {
    use clap::Parser;
    let all = std::iter::once("annotate".to_string()).chain(args.iter().cloned());
    Parse::try_parse_from(all).map(|p| p.options).map_err(|e| e.to_string())
}

/// The analysis of `run`, as a document and the pixels, without writing or printing anything.
pub fn analyse(o: &Options, verbose: bool) -> Result<Captured, String> {
    analyse_open(o, verbose, None)
}

/// A field review must check full precision detections before export
/// rounds their measurements for display.
pub(crate) type CheckSources<'a> = &'a mut dyn FnMut(&detect::Found, Option<(f64, &'static str)>) -> Result<(), String>;

/// A viewer can supply the already opened image. Only the native window
/// and pages joining saved reports use the image checksum.
pub(crate) struct ViewInput<'a> {
    pub file: fits::Opened,
    pub image: fits::Image,
    pub checksum: bool,
    pub spare: Vec<f32>,
    pub on_pixels: detect::OnPixels<'a>,
    pub check_sources: Option<CheckSources<'a>>,
    pub on_object: &'a mut dyn FnMut(Value),
}

pub(crate) fn analyse_open(o: &Options, verbose: bool, view: Option<ViewInput<'_>>) -> Result<Captured, String> {
    let mut out = None;
    let _ = run_with(o, verbose, Some(&mut out), view)?;
    out.ok_or_else(|| "the analysis made no document".to_string())
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    run_with(o, verbose, None, None)
}

fn run_with(
    o: &Options,
    verbose: bool,
    capture: Option<&mut Option<Captured>>,
    view: Option<ViewInput<'_>>,
) -> Result<ExitCode, String> {
    let place = |e: String| format!("{}: {e}", o.image);
    for (what, p) in [
        ("png", &o.png),
        ("svg", &o.svg),
        ("csv", &o.csv),
        ("siril", &o.siril),
        ("ds9", &o.ds9),
        ("votable", &o.votable),
        ("ecsv", &o.ecsv),
        ("gnuastro", &o.gnuastro),
        ("report", &o.report),
    ] {
        if let Some(p) = p {
            check_path(what, p)?;
            fits::refuse_over_image(what, &o.image, p)?;
            for input in [&o.detections, &o.catalogue].into_iter().flatten() {
                fits::refuse_over_input(what, input, p)?;
            }
        }
    }
    if let Some(k) = o.kinds.iter().find(|k| matches!(k, Kind::Other | Kind::Unknown | Kind::SolarSystem)) {
        return Err(format!(
            "annotate cannot list objects of type {k:?}: Solar System objects depend on the night, use `identify`; \
             `other` and `unknown` are not types"
        ));
    }
    let hash_catalogue = view.is_none();
    let hash_image = view.as_ref().is_none_or(|v| v.checksum);
    let on_pixels = view.as_ref().and_then(|v| v.on_pixels);
    let (input, image, spare, mut on_object, check_sources) = match view {
        Some(v) => (v.file, v.image, v.spare, Some(v.on_object), v.check_sources),
        None => {
            let (file, image) = fits::open_at(&o.image, o.part, o.plane)?;
            fits::require_science(&image.header, &o.image)?;
            (file, image, Vec::new(), None, None)
        }
    };
    let sky = image.sky();
    let (w, h) = (image.width, image.height);
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);

    // The part of the image that is annotated, as the edges of its pixels.
    let bounds = match o.crop.as_slice() {
        [] => [0.5, w + 0.5, 0.5, h + 0.5],
        [x0, y0, x1, y1] => {
            if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) || x0 > x1 || y0 > y1 {
                return Err("--crop needs X0 Y0 X1 Y1 with X0 <= X1 and Y0 <= Y1".into());
            }
            if *x0 < 1.0 || *y0 < 1.0 || *x1 > w || *y1 > h {
                return Err(place(format!(
                    "--crop {x0} {y0} {x1} {y1} is not inside the image ({w} x {h} pixels, the first pixel being 1,1)"
                )));
            }
            [x0.round() - 0.5, x1.round() + 0.5, y0.round() - 0.5, y1.round() + 0.5]
        }
        _ => return Err("--crop needs four numbers".into()),
    };
    let centre = ((bounds[0] + bounds[1]) / 2.0, (bounds[2] + bounds[3]) / 2.0);
    let spp = crate::identify::scale(sky, centre.0, centre.1);
    if !spp.is_finite() || spp <= 0.0 {
        return Err(place("the image's WCS has no pixel scale here: it is singular".into()));
    }
    let (ra0, dec0) = sky.to_sky(centre.0, centre.1);
    let middle = Position::new(ra0, dec0).map_err(|e| place(format!("the image's WCS gives no position here: {e}")))?;
    match sky.to_pixel(ra0, dec0) {
        Some((a, b)) if (a - centre.0).hypot(b - centre.1) < 1e-3 => {}
        _ => return Err(place("the image's WCS does not invert: refusing to place objects with it".into())),
    }
    let mut notes: Vec<String> = vec![];
    if !(0.01..=100.0).contains(&spp) {
        notes.push(format!("the pixel scale is {spp:.4} arcseconds: check that the WCS is right"));
    }

    // The checksums of the files and the catalogue objects of the area are in the report (and the JSON), and only there:
    // they cost a pass over each file and a copy of every object
    let in_the_document = o.report.is_some() || o.format == Format::Json || capture.is_some();
    let mut steps: Vec<(&str, std::time::Duration)> = vec![];
    let mut clock = std::time::Instant::now();
    let mut lap = |name: &'static str, steps: &mut Vec<(&str, std::time::Duration)>| {
        steps.push((name, clock.elapsed()));
        clock = std::time::Instant::now();
    };
    // 1. Measure. The names are those of `astrocrab detect` on the same image.
    // The pixels are read when something needs them: the detection, the picture, or the check for pixels with no data.
    let shows_catalogue = o.show.is_empty() || o.show.contains(&Class::Catalogue);
    let needs_pixels = o.detections.is_none() || o.png.is_some() || o.svg.is_some() || shows_catalogue;
    let mut margins = detect::Margins::default();
    let mut psf = None;
    let (dets, source_count, nodata_pixels, background_pixels, mag_text): (
        Vec<Det>,
        usize,
        Option<f32>,
        Vec<f32>,
        Option<String>,
    ) = if let Some(file) = &o.detections {
        let r = detections::read(file)?;
        if r.unplaced > 0 {
            notes.push(format!("{} detections of the file have no position in the sky and are left out", r.unplaced));
        }
        if r.unknown_flags > 0 {
            notes.push(format!(
                "{} flags of the detections file are not those of `detect` and were left out",
                r.unknown_flags
            ));
        }
        notes.push(
            "the detections are those of the file, not measured now: --threshold and --min-size did not act, and the file \
             is taken to be of this image"
                .into(),
        );
        let n = r.dets.len();
        let pixels = if needs_pixels {
            detect::read_plane(input, Some(image.part), image.plane, threads, spare).map_err(place)?.pixels
        } else {
            drop(input);
            vec![]
        };
        (r.dets, n, None, pixels, r.has_magnitudes.then(|| "magnitude in the detections file".to_string()))
    } else {
        let mut data = detect::read_plane(input, Some(image.part), image.plane, threads, spare).map_err(place)?;
        let mut frame = Frame {
            width: data.width,
            height: data.height,
            pixels: &mut data.pixels,
            gain: data.units.gain,
            saturation: data.units.saturation,
        };
        if let Some(show) = on_pixels {
            show(&frame);
        }
        let settings = Settings { threshold: o.threshold, pixels: o.min_size as usize, fwhm: None, threads };
        let found = if let Some(check) = check_sources {
            fits::require_science(&image.header, &o.image)?;
            let found = detect::detect_preserving(&mut frame, &settings).map_err(place)?;
            check(&found, data.units.zero)?;
            Some(found)
        } else {
            detect::display_sources(
                &mut frame,
                &settings,
                data.header.text("ACPROD").as_deref(),
                on_object.is_some(),
                &mut notes,
            )
            .map_err(place)?
        };
        let (sources, padding) = if let Some(f) = found {
            margins = f.left_out;
            psf = (f.stars >= 3).then_some(f.fwhm);
            (f.sources, f.padding)
        } else {
            (Vec::new(), None)
        };
        let zero = data.units.zero;
        if zero.is_none() {
            notes.push("no zero point in the header, so the detections have no magnitude".into());
        }
        let mut dets: Vec<Det> = vec![];
        let mut unplaced = 0;
        for (n, s) in sources.iter().enumerate() {
            let (ra, dec) = sky.to_sky(s.x, s.y);
            let Ok(pos) = Position::new(ra, dec) else {
                unplaced += 1;
                continue;
            };
            let mag = zero.filter(|_| s.flux > 0.0).map(|(z, _)| z - 2.5 * s.flux.log10());
            dets.push(Det {
                name: format!("d{}", n + 1),
                x: s.x,
                y: s.y,
                pos,
                error_pixels: s.error,
                flux: s.flux,
                flux_error: s.flux_error,
                snr: s.snr,
                fwhm: s.fwhm,
                ellipticity: s.ellipticity,
                angle: s.angle,
                flags: s.flags.words().collect(),
                mag,
                mag_error: mag.map(|_| 1.085_736 * s.flux_error / s.flux),
            });
        }
        if unplaced > 0 {
            notes.push(format!("{unplaced} detections have no position in the sky and are left out"));
        }
        let text = zero.map(|(_, f)| format!("zero point from the image header ({f})"));
        (dets, sources.len(), padding, data.pixels, text)
    };

    lap("reading and detection", &mut steps);
    // 2. The catalogue.
    // What is asked is everything that can be paired with, so that a star near a galaxy is a candidate and not a silence;
    // the type filter only chooses what is shown.
    let mut kinds: Vec<Kind> = vec![Kind::Star, Kind::Galaxy, Kind::Transient];
    for k in &o.kinds {
        if !kinds.iter().any(|a| a.accepts(*k)) {
            kinds.push(*k);
        }
    }
    let match_radius = o.match_radius.unwrap_or_else(|| (3.0 * spp).max(2.0 * o.wcs_error));
    let corner = |x: f64, y: f64| {
        let (r, d) = sky.to_sky(x, y);
        Position { ra: r, dec: d }
    };
    let field_radius = [(bounds[0], bounds[2]), (bounds[0], bounds[3]), (bounds[1], bounds[2]), (bounds[1], bounds[3])]
        .iter()
        .map(|(x, y)| middle.separation(&corner(*x, *y)))
        .fold(0.0, f64::max)
        + match_radius;
    let mut cats: Vec<Cat> = vec![];
    let mut catalogue = json!({"mode": "offline", "kinds": kinds});
    let mut incomplete = false;
    let mut saved = saved::Saved::default();
    // A catalogue file that is only for pairing is not made into objects: only the rows near a detection are
    let lean = o.catalogue.is_some() && !o.online && !in_the_document && !shows_catalogue && o.kinds.is_empty();
    let mut lite: Option<catalogue::Lite> = None;
    if let (Some(file), true) = (&o.catalogue, lean) {
        lite = catalogue::load_lite(file, threads)?;
        if let Some(l) = &lite {
            catalogue = json!({
                "mode": "file", "file": clean(&file.display().to_string()), "sha256": null, "format": "CSV",
                "objects_read": l.items.len(),
                "rejected": l.rejected.iter().take(20).map(|(r, e)| json!({"where": r, "why": clean(e)})).collect::<Vec<_>>(),
                "rejected_count": l.rejected.len(),
            });
            if !l.rejected.is_empty() {
                notes.push(format!(
                    "{} rows or objects of the catalogue file could not be used (see the report)",
                    l.rejected.len()
                ));
            }
        }
    }
    if let (Some(file), None) = (&o.catalogue, &lite) {
        let (l, evidence) = catalogue::load_saved(file, threads, in_the_document && hash_catalogue)?;
        saved = evidence;
        let sha = &saved.sha256;
        incomplete = saved.incomplete;
        saved.notes(&mut notes);
        catalogue = json!({
            "mode": "file", "file": clean(&file.display().to_string()), "sha256": sha, "format": l.format,
            "objects_read": l.objects.len(),
            "rejected": l.rejected.iter().take(20).map(|(r, e)| json!({"where": r, "why": clean(e)})).collect::<Vec<_>>(),
            "rejected_count": l.rejected.len(),
        });
        if !l.rejected.is_empty() {
            notes.push(format!(
                "{} rows or objects of the catalogue file could not be used (see the report)",
                l.rejected.len()
            ));
        }
        if saved.summary.is_object() {
            catalogue["saved"] = saved.summary.take();
        }
        cats = l.objects;
    }
    if !o.offline && (o.catalogue.is_none() || o.online) {
        if field_radius > 7200.0 {
            return Err(place(format!(
                "the field is {:.0}\" in radius: the services are asked for 2 degrees at most. Use --crop for a part of it, \
                 or --offline, or --catalogue FILE",
                field_radius
            )));
        }
        let a = catalogue::ask(middle, field_radius, &kinds)?;
        incomplete |= !a.failed.is_empty();
        let got = a.objects.len();
        cats.extend(a.objects);
        let services = json!({"asked": a.asked, "failed": a.failed.iter().map(|(s, e)| json!({"source": s, "why": e})).collect::<Vec<_>>(),
            "replaced_by_backup": a.replaced, "objects": got, "complete": a.failed.is_empty(),
            "query": {"ra": middle.ra, "dec": middle.dec, "radius_arcsec": round(field_radius, 1), "queries_per_service": 1}});
        if o.catalogue.is_some() {
            catalogue["services"] = services;
            catalogue["mode"] = json!("file and services");
        } else {
            catalogue = json!({"mode": "services", "kinds": kinds, "services": services});
        }
        if !a.failed.is_empty() {
            notes.push(format!(
                "{} services did not answer, or sent more than a field can hold: the catalogue is incomplete, and an object \
                 missing from it means nothing. Use --crop for a smaller area",
                a.failed.len()
            ));
        }
    } else if o.catalogue.is_some() {
        notes.push("Only the supplied catalogue was used. No online services were queried.".into());
    } else {
        notes.push("No catalogue was supplied or queried. All marks are detections.".into());
    }
    let epoch = crate::observations::epoch(&image.header);
    if epoch.is_none() {
        // Keep identifiers aligned with at_epoch's stable removal of moving rows.
        let mut i = 0;
        saved.rows.retain(|_| {
            let keep = cats[i].motion.is_none();
            i += 1;
            keep
        });
    }
    if let Some(stats) = at_epoch(&mut cats, epoch) {
        if stats["year"].is_null() {
            incomplete = true;
            notes.push("No reliable UTC epoch. Rows with proper motion were left out.".into());
        }
        catalogue["proper_motion"] = stats;
    }
    // In the order of the sky, whatever the order of the file or of the answers, so that the marks are the same every time.
    let area = (bounds[1] - bounds[0]) * (bounds[3] - bounds[2]) * spp * spp;
    let settings = marks::Settings { radius_arcsec: match_radius, wcs_error: o.wcs_error, spp, area };
    let (order, placed, census): Ordered = if let Some(l) = &lite {
        let at = |i: usize| (l.items[i].ra, l.items[i].dec);
        let sky_order = marks::sky_order(l.items.len(), at, |i| l.name(i), false, threads);
        lap("catalogue", &mut steps);
        let places = marks::places(sky, l.items.len(), at, threads);
        let c = marks::candidates(&dets, &sky_order, &places, bounds, &settings);
        cats = c.ids.iter().map(|i| l.cat(*i)).collect();
        let placed = c.ids.iter().map(|i| places[*i]).collect();
        ((0..cats.len() as u32).collect(), placed, Some((c.inside, c.outside)))
    } else {
        let order = marks::sky_order(
            cats.len(),
            |i| (cats[i].pos.ra, cats[i].pos.dec),
            |i| cats[i].name.clone(),
            o.catalogue.is_none(),
            threads,
        )
        .order;
        lap("catalogue", &mut steps);
        let placed = marks::places(sky, cats.len(), |i| (cats[i].pos.ra, cats[i].pos.dec), threads);
        (order, placed, None)
    };
    lap("catalogue positions", &mut steps);
    // 3. Pair.
    let passes = |c: Option<&Cat>| c.and_then(|c| c.kind).is_some_and(|k| o.kinds.iter().any(|f| f.accepts(k)));
    let shown_class = |c: Class| o.show.is_empty() || o.show.contains(&c);
    let mut pairing = marks::pair(
        &dets,
        &cats,
        &order,
        &placed,
        bounds,
        &settings,
        |_| true,
        |c| match (o.kinds.is_empty() || passes(Some(c)), shown_class(Class::Catalogue)) {
            (false, _) => Some(marks::Hide::Type),
            (true, false) => Some(marks::Hide::Class),
            (true, true) => None,
        },
        census,
    );
    lap("pairing", &mut steps);
    let mut ms: Vec<Mark> = std::mem::take(&mut pairing.marks);

    // 4. What is shown, the picture's frame and the marks' shapes.
    // With a type that was asked for, only the marks that have to do with it stay.
    let hidden_by_type = if o.kinds.is_empty() {
        0
    } else {
        let mut group_passes: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for m in ms.iter().filter(|m| m.class == Class::Ambiguous && m.det.is_none()) {
            if let (Some(g), true) = (m.group, passes(m.cat.map(|j| &cats[j]))) {
                group_passes.insert(g);
            }
        }
        let before = ms.len();
        ms.retain(|m| match m.class {
            Class::Detection => m.link.is_some() && passes(m.cat.map(|j| &cats[j])),
            Class::Catalogue => passes(m.cat.map(|j| &cats[j])),
            Class::Ambiguous => m.group.is_some_and(|g| group_passes.contains(&g)),
        });
        pairing.hidden_by_type + (before - ms.len())
    };
    ms.retain(|m| shown_class(m.class));

    // The picture's frame
    let view = {
        let (bw, bh) = (bounds[1] - bounds[0], bounds[3] - bounds[2]);
        let zoom = f64::from(o.zoom.unwrap_or_else(|| (900.0 / bw.max(bh)).ceil().clamp(1.0, 4.0) as u8));
        View { x0: bounds[0], x1: bounds[1], y0: bounds[2], y1: bounds[3], zoom }
    };
    if view.width() * view.height() > LARGEST {
        return Err(place(format!(
            "the picture would be {} x {} points: too large. Use --crop, or a smaller --zoom",
            view.width(),
            view.height()
        )));
    }
    let ms_scale = o.mark_scale;
    let pixel_value = |x: f64, y: f64| -> Option<f32> {
        if background_pixels.is_empty() {
            return None;
        }
        let (i, j) = ((x + 0.5).floor() as i64 - 1, (y + 0.5).floor() as i64 - 1);
        (i >= 0 && j >= 0 && (i as usize) < w as usize && (j as usize) < h as usize)
            .then(|| background_pixels[j as usize * w as usize + i as usize])
    };
    for m in &mut ms {
        let screen = |n: f64| n * ms_scale / view.zoom;
        let cat = m.cat.map(|j| &cats[j]);
        let det = m.det.map(|i| &dets[i]);
        // The published size of a catalogue object, as it is, if it is large enough to see.
        let outline = |c: &Cat, x: f64, y: f64| -> Option<Glyph> {
            let a = c.diameter_arcmin.map(|d| d * 30.0 / spp).filter(|a| a * view.zoom >= 6.0 * ms_scale)?;
            Some(match (c.axis_ratio, c.angle.and_then(|pa| pixel_angle(sky, x, y, pa))) {
                (Some(q), Some(angle)) => Glyph::Ellipse { a, b: a * q, angle },
                _ => Glyph::Circle { r: a },
            })
        };
        // A detection that has one catalogue object near it, and a position that agrees with it (within 3 sigma), takes the
        // outline that the catalogue publishes for that object: the label says it is a match, and the table says how good.
        let trusted = m.link.as_ref().is_some_and(|l| l.confidence != "low");
        let from_catalogue = || cat.filter(|_| trusted).and_then(|c| outline(c, m.x, m.y));
        (m.glyph, m.basis) = match (m.class, det, cat) {
            (Class::Ambiguous, ..) => (Glyph::Diamond { half: screen(9.0) }, "ambiguous mark"),
            (Class::Detection, Some(d), _) => match from_catalogue() {
                Some(g) => (g, "outline published by the catalogue for the matched object"),
                None => {
                    let a = (ms_scale * d.fwhm.max(3.0)).max(screen(5.0));
                    let g = if d.ellipticity >= 0.05 {
                        Glyph::Ellipse { a, b: a * (1.0 - d.ellipticity), angle: d.angle }
                    } else {
                        Glyph::Circle { r: a }
                    };
                    (g, "FWHM and shape measured in the image")
                }
            },
            (Class::Catalogue, _, Some(c)) => match outline(c, m.x, m.y) {
                Some(g) => (g, "outline published by the catalogue"),
                None => {
                    (Glyph::Square { half: screen(7.0) }, "fixed mark: the catalogue gives no size that can be seen")
                }
            },
            _ => (Glyph::Square { half: screen(7.0) }, "fixed mark"),
        };
        // The text of the label.
        m.label = match (m.class, det, cat) {
            (Class::Detection, Some(d), Some(c)) => format!("{} ~ {}", d.name, c.name),
            (Class::Detection, Some(d), None) => d.name.clone(),
            (Class::Ambiguous, Some(d), _) => format!("{} ?", d.name),
            (Class::Ambiguous, None, Some(c)) => format!("? {}", c.name),
            (_, _, Some(c)) => c.name.clone(),
            _ => String::new(),
        };
        if cat.is_some() && m.class == Class::Catalogue {
            if pixel_value(m.x, m.y).is_some_and(|v| !v.is_finite()) {
                m.notes.push("the pixel at this position has no data".into());
            }
            m.notes.push(format!(
                "no source of {} sigma or more was measured within {:.2}\" of this position: it may be fainter than the \
                 image shows, blended, masked or not what the catalogue says; this is not evidence that it does not exist",
                o.threshold, match_radius
            ));
        }
        let in_image_edge = (m.x - 0.5).min(w + 0.5 - m.x).min(m.y - 0.5).min(h + 0.5 - m.y);
        if in_image_edge < EDGE {
            m.notes.push(format!("{in_image_edge:.1} pixels from the edge of the image: a source there may be cut"));
        }
    }

    lap("marks", &mut steps);
    // 5. Records and layout.
    // Both viewers place labels at the current zoom. A fixed layout for an
    // exported annotation has no effect on a viewer's marks.
    let mut by_importance: Vec<usize> = if on_object.is_some() { Vec::new() } else { (0..ms.len()).collect() };
    let rank = |m: &Mark| match m.class {
        Class::Ambiguous => 0,
        Class::Detection => 1,
        Class::Catalogue => 2,
    };
    by_importance.sort_by(|a, b| {
        let (ma, mb) = (&ms[*a], &ms[*b]);
        let snr = |m: &Mark| m.det.map_or(0.0, |i| dets[i].snr);
        rank(ma).cmp(&rank(mb)).then(snr(mb).total_cmp(&snr(ma))).then(ma.id.cmp(&mb.id))
    });
    let items: Vec<Item> = by_importance
        .iter()
        .map(|i| {
            let m = &ms[*i];
            let (cx, cy) = view.point(m.x, m.y);
            Item {
                id: m.id,
                centre: (cx, cy),
                reach: m.glyph.reach() * view.zoom,
                label: truncate(&m.label, LABEL_CHARS),
            }
        })
        .collect();
    // Every mark is an obstacle, in the order of importance.
    let labels = layout::place(&items, view.width() as f64, view.height() as f64, o.labels);
    let mut records: Vec<Record> = vec![];
    for m in &ms {
        let det = m.det.map(|i| &dets[i]);
        let cat = m.cat.map(|j| &cats[j]);
        let label = labels.get(&m.id);
        let mut r = Record {
            id: m.id,
            class: m.class,
            name: det.map(|d| d.name.clone()).or(cat.map(|c| c.name.clone())).unwrap_or_default(),
            label: m.label.clone(),
            kind: None,
            class_text: None,
            x: m.x,
            y: m.y,
            ra: m.pos.ra,
            dec: m.pos.dec,
            basis: if det.is_some() { "measured" } else { "catalogue" },
            error_arcsec: det.map(|d| d.error_pixels * spp),
            snr: det.map(|d| d.snr),
            flux: det.map(|d| d.flux),
            flux_error: det.map(|d| d.flux_error),
            fwhm_pixels: det.map(|d| d.fwhm),
            ellipticity: det.map(|d| d.ellipticity),
            angle_deg: det.map(|d| d.angle),
            mag: det.and_then(|d| d.mag),
            mag_error: det.and_then(|d| d.mag_error),
            catalogue_band: None,
            catalogue_mag_source: None,
            mag_from: det.filter(|d| d.mag.is_some()).and(mag_text.clone()),
            redshift: None,
            redshift_source: None,
            diameter_arcmin: None,
            axis_ratio: None,
            position_angle: None,
            sources: vec![],
            origin: m.cat.map(|j| saved.origin(j)).unwrap_or_default(),
            matched: None,
            group: m.group,
            group_rows: m.group_rows,
            group_positions: m.group_positions,
            members: m.members.clone(),
            flags: det.map(|d| d.flags.iter().map(|s| s.to_string()).collect()).unwrap_or_default(),
            glyph: m.glyph.clone(),
            mark_basis: m.basis,
            canvas: {
                let (cx, cy) = view.point(m.x, m.y);
                (cx, cy)
            },
            label_box: label.and_then(|l| l.as_ref().ok()).map(|l| l.area.clone()),
            label_missing: label.and_then(|l| l.as_ref().err().copied()),
            notes: m.notes.clone(),
        };
        let kind_word =
            |k: Option<Kind>| k.and_then(|k| serde_json::to_value(k).ok()).and_then(|v| v.as_str().map(String::from));
        if let (Some(c), None) = (cat, det) {
            r.kind = kind_word(c.kind);
            r.class_text = c.class.clone();
            r.mag = c.magnitude;
            r.catalogue_band = c.band.clone();
            r.catalogue_mag_source = c.magnitude_source.clone();
            r.mag_from = c.magnitude.map(|_| {
                format!(
                    "catalogue{}{}",
                    c.magnitude_source.as_ref().map_or(String::new(), |s| format!(" ({s})")),
                    c.band.as_ref().map_or(String::new(), |b| format!(", band {b}"))
                )
            });
            r.redshift = c.redshift;
            r.redshift_source = c.redshift_source.clone();
            r.diameter_arcmin = c.diameter_arcmin;
            r.axis_ratio = c.axis_ratio;
            r.position_angle = c.angle;
            r.sources = c.sources.clone();
            r.error_arcsec = c.error_arcsec;
        }
        if let (Some(c), Some(l)) = (cat, &m.link) {
            r.matched = Some(Matched {
                name: c.name.clone(),
                ra: c.pos.ra,
                dec: c.pos.dec,
                error_arcsec: c.error_arcsec,
                redshift_source: c.redshift_source.clone(),
                sources: c.sources.clone(),
                kind: kind_word(c.kind),
                class: c.class.clone(),
                diameter_arcmin: c.diameter_arcmin,
                redshift: c.redshift,
                magnitude: c.magnitude,
                band: c.band.clone(),
                magnitude_source: c.magnitude_source.clone(),
                separation_arcsec: l.separation_arcsec,
                separation_pixels: l.separation_pixels,
                sigma: l.sigma,
                chance: l.chance,
                confidence: l.confidence,
            });
        }
        if let Some(emit) = &mut on_object {
            emit(export::json_of(&r));
        } else {
            records.push(r);
        }
    }

    lap("labels and records", &mut steps);
    // 6. Write.
    // The report keeps the catalogue objects of the annotated area: with them it can be read back as a catalogue.
    let cats_in_view: Vec<Value> = if in_the_document && on_object.is_none() {
        order
            .iter()
            .filter(|i| {
                placed[**i as usize]
                    .is_some_and(|(x, y)| x >= bounds[0] && x <= bounds[1] && y >= bounds[2] && y <= bounds[3])
            })
            .map(|i| {
                let j = *i as usize;
                let mut v = cats[j].json();
                saved.origin(j).attach(&mut v);
                v
            })
            .collect()
    } else {
        vec![]
    };
    let counts = json!({
        "detections": ms.iter().filter(|m| m.class == Class::Detection).count(),
        "displayed_detections":ms.iter().filter(|m|m.det.is_some()).count(),
        "detections_with_one_catalogue_match": ms.iter().filter(|m| m.link.is_some()).count(),
        "catalogue_only": ms.iter().filter(|m| m.class == Class::Catalogue).count(),
        "ambiguous_marks": ms.iter().filter(|m| m.class == Class::Ambiguous).count(),
        "ambiguous_groups": pairing.groups,
        "displayed_ambiguous_groups":ms.iter().filter_map(|m|m.group).collect::<std::collections::BTreeSet<_>>().len(),
        "ambiguous_detections":ms.iter().filter(|m|m.group.is_some() && m.det.is_some()).count(),
        "ambiguous_catalogue_rows":ms.iter().filter(|m|m.group.is_some() && m.cat.is_some()).count(),
        "catalogue_objects_outside_the_picture": pairing.outside,
        "detections_measured_in_the_whole_image": source_count,
        "marks_not_shown_because_of_the_type_filter": hidden_by_type,
    });
    let mut notes_all = notes.clone();
    notes_all.push(format!(
        "A detection is measured in this image at {} sigma. A catalogue-only mark is a position that a catalogue lists where \
         nothing was detected. Ambiguity means several detections or catalogue records linked within {:.2}\". \
         Catalogue positions count distinct coordinate pairs at the comparison epoch. Several rows or positions can \
         describe one object. No mark says that something is new or unknown.",
        o.threshold, match_radius
    ));
    if hidden_by_type > 0 {
        notes_all.push(format!(
            "--type: {hidden_by_type} marks are not shown because they have no catalogue object of the types asked for as their \
             match or candidate. They are measured all the same; leave --type out to see them"
        ));
    }
    if let Some(n) = nodata_pixels {
        notes_all.push(format!("pixels of value {n} were taken as without data"));
    }
    let doc = json!({
        "schema": "astrocrab.annotate", "version": 1,
        "image": {
            "file": clean(&o.image), "sha256": if in_the_document && hash_image { Some(crate::identify::sha256(&o.image)?) } else { None }, "part": image.part, "plane": image.plane,
            "width": w, "height": h, "arcsec_per_pixel": round(spp, 5),
            "pixel_convention": "FITS: the centre of the first pixel is 1,1",
            "projection": image.header.text("CTYPE1").map(|t| clean(&t)),
        },
        "settings": {
            "detection_threshold_sigma": o.threshold, "min_size_pixels": o.min_size, "match_radius_arcsec": round(match_radius, 4),
            "wcs_error_arcsec": o.wcs_error, "wcs_error_note": "an assumption, not a measurement",
            "crop": {"x": [bounds[0] + 0.5, bounds[1] - 0.5], "y": [bounds[2] + 0.5, bounds[3] - 0.5]},
            "type_filter": o.kinds, "class_filter": o.show.iter().map(|c| c.word()).collect::<Vec<_>>(),
            "picture": {"zoom": view.zoom, "width": view.width(), "height": view.height(), "mark_scale": ms_scale,
                "origin": "upper left corner, y down; the centre of FITS pixel (x, y) is at ((x - x0) * zoom, (y1 - y) * zoom) with x0 and y1 the edges of the cropped area",
                "x0": view.x0, "y1": view.y1},
        },
        "catalogue": {"summary": catalogue,
            "complete": if incomplete {Some(false)} else if o.catalogue.is_some() || o.offline {None} else {Some(true)},
            "objects": cats_in_view},
        "counts": counts,
        "objects": if in_the_document { records.iter().map(export::json_of).collect::<Vec<_>>() } else { vec![] },
        "notes": notes_all,
    });

    if let Some(out) = capture {
        *out = Some(Captured {
            padding: nodata_pixels,
            margins,
            psf,
            doc,
            pixels: background_pixels,
            width: w as usize,
            height: h as usize,
        });
        return Ok(ExitCode::SUCCESS);
    }
    // The picture.
    let shown: Vec<Shown> = ms
        .iter()
        .map(|m| {
            let (cx, cy) = view.point(m.x, m.y);
            let z = view.zoom;
            let glyph = match &m.glyph {
                Glyph::Circle { r } => Glyph::Circle { r: r * z },
                Glyph::Ellipse { a, b, angle } => Glyph::Ellipse { a: a * z, b: b * z, angle: -angle },
                Glyph::Square { half } => Glyph::Square { half: half * z },
                Glyph::Diamond { half } => Glyph::Diamond { half: half * z },
            };
            let det = m.det.map(|i| &dets[i]);
            let cat = m.cat.map(|j| &cats[j]);
            Shown {
                id: m.id,
                class: m.class,
                name: det.map(|d| d.name.clone()).or(cat.map(|c| c.name.clone())).unwrap_or_default(),
                centre: (cx, cy),
                glyph,
                label: labels.get(&m.id).and_then(|l| l.as_ref().ok()).cloned(),
            }
        })
        .collect();
    if o.png.is_some() || o.svg.is_some() {
        let (pw, ph) = (view.width(), view.height());
        let under = if o.background == Background::Image {
            draw::background(&background_pixels, w as usize, h as usize, &view)
        } else {
            vec![[18, 18, 24]; pw * ph]
        };
        let canvas = draw::paint(under, pw, ph, &shown);
        if let Some(p) = &o.png {
            std::fs::write(p, canvas.png().map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        if let Some(p) = &o.svg {
            let bare = draw::paint(
                if o.background == Background::Image && pw * ph <= SVG_IMAGE_LIMIT {
                    draw::background(&background_pixels, w as usize, h as usize, &view)
                } else {
                    vec![[18, 18, 24]; pw * ph]
                },
                pw,
                ph,
                &[],
            );
            let png = (o.background == Background::Image && pw * ph <= SVG_IMAGE_LIMIT)
                .then(|| bare.png())
                .transpose()
                .map_err(|e| e.to_string())?;
            if o.background == Background::Image && png.is_none() {
                notes.push("the SVG has no image under the marks: the picture is too large to embed".into());
            }
            let about = format!(
                "astrocrab annotate of {}: green are detections, orange catalogue objects with no detection, magenta ambiguous marks. \
                 Points are those of the PNG: the centre of FITS pixel (x, y) is at ((x - {}) * {}, ({} - y) * {})",
                clean(&o.image),
                view.x0,
                view.zoom,
                view.y1,
                view.zoom
            );
            std::fs::write(p, draw::svg(pw, ph, &shown, png.as_deref(), "astrocrab annotate", &about))
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    let write = |p: &Path, text: String| std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()));
    if let Some(p) = &o.csv {
        write(p, export::csv(&records)?)?;
    }
    if let Some(p) = &o.siril {
        write(p, export::siril(&records)?)?;
    }
    let origin = interchange::Origin { file: &o.image, part: image.part, width: w as usize, height: h as usize };
    if let Some(p) = &o.ds9 {
        write(p, export::ds9(&records, &clean(&o.image), &origin))?;
    }
    if o.votable.is_some()
        || o.ecsv.is_some()
        || o.gnuastro.is_some()
        || matches!(o.format, Format::Votable | Format::Ecsv | Format::Gnuastro)
    {
        // One typed table for the three, so that units and nulls mean the same in each.
        let table = interchange::rows(&records);
        if let Some(p) = &o.votable {
            write(p, interchange::votable(&table, &origin))?;
        }
        if let Some(p) = &o.ecsv {
            write(p, interchange::ecsv(&table, &origin)?)?;
        }
        if let Some(p) = &o.gnuastro {
            write(p, interchange::gnuastro(&table, &origin))?;
        }
    }
    if let Some(p) = &o.report {
        write(p, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n")?;
    }
    let text = match o.format {
        Format::Table => summary(&doc) + &export::text(&records, o.limit),
        Format::Siril => export::siril(&records)?,
        Format::Csv => export::csv(&records)?,
        Format::Ds9 => export::ds9(&records, &clean(&o.image), &origin),
        Format::Votable => interchange::votable(&interchange::rows(&records), &origin),
        Format::Ecsv => interchange::ecsv(&interchange::rows(&records), &origin)?,
        Format::Gnuastro => interchange::gnuastro(&interchange::rows(&records), &origin),
        Format::Json => serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n",
    };
    {
        use std::io::Write;
        std::io::stdout().lock().write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    lap("writing", &mut steps);
    if verbose {
        for (name, t) in &steps {
            eprintln!("{name:<24} {:>9.1} ms", t.as_secs_f64() * 1000.0);
        }
    }
    if o.format != Format::Table || verbose {
        for n in &notes {
            eprintln!("note: {n}");
        }
    }
    Ok(if incomplete { ExitCode::from(3) } else { ExitCode::SUCCESS })
}

fn check_path(what: &str, p: &Path) -> Result<(), String> {
    if p.as_os_str().is_empty() || p.is_dir() {
        return Err(format!("--{what}: {} is not a file name", p.display()));
    }
    if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty())
        && !dir.is_dir()
    {
        return Err(format!("--{what}: the folder {} does not exist", dir.display()));
    }
    Ok(())
}

fn summary(doc: &Value) -> String {
    let (i, c, k) = (&doc["image"], &doc["counts"], &doc["catalogue"]["summary"]);
    let t = |v: &Value| v.to_string().trim_matches('"').to_string();
    let mut s = format!(
        "Image      {} ({} x {} pixels of {}\", first pixel is 1,1)\n",
        t(&i["file"]),
        t(&i["width"]),
        t(&i["height"]),
        t(&i["arcsec_per_pixel"])
    );
    let how = match k["mode"].as_str().unwrap_or("") {
        "offline" => "none asked (--offline)".to_string(),
        "file" => format!("file {} ({} rows)", t(&k["file"]), t(&k["objects_read"])),
        m => {
            let sv = &k["services"];
            let mut x = format!(
                "{m}: {} services asked once for the whole field, {} objects",
                sv["asked"].as_array().map_or(0, Vec::len),
                t(&sv["objects"])
            );
            if let Some(f) = sv["failed"].as_array().filter(|f| !f.is_empty()) {
                x.push_str(&format!("; {} DID NOT ANSWER: the list is incomplete", f.len()));
            }
            x
        }
    };
    s.push_str(&format!("Catalogue  {how}\n"));
    if k["mode"] == "file" {
        s.push_str("           Local catalogue only. No online requests.\n");
    }
    if doc["catalogue"]["complete"] == false {
        s.push_str("           Incomplete catalogue. Missing matches may reflect gaps in the input.\n");
    }
    for note in saved::gap_notes(&k["saved"]) {
        s.push_str(&format!("           {note}\n"));
    }
    if k["saved"]["selection"].is_object() {
        s.push_str("           Selected reference sample. Other rows may be absent.\n");
    }
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let many = |v: &Value, one: &str, more: &str| format!("{} {}", n(v), if n(v) == 1 { one } else { more });
    s.push_str(&format!(
        "Marks      {} ({} with one catalogue row within {}\", {} ambiguous), {} catalogue-only\n           {} in {}\n\n",
        many(&c["displayed_detections"], "detection", "detections"),
        t(&c["detections_with_one_catalogue_match"]),
        t(&doc["settings"]["match_radius_arcsec"]),
        t(&c["ambiguous_detections"]),
        t(&c["catalogue_only"]),
        many(&c["ambiguous_marks"], "ambiguous mark", "ambiguous marks"),
        many(&c["displayed_ambiguous_groups"], "group", "groups"),
    ));
    if n(&c["ambiguous_marks"]) > 0 {
        s.push_str(&format!(
            "Ambiguity  {} and {}. Multiple rows can describe one object.\n\n",
            many(&c["ambiguous_detections"], "measured detection", "measured detections"),
            many(&c["ambiguous_catalogue_rows"], "catalogue row", "catalogue rows")
        ));
    }
    s
}
