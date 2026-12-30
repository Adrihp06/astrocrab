//! `astrocrab view`: one local HTML page to look at a FITS image, pick a source and see what is known about it. The method and
//! its limits are in docs/view.md.
mod counterparts;
mod depth;
mod evidence;
mod field_data;
mod footprints;
pub(crate) mod grid;
mod layers;
pub(crate) mod merge;
#[cfg(feature = "desktop")]
mod native;
mod page;
mod photometry;
mod png;
#[cfg(feature = "desktop")]
mod pointing;
mod raster;
mod scale;
use raster::Raster;
use scale::{Stats, Stretch};

use crate::annotate;
use crate::detect::{self, Frame, Settings};
use crate::fits;
use crate::model::clean;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

/// The pixel values are kept in the page up to this many pixels; beyond it the page shows no value.
const VALUES_UP_TO: usize = 1_000_000;
const MAX_JSON: u64 = 64 << 20;

#[derive(clap::Args, Clone)]
pub struct Options {
    /// FITS file, or a folder of FITS files in the desktop viewer. Original images are read only
    image: String,
    /// Compare a local FITS layer on this WCS. Inspect forced flux, local 5σ limits and evidence at detections. Repeatable
    #[arg(long, value_name = "FITS", conflicts_with = "tiles")]
    overlay: Vec<PathBuf>,
    /// Fetch a comparison layer, e.g. legacy:g, ps1:y or decaps:z. Sends the field centre and size. Repeatable
    #[arg(long, value_name="NAME:BAND", conflicts_with_all=["offline","tiles","session"])]
    survey: Vec<String>,
    /// Read visible FITS regions on demand in the desktop window (automatic from 32 million pixels per plane).
    /// Skips whole-field detection, catalogue overlays and processing
    #[arg(long, conflicts_with_all = ["html", "output", "no_open", "full"])]
    tiles: bool,
    /// Load the complete plane for desktop analysis, even on large images. Can require several GB of RAM
    #[arg(long, conflicts_with_all = ["html", "output", "no_open"])]
    full: bool,
    /// Restore a saved desktop session against this file or folder, checking file identity and sky position
    #[arg(long, value_name="JSON", conflicts_with_all=["online","part","html","no_open","output"])]
    session: Option<PathBuf>,
    /// FITS part (HDU), starting at 0. By default, use the first suitable image
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane in a cube, axis 3 varying fastest. A two-dimensional image has plane 1
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Where to write the page [default: NAME.view.html in the current folder]. The file is replaced if it is one of this
    /// command's pages; any other existing file, and any FITS image, is refused
    #[arg(short, long, value_name = "HTML")]
    output: Option<PathBuf>,
    /// Write the HTML page instead of opening the native window. This is the way to make a page to keep or share, and the way
    /// on a server without a screen. Implied by --output and --no-open
    #[arg(long)]
    html: bool,
    /// Open the native window or fail: no HTML page is written instead if there is no window (needs a build with the
    /// `desktop` feature and a screen). Without it, the window is the default of a desktop build with a screen
    #[arg(long, conflicts_with_all = ["html", "output", "no_open"])]
    window: bool,
    /// Write the page and do not open it. Without this option it is opened in your browser, unless this is a server without
    /// a display or CI, where it never is. The path is always printed
    #[arg(long)]
    no_open: bool,
    /// A catalogue saved before, to use instead of the services: the JSON of `astrocrab region --json` or of
    /// `annotate --report`, or a CSV with the columns ra and dec in degrees and, if there are, name, kind or type, class,
    /// mag, band, z, diameter (arcmin), axis_ratio, angle, error_arcsec and source.
    /// Repeat in the desktop window to start Field with multiple lists (implies --analyse)
    #[arg(long, value_name = "FILE")]
    catalogue: Vec<PathBuf>,
    /// Show the matches and per-service coverage of a saved field report. Rechecks the original file,
    /// slice, measured positions and catalogue associations. Works in the window and in offline HTML
    #[arg(long, value_name="JSON", conflicts_with_all=["catalogue","online","analyse","reference","index_dir","tiles","threshold","min_size","match_radius","wcs_error"])]
    field_report: Option<PathBuf>,
    /// Start the desktop Field workflow immediately. Use --catalogue for a local list
    /// and --online only to request public catalogues. No internet access by default
    #[arg(long, conflicts_with_all = ["html", "output", "no_open", "tiles", "session"])]
    analyse: bool,
    /// Fit to an overlapping FITS in the desktop viewer. Repeat for up to eight
    /// references with a trusted WCS in one coordinate frame. Implies --analyse
    #[arg(long,value_name="FITS",conflicts_with_all=["index_dir","html","output","no_open","tiles","session"])]
    reference: Vec<PathBuf>,
    /// Solve in the desktop viewer with local Astrometry.net indexes. Implies --analyse
    #[arg(long,value_name="DIR",conflicts_with_all=["html","output","no_open","tiles","session"])]
    index_dir: Option<PathBuf>,
    /// Ask catalogue services once for the whole field during analysis. By default the window asks only when you press
    /// Query, and the HTML page never makes requests. Missing replies are shown and can leave an object unexplained
    #[arg(long, conflicts_with = "offline")]
    online: bool,
    /// Extend --online to VizieR tables covering the field centre and registered VO
    /// cone services. May contact many additional servers. Implies desktop --analyse
    #[arg(long, requires="online",conflicts_with_all=["offline","html","output","no_open","tiles","session"])]
    all: bool,
    /// Disable catalogue queries. Copied and saved identify commands also use --offline. Conflicts with --online
    #[arg(long)]
    offline: bool,
    /// Join a point report saved by `astrocrab identify --report FILE.json` to this field: its records and what each service
    /// answered go to the source it was made for, or to its pixel. It is checked first to be of this same image and of a
    /// source or pixel found here; otherwise it is refused with the reason. Can be repeated
    #[arg(long = "identify", value_name = "JSON")]
    identify: Vec<PathBuf>,
    /// Overlay positive and negative footprints from deep --report on the matching file, HDU and plane
    #[arg(long, value_name = "JSON")]
    deep: Option<PathBuf>,
    /// Least signal to noise of a detection [default: 5]
    #[arg(long, value_name = "SIGMA")]
    threshold: Option<String>,
    /// Fewest connected pixels of a detection [default: 3]
    #[arg(long, value_name = "PIXELS")]
    min_size: Option<String>,
    /// A detection and a catalogue object closer than this are a match, in arcseconds [default: as in annotate]
    #[arg(long, value_name = "ARCSEC")]
    match_radius: Option<String>,
    /// Systematic error of the image's position in the sky, in arcseconds (1 sigma): an assumption [default: 0.5]
    #[arg(long, value_name = "ARCSEC")]
    wcs_error: Option<String>,
    /// Average N by N pixels for display only. By default, zoom reaches every original pixel
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=64))]
    bin: Option<u16>,
    /// Display only. Auto protects bright extended surfaces. ZScale fits the background, minmax spans all finite pixels
    #[arg(long, value_enum, conflicts_with = "session")]
    stretch: Option<Stretch>,
    /// ZScale contrast from 0.01 to 10 [default: 0.25]. Larger values narrow the interval
    #[arg(long,conflicts_with_all=["limits","session"])]
    contrast: Option<f64>,
    /// Display black and white levels in image units. Implies linear unless log or asinh was requested
    #[arg(long,value_name="BLACK,WHITE",value_parser=scale::limits,allow_hyphen_values=true,conflicts_with="session")]
    limits: Option<[f32; 2]>,
    /// Open on a one-based FITS position, X from the left and Y from the bottom. Defaults to 1:1 here
    #[arg(long,value_name="X,Y",value_parser=scale::pair,conflicts_with="session")]
    center: Option<[f64; 2]>,
    /// Initial physical screen pixels per image pixel, 0.001 to 128. Defaults to fitting the field
    #[arg(long, conflicts_with = "session")]
    zoom: Option<f64>,
    /// Threads for FITS reading and source measurement, including Query. By default, all available CPUs
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
}

impl Options {
    fn start_field(&self) -> bool {
        self.analyse || self.all || !self.reference.is_empty() || self.index_dir.is_some() || self.catalogue.len() > 1
    }

    fn display(&self) -> Stretch {
        self.stretch.unwrap_or(if self.limits.is_some() {
            Stretch::Linear
        } else if self.contrast.is_some() {
            Stretch::ZScale
        } else {
            Stretch::Auto
        })
    }

    fn validate_display(&self) -> Result<(), String> {
        if self.limits.is_some() && !matches!(self.display(), Stretch::Linear | Stretch::Log | Stretch::Asinh) {
            return Err("--limits expects a linear, log or asinh stretch".into());
        }
        if self.contrast.is_some_and(|c| !(0.01..=10.).contains(&c) || self.display() != Stretch::ZScale) {
            return Err("--contrast must be between 0.01 and 10 and applies only to zscale".into());
        }
        if self.zoom.is_some_and(|z| !(0.001..=128.).contains(&z)) {
            return Err("--zoom must be between 0.001 and 128".into());
        }
        Ok(())
    }
}

/// Marks, width, height, pixels, scale, projection, sky grid, catalogue summary, counts and the reason there is no sky.
type Analysed =
    (Vec<Value>, usize, usize, Vec<f32>, Option<f64>, Option<String>, Option<grid::Grid>, Value, Value, Option<String>);

fn detection_label(d: &Value) -> String {
    d["detection_status"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| count(d["detections"].as_u64().unwrap_or_default() as usize, "detection"))
}

fn count(n: usize, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn basename(p: &str) -> String {
    clean(&Path::new(p).file_name().map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned()))
}

fn stem(name: &str) -> String {
    let lower = name.to_lowercase();
    for e in [".fits.gz", ".fit.gz", ".fts.gz", ".fits.fz", ".fits", ".fit", ".fts", ".fz"] {
        if lower.ends_with(e) {
            return name[..name.len() - e.len()].to_string();
        }
    }
    name.to_string()
}

/// The path of the page, after checking that writing it cannot cost anyone a file.
fn output_path(o: &Options) -> Result<PathBuf, String> {
    let out = match &o.output {
        Some(p) => p.clone(),
        None => PathBuf::from(format!("{}.view.html", stem(&basename(&o.image)))),
    };
    if out.as_os_str().is_empty() || out.is_dir() {
        return Err(format!("--output: {} is not a file name", out.display()));
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty())
        && !dir.is_dir()
    {
        return Err(format!("--output: the folder {} does not exist", dir.display()));
    }
    fits::refuse_over_image("output", &o.image, &out)?;
    for (what, other) in o
        .catalogue
        .iter()
        .map(|p| ("--catalogue", p))
        .chain(o.identify.iter().map(|p| ("--identify", p)))
        .chain(o.overlay.iter().map(|p| ("--overlay", p)))
        .chain(o.deep.iter().map(|p| ("--deep", p)))
        .chain(o.field_report.iter().map(|p| ("--field-report", p)))
    {
        if fits::same_file(&out, other) {
            return Err(format!(
                "--output: {} is the file of {what}: this command never writes over its inputs",
                out.display()
            ));
        }
    }
    if let Ok(mut f) = std::fs::File::open(&out) {
        use std::io::Read;
        let mut head = vec![0u8; page::MARK.len()];
        let n = f.read(&mut head).unwrap_or(0);
        let ours = &head[..n] == page::MARK.as_bytes();
        let empty = f.metadata().map(|m| m.len() == 0).unwrap_or(false);
        if !ours && !empty {
            return Err(format!(
                "--output: {} exists and is not a page of this command: it is not replaced. Use another name",
                out.display()
            ));
        }
    }
    Ok(out)
}

/// Writes next to the destination and renames, so that a failure leaves the old page, and a link is replaced and not followed.
fn write_page(out: &Path, title: &str, data: &Value) -> Result<u64, String> {
    use std::io::{BufWriter, Write};
    let name = out.file_name().map_or_else(|| "page".to_string(), |n| n.to_string_lossy().into_owned());
    let tmp = out.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let file = std::fs::File::create_new(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let write = || -> std::io::Result<u64> {
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        page::render(&mut writer, title, env!("CARGO_PKG_VERSION"), data)?;
        writer.flush()?;
        Ok(writer.get_ref().metadata()?.len())
    };
    write().and_then(|len| std::fs::rename(&tmp, out).map(|()| len)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", out.display())
    })
}

/// Why this program does not open a browser by itself, if so.
fn headless() -> Option<&'static str> {
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    if set("CI") {
        return Some("this is CI");
    }
    if cfg!(all(unix, not(target_os = "macos"))) && !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        return Some("there is no display");
    }
    None
}

fn open(path: &Path) -> Result<(), String> {
    let mut c = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    // Not waited for: some openers stay until the browser closes.
    c.arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

/// A file name as one word of a shell, or nothing if it has what no word should carry.
pub fn shell_word(name: &str) -> Option<String> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return None;
    }
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '=' | ','));
    let name = if name.starts_with('-') { format!("./{name}") } else { name.to_string() };
    Some(if plain { name } else { format!("'{}'", name.replace('\'', "'\\''")) })
}

/// Whether a saved list (the JSON report of `annotate`) was complete when it was made, and which services did not answer.
fn saved_list(p: &Path) -> Option<(bool, Vec<Value>)> {
    if std::fs::metadata(p).ok()?.len() > MAX_JSON {
        return None;
    }
    let v: Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    let complete = v["catalogue"]["complete"].as_bool()?;
    let failed = v["catalogue"]["summary"]["services"]["failed"]
        .as_array()
        .map_or_else(Vec::new, |a| a.iter().map(|f| json!({"source": f["source"], "why": null})).collect());
    Some((complete, failed))
}

fn round(v: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (v * k).round() / k
}

fn values(pixels: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    for v in pixels {
        bytes.extend(v.to_le_bytes());
    }
    annotate::draw::base64(&bytes)
}

/// Numbers with the digits that mean something: a measurement has six, a position keeps its decimals.
fn compact(v: &mut Value, key: &str) {
    match v {
        Value::Number(n) => {
            if let Some(f) = n.as_f64().filter(|f| n.is_f64() && f.is_finite() && *f != 0.0) {
                let digits = if matches!(key, "ra" | "dec") { 8 } else { 6 };
                let scale = 10f64.powi(digits - 1 - f.abs().log10().floor() as i32);
                let r = match key {
                    "ra" | "dec" => (f * 1e8).round() / 1e8,
                    "x" | "y" => (f * 1e3).round() / 1e3,
                    _ => (f * scale).round() / scale,
                };
                if let Some(n) = serde_json::Number::from_f64(r) {
                    *v = Value::Number(n);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| compact(x, key)),
        Value::Object(o) => o.iter_mut().for_each(|(k, x)| compact(x, k)),
        _ => {}
    }
}

/// What the page keeps of a mark of `annotate`.
fn mark(mut o: Value) -> Value {
    let mut m = serde_json::Map::new();
    for k in [
        "id",
        "class",
        "name",
        "label",
        "kind",
        "catalogue_class",
        "measured",
        "magnitude",
        "redshift",
        "published_shape",
        "catalogue_sources",
        "catalogue_match",
        "ambiguity",
        "flags",
    ] {
        if let Some(value) = o.get_mut(k).filter(|v| !v.is_null()) {
            m.insert(k.to_string(), value.take());
        }
    }
    m.insert("position".into(), o["position"].take());
    m.insert(
        "mark".into(),
        json!({"shape": o["mark"]["shape"], "a": o["mark"]["a_pixels"], "b": o["mark"]["b_pixels"], "angle": o["mark"]["angle_deg"]}),
    );
    let mut v = Value::Object(m);
    compact(&mut v, "");
    v
}

/// Everything that is known of the image when the page or the window is made.
pub struct Built {
    pub data: Value,
    #[cfg(feature = "desktop")]
    large: Option<Box<native::large::Large>>,
    #[cfg(feature = "desktop")]
    pointing: Option<pointing::Hint>,
    #[cfg(feature = "desktop")]
    diffuse: Option<footprints::Layer>,
    /// The native viewer reuses this for live queries and selection exports.
    pub sha256: Option<String>,
    pub pixels: Vec<f32>,
    #[cfg(feature = "desktop")]
    stats: Stats,
    pub threads: usize,
    pub grid: Option<grid::Grid>,
    pub part: usize,
    pub plane: usize,
    pub image: Option<fits::Image>,
    pub parts: Vec<(usize, usize, usize, usize)>,
    pub steps: Vec<(&'static str, std::time::Duration)>,
    started: Instant,
    pub bin: usize,
}

fn command(o: &Options, name: &str, part: usize) -> Option<String> {
    shell_word(name).map(|n| {
        let offline = if o.offline { " --offline" } else { "" };
        let threads = o.threads.map_or_else(String::new, |t| format!(" --threads {t}"));
        let hdu = if o.part.is_some() || part > 0 { format!(" --part {part}") } else { String::new() };
        let plane = if o.plane != 1 { format!(" --plane {}", o.plane) } else { String::new() };
        let error = o
            .wcs_error
            .as_deref()
            .and_then(|v| crate::annotate::error(v).ok())
            .filter(|&v| v != 0.5)
            .map(|v| format!(" --wcs-error {v}"))
            .unwrap_or_default();
        format!("astrocrab identify {n}{offline}{threads}{hdu}{plane}{error} --pixel ")
    })
}

fn build(o: &Options, verbose: bool, for_page: bool, on_pixels: detect::OnPixels<'_>) -> Result<Built, String> {
    build_with_spare(o, verbose, for_page, on_pixels, Vec::new(), None)
}

fn build_with_spare(
    o: &Options,
    verbose: bool,
    for_page: bool,
    on_pixels: detect::OnPixels<'_>,
    spare: Vec<f32>,
    pinned: Option<fits::Opened>,
) -> Result<Built, String> {
    let started = Instant::now();
    // Avoid a second cone search when a native analysis is requested.
    let mut local = o.clone();
    if o.start_field() {
        local.online = false;
        local.all = false;
        local.analyse = true;
        local.catalogue.clear();
    }
    let mut field = field_data::read(&mut local)?;
    let o = &local;
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);
    let name = basename(&o.image);
    for (what, p) in o.catalogue.iter().map(|p| ("--catalogue", p)).chain(o.identify.iter().map(|p| ("--identify", p)))
    {
        if !p.is_file() {
            return Err(format!("{what}: {} is not a file", p.display()));
        }
    }
    let mut notes: Vec<String> = vec![];
    let mut steps: Vec<(&str, std::time::Duration)> = vec![];
    let mut clock = Instant::now();
    let mut lap = |n: &'static str, steps: &mut Vec<(&str, std::time::Duration)>| {
        steps.push((n, clock.elapsed()));
        clock = Instant::now();
    };

    // 1. The image and what is measured and listed in it. The pixels are read once, and the detection and the pairing are
    // those of `annotate`, which is called as it is.
    // Upgrading a region uses the descriptor that supplied the displayed pixels.
    let open = || match pinned {
        Some(file) => Ok(file),
        None => crabfits::open(&o.image).map_err(|e| format!("{}: {e}", o.image)),
    };
    #[cfg(feature = "desktop")]
    let automatic = !o.full && !o.html && !o.no_open && o.output.is_none();
    #[cfg(feature = "desktop")]
    let (file, origin) = if automatic {
        let (file, origin) = native::large::open(o)?;
        (file, Some(origin))
    } else {
        (open()?, None)
    };
    #[cfg(not(feature = "desktop"))]
    let file = open()?;
    let products: Vec<_> = file.parts().iter().map(|p| p.header.text("ACPROD")).collect();
    let parts: Vec<_> = (0..file.parts().len())
        .filter_map(|i| {
            if file.parts()[i].content() != crabfits::Content::Image {
                return None;
            }
            let im = file.image(i).ok()?;
            let [w, h, axes @ ..] = im.shape() else {
                return None;
            };
            Some((i, *w, *h, fits::plane_count(axes).ok()?))
        })
        .collect();
    let image = fits::image_at(&file, o.part, o.plane);
    #[cfg(feature = "desktop")]
    let pointing = if !for_page && image.is_err() && !o.offline {
        parts
            .iter()
            .find(|(i, ..)| o.part.is_none_or(|p| p == *i))
            .and_then(|&(i, w, h, _)| pointing::estimate(&file.parts()[i].header, w, h))
    } else {
        None
    };
    #[cfg(feature = "desktop")]
    if let Some(origin) = origin
        && let Some(part) = native::large::select(o, &file, image.as_ref().ok())
    {
        if for_page {
            return Err("Large FITS plane. Region reads need a desktop window. Use --html explicitly for full analysis with enough memory.".into());
        }
        return native::large::build(o, (file, origin), image, parts, part, started, threads);
    }
    let part;
    let mut detector_padding = None;
    let mut margins = detect::Margins::default();
    let mut psf = None;
    let (marks, w, h, pixels, spp, wcs, sky_grid, catalogue, counts, no_sky): Analysed;
    let sha;
    let mut asked_at = None;
    match &image {
        Ok(im) => {
            part = im.part;
            if let Some(why) = fits::display_notice(products[part].as_deref())
                && (o.online || !o.identify.is_empty() || o.deep.is_some())
            {
                return Err(why.into());
            }
            let mut args: Vec<String> = vec![o.image.clone()];
            if o.catalogue.is_empty() && !o.online {
                args.push("--offline".into());
            }
            if o.online {
                args.push("--online".into());
            }
            if let Some(c) = o.catalogue.first() {
                args.extend(["--catalogue".into(), c.to_string_lossy().into_owned()]);
            }
            for (flag, v) in [
                ("--threshold", &o.threshold),
                ("--min-size", &o.min_size),
                ("--match-radius", &o.match_radius),
                ("--wcs-error", &o.wcs_error),
            ] {
                if let Some(v) = v {
                    args.extend([flag.to_string(), v.clone()]);
                }
            }
            if let Some(t) = o.threads {
                args.extend(["--threads".into(), t.to_string()]);
            }
            let options = annotate::options_from(&args)?;
            if o.online {
                asked_at = Some(chrono::Utc::now().format("%Y-%m-%dT%H:%MZ").to_string());
            }
            let mut rows = Vec::new();
            let bind = field.is_some();
            let check_sources = &mut |found: &detect::Found, zero: Option<(f64, &'static str)>| {
                crate::field::check_measurements(field.as_mut().unwrap(), im, found, zero)
                    .map_err(|why| format!("--field-report: {why}"))
            };
            let input = annotate::ViewInput {
                file,
                check_sources: if bind { Some(check_sources) } else { None },
                image: im.clone(),
                spare,
                checksum: !for_page || !o.identify.is_empty() || o.deep.is_some() || bind,
                on_pixels,
                on_object: &mut |row| rows.push(mark(row)),
            };
            let cap = annotate::analyse_open(&options, verbose, Some(input))?;
            lap("analysis (read, detect, pair)", &mut steps);
            let doc = &cap.doc;
            notes.extend(
                doc["notes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| s.starts_with("Detection unavailable:"))
                    .map(str::to_owned),
            );
            w = cap.width;
            h = cap.height;
            detector_padding = cap.padding;
            margins = cap.margins;
            psf = cap.psf;
            pixels = cap.pixels;
            marks = rows;
            let centre = ((w as f64 + 1.0) / 2.0, (h as f64 + 1.0) / 2.0);
            let scale = crate::identify::scale(im.sky(), centre.0, centre.1);
            spp = Some(scale).filter(|s| s.is_finite() && *s > 0.0);
            wcs = doc["image"]["projection"].as_str().map(clean);
            sky_grid = match grid::build(im.sky(), w as f64, h as f64, spp.unwrap_or(1.0)) {
                Ok(g) => Some(g),
                Err(e) => {
                    notes.push(format!("The sky position of a pixel is not shown: {e}. Sources keep theirs."));
                    None
                }
            };
            lap("sky grid", &mut steps);
            let k = &doc["catalogue"]["summary"];
            let mode = match k["mode"].as_str() {
                Some("offline") | None => "offline",
                Some("file") => "file",
                Some("services") => "online",
                Some(_) => "file and online",
            };
            let failed: Vec<Value> = k["services"]["failed"]
                .as_array()
                .map_or_else(Vec::new, |a| a.iter().map(|f| json!({"source": f["source"], "why": f["why"]})).collect());
            // A saved list that is the report of `annotate` says if it was complete when it was made; any other file does not.
            let saved = o.catalogue.first().map(|p| saved_list(p));
            let (failed, complete) = match (mode, &saved) {
                ("file", Some(Some((complete, f)))) => (f.clone(), Some(*complete)),
                ("file", _) => (vec![], None),
                _ => (failed, doc["catalogue"]["complete"].as_bool()),
            };
            catalogue = json!({
                "mode": mode,
                "file": o.catalogue.first().map(|p| basename(&p.to_string_lossy())),
                "objects": k["objects_read"].as_u64().or(k["services"]["objects"].as_u64()),
                "asked": k["services"]["asked"], "failed": failed,
                "complete": complete, "at": asked_at,
                "radius_arcsec": k["services"]["query"]["radius_arcsec"],
                "match_radius_arcsec": doc["settings"]["match_radius_arcsec"],
                "threshold_sigma": doc["settings"]["detection_threshold_sigma"],
            });
            counts = doc["counts"].clone();
            no_sky = None;
            sha = doc["image"]["sha256"].as_str().map(String::from);
        }
        Err(e) => {
            if !o.catalogue.is_empty() && for_page || o.online || !o.identify.is_empty() || field.is_some() {
                return Err(format!(
                    "{}: --catalogue, --online and --identify need a place in the sky, and {e}",
                    o.image
                ));
            }
            let mut data = detect::read_plane(file, o.part, o.plane, threads, spare)
                .map_err(|why| format!("{}: {why}", o.image))?;
            part = data.part;
            w = data.width;
            h = data.height;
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
            let found = detect::display_sources(
                &mut frame,
                &Settings {
                    threshold: o.threshold.as_deref().map(annotate::sigmas).transpose()?.unwrap_or(5.0),
                    pixels: o
                        .min_size
                        .as_deref()
                        .map(|s| s.parse::<usize>().map_err(|e| e.to_string()))
                        .transpose()?
                        .unwrap_or(3),
                    fwhm: None,
                    threads,
                },
                products[part].as_deref(),
                true,
                &mut notes,
            )
            .map_err(|e| format!("{}: {e}", o.image))?;
            let sources = found.map(|f| f.sources).unwrap_or_default();
            pixels = data.pixels;
            lap("reading and detection", &mut steps);
            marks = sources
                .iter()
                .enumerate()
                .map(|(n, s)| {
                    json!({
                        "id": n + 1, "class": "detection", "name": format!("d{}", n + 1), "label": format!("d{}", n + 1),
                        "position": {"x": round(s.x, 3), "y": round(s.y, 3), "basis": "measured"},
                        "measured": {"snr": s.snr, "flux": s.flux, "flux_error": s.flux_error, "fwhm_pixels": s.fwhm,
                            "ellipticity": s.ellipticity, "angle_deg": s.angle, "error_pixels": round(s.error, 4)},
                        "flags": s.flags.words().collect::<Vec<_>>(),
                        "mark": {"shape": "circle", "a": round(s.fwhm.max(3.0), 3), "b": round(s.fwhm.max(3.0), 3), "angle": null},
                    })
                })
                .collect();
            spp = None;
            wcs = None;
            sky_grid = None;
            catalogue = json!({"mode": "offline"});
            counts = json!({"detections": marks.len()});
            no_sky = Some(e.clone());
            sha = if for_page && o.deep.is_none() { None } else { Some(crate::identify::sha256(&o.image)?) };
            notes.push("No supported sky coordinates. Positions are in FITS pixels.".into());
        }
    }

    let diffuse = o
        .deep
        .as_deref()
        .map(|path| {
            footprints::read(path, sha.as_deref().ok_or("the image has no checksum")?, part, o.plane, w, h)
                .map_err(|e| format!("--deep: {e}"))
        })
        .transpose()?;
    // 2. Saved point reports.
    let mut marks = marks;
    let mut reports: Vec<Value> = vec![];
    let mut pins: Vec<Value> = vec![];
    if !o.identify.is_empty() {
        let sha = sha.as_deref().ok_or("the image has no checksum")?;
        let detections: Vec<merge::Det> = marks
            .iter()
            .enumerate()
            .filter(|(_, m)| m["measured"].is_object())
            .map(|(i, m)| merge::Det {
                mark: i,
                name: m["name"].as_str().unwrap_or("").to_string(),
                x: m["position"]["x"].as_f64().unwrap_or(f64::NAN),
                y: m["position"]["y"].as_f64().unwrap_or(f64::NAN),
                position: Some(crate::geo::Position {
                    ra: m["position"]["ra"].as_f64().unwrap_or(f64::NAN),
                    dec: m["position"]["dec"].as_f64().unwrap_or(f64::NAN),
                })
                .filter(|p| p.ra.is_finite() && p.dec.is_finite()),
            })
            .collect();
        let field = merge::Field {
            sha256: sha,
            part,
            plane: o.plane,
            width: w as f64,
            height: h as f64,
            grid: sky_grid.as_ref(),
            detections: &detections,
        };
        for p in &o.identify {
            let file = basename(&p.to_string_lossy());
            let read = std::fs::metadata(p)
                .map_err(|e| e.to_string())
                .and_then(|m| {
                    if m.len() > MAX_JSON { Err("the file is too large for a report".to_string()) } else { Ok(()) }
                })
                .and_then(|()| std::fs::read(p).map_err(|e| e.to_string()))
                .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| format!("it is not JSON: {e}")));
            let verdict = read.and_then(|doc| {
                let im = image.as_ref().map_err(Clone::clone)?;
                merge::attach(&doc, &file, &field, im, &pixels)
            });
            match verdict {
                Ok((target, rep)) => match target {
                    merge::Target::Mark(i) => {
                        let list = marks[i]["reports"].as_array().cloned().unwrap_or_default();
                        marks[i]["reports"] = Value::Array(list.into_iter().chain([rep]).collect());
                        reports.push(json!({"file": file, "joined": true, "to": marks[i]["name"]}));
                    }
                    merge::Target::Pixel(x, y) => {
                        reports.push(json!({"file": file, "joined": true, "to": format!("pixel {x}, {y}")}));
                        pins.push(json!({"x": x, "y": y, "report": rep}));
                    }
                },
                Err(why) => {
                    eprintln!("{file} was not joined: {why}.");
                    notes.push(format!("{file} was not joined: {why}."));
                    reports.push(json!({"file": file, "joined": false, "why": why}));
                }
            }
        }
        lap("reports", &mut steps);
    }

    // Keep product provenance visible even when the file is opened on its
    // own, outside the process that wrote it.
    let product = products.get(part).and_then(Option::as_deref);
    if let Some(why) = fits::display_notice(product) {
        notes.push(why.into());
    }
    match product {
        Some("STACK") => notes.push("Stacked pixels. HDU 1 gives the input count at each position.".into()),
        Some("SOURCE") => notes.push("Unfiltered input pixels from the restoration file.".into()),
        _ => (),
    }
    // 3. The picture and the page.
    if let Some([x, y]) = o.center
        && (!(1.0..=w as f64).contains(&x) || !(1.0..=h as f64).contains(&y))
    {
        return Err(format!("--center lies outside the {w} x {h} image"));
    }
    let bin = usize::from(o.bin.unwrap_or(1));
    let stats = Stats::new(&pixels, w);
    let mapping = stats.mapping(o.display(), o.limits, o.contrast.unwrap_or(scale::CONTRAST));
    if bin > 1 {
        notes.push(format!(
            "Display averaged in blocks of {bin} x {bin} by --bin. Positions use the original FITS pixels."
        ));
    }
    let keep_values = bin == 1 && w * h <= VALUES_UP_TO;
    // Both viewers use this prefix, including the native selection JSON. Keep
    // an explicit network or thread limit when the command is run elsewhere.
    let prefix = (spp.is_some() && fits::display_notice(product).is_none()).then(|| command(o, &name, part)).flatten();
    if spp.is_some() && fits::display_notice(product).is_none() && prefix.is_none() {
        notes.push(
            "The file name has characters that cannot be copied safely into a command, so none is offered.".into(),
        );
    }
    let skipped = if fits::display_notice(product).is_some() {
        Some("Detection off")
    } else if notes.iter().any(|note| note.starts_with("Detection unavailable:")) {
        Some("Detection unavailable")
    } else {
        None
    };
    let field = field
        .map(|r| {
            field_data::join(
                r,
                image.as_ref().map_err(Clone::clone)?,
                sha.as_deref().ok_or("Missing FITS checksum")?,
                &mut marks,
            )
        })
        .transpose()
        .map_err(|why| format!("--field-report: {why}"))?;
    let detections = marks.iter().filter(|m| m["measured"].is_object()).count();
    let mut data = json!({
        "version": 1, "astrocrab": env!("CARGO_PKG_VERSION"),
        "file": name, "part": part, "plane": o.plane, "width": w, "height": h, "arcsec_per_pixel": spp.map(|s| round(s, 5)), "projection": wcs,
        "no_sky": no_sky.map(|e| clean(&e.replace(&o.image, &name))),
        "display":{"stretch":mapping.how,"limits":mapping.cuts,"contrast":o.contrast.unwrap_or(scale::CONTRAST),
        "center":o.center,"zoom":o.zoom},
        "point_wcs_error_arcsec":o.wcs_error.as_deref().and_then(|v|crate::annotate::error(v).ok()).unwrap_or(0.5),
        "command": prefix, "detections": detections, "detection_status":skipped, "notes": notes, "product":product,
    });
    // Move the existing rows into the document. Serialising them through json!
    // would build another complete copy of the field catalogue.
    data["catalogue"] = catalogue;
    data["counts"] = counts;
    if let Some(r) = field {
        field_data::attach(&mut data, r);
    }
    data["detector_margins"] = json!(margins);
    data["detector_psf"] = json!(psf);
    if let Some(pad) = detector_padding {
        data["detector_padding"] = json!(pad);
    }
    data["marks"] = Value::Array(marks);
    data["pins"] = Value::Array(pins);
    data["reports"] = Value::Array(reports);
    // The window consumes the pixels and the stretch directly. Only the standalone
    // page needs their portable representations, and can let go of the originals.
    let pixels = if for_page {
        if let Some(layer) = &diffuse {
            data["diffuse"] = serde_json::to_value(layer).map_err(|e| e.to_string())?;
        }
        layers::embed(&mut data, image.as_ref().ok(), o, threads, &pixels)?;
        data["values"] = if keep_values { Value::String(values(&pixels)) } else { Value::Null };
        data["picture"] = Raster { pixels: &pixels, w, h, bin, map: mapping }.page()?;
        drop(pixels);
        data["sky"] = sky_grid.as_ref().map_or(Value::Null, |g| json!({
            "nx": g.nx, "ny": g.ny, "ra0": g.ra0, "dra": g.dra, "dec": g.dec, "error_arcsec": round(g.error_arcsec, 5),
        }));
        vec![]
    } else {
        pixels
    };
    lap("picture and data", &mut steps);
    Ok(Built {
        data,
        #[cfg(feature = "desktop")]
        large: None,
        #[cfg(feature = "desktop")]
        pointing,
        #[cfg(feature = "desktop")]
        diffuse,
        plane: o.plane,
        image: image.ok(),
        parts,
        sha256: sha,
        pixels,
        #[cfg(feature = "desktop")]
        stats,
        threads,
        grid: sky_grid,
        part,
        steps,
        started,
        bin,
    })
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    o.validate_display()?;
    layers::sources(o)?;
    let to_html = o.html || o.output.is_some() || o.no_open;
    if o.catalogue.len() > 1 && (to_html || o.session.is_some() || o.tiles) {
        return Err("Multiple --catalogue files need a full desktop Field analysis. For HTML run field --report field.json, then view --field-report field.json --html.".into());
    }
    if o.deep.is_some() && Path::new(&o.image).is_dir() {
        return Err("select one FITS file to match the --deep report".into());
    }
    if (o.start_field() || o.field_report.is_some()) && Path::new(&o.image).is_dir() {
        return Err("select one FITS file to start an analysis or load a field report".into());
    }
    let desktop =
        o.window || o.tiles || o.full || o.session.is_some() || o.start_field() || Path::new(&o.image).is_dir();
    if desktop && to_html {
        return Err("a folder or session needs the desktop window. Choose a single file for HTML".into());
    }
    #[cfg(feature = "desktop")]
    if !to_html {
        // Requiring a window does not grant permission to open one in CI.
        // Only the explicit --window switch opts into that behaviour.
        match native::unavailable(o.window) {
            None => return native::open(o, verbose),
            Some(why) if desktop => return Err(format!("--window: no window, because {why}")),
            Some(why) => eprintln!("No window, because {why}. Writing the HTML page instead."),
        }
    }
    #[cfg(not(feature = "desktop"))]
    if desktop {
        return Err(
            "--window: this build has no window. Build with `--features desktop`, or use the HTML page (--html)".into(),
        );
    }
    let _ = to_html;
    let out = output_path(o)?;
    let b = build(o, verbose, true, None)?;
    let (name, data, steps, started) = (basename(&o.image), &b.data, &b.steps, b.started);
    let mut steps = steps.clone();
    let clock = Instant::now();
    let detections = data["detections"].as_u64().unwrap_or(0) as usize;
    let title = if b.parts.len() > 1 || b.parts.iter().any(|e| e.3 > 1) || b.part != 0 {
        format!("{name} · HDU {} · Plane {}", b.part, b.plane)
    } else {
        name
    };
    let size = write_page(&out, &title, data)?;
    steps.push(("writing", clock.elapsed()));
    let shown = std::fs::canonicalize(&out).unwrap_or_else(|_| out.clone());
    println!("{}", shown.display());
    eprintln!(
        "{} and {} in a page of {:.1} MB, {:.2} s{}",
        detection_label(data),
        if let Some(n) = data["field"]["counts"]["records"].as_u64() {
            format!(
                "{} · {}",
                count(n as usize, "catalogue record"),
                count(data["marks"].as_array().map_or(0, Vec::len) - detections, "catalogue-only mark")
            )
        } else {
            count(data["marks"].as_array().map_or(0, Vec::len) - detections, "catalogue mark")
        },
        size as f64 / 1e6,
        started.elapsed().as_secs_f64(),
        if b.bin > 1 { format!("; picture in blocks of {0} x {0}", b.bin) } else { String::new() }
    );
    if verbose {
        for (n, t) in &steps {
            eprintln!("{n:<30} {:>9.1} ms", t.as_secs_f64() * 1000.0);
        }
    }
    if o.no_open {
        return Ok(ExitCode::SUCCESS);
    }
    match headless() {
        Some(why) => {
            eprintln!("Not opened, because {why}. Open the file in a browser, or copy it to a computer that has one.")
        }
        None => {
            if let Err(e) = open(&shown) {
                eprintln!("Could not open the browser ({e}). Open the file by hand.");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_marks_match_the_complete_report_without_a_second_copy_of_the_field() {
        let name = "site/sky.fits";
        for extra in [vec!["--offline"], vec!["--catalogue", "tests/samples/annotate_controls.csv"]] {
            let args = [name, "--threads", "1"].into_iter().chain(extra).map(String::from).collect::<Vec<_>>();
            let o = annotate::options_from(&args).unwrap();
            let mut reference = annotate::analyse(&o, false).unwrap();
            let Value::Array(objects) = reference.doc["objects"].take() else { panic!("no objects") };
            let expected: Vec<_> = objects.into_iter().map(mark).collect();
            assert!(expected.len() >= 72);
            let (file, image) = fits::open_with_pixels(name).unwrap();
            let mut rows = vec![];
            let input = annotate::ViewInput {
                file,
                image,
                checksum: true,
                spare: Vec::new(),
                on_pixels: None,
                check_sources: None,
                on_object: &mut |object| rows.push(mark(object)),
            };
            let actual = annotate::analyse_open(&o, false, Some(input)).unwrap();
            assert_eq!(rows, expected);
            assert_eq!(actual.doc["objects"], json!([]));
            assert_eq!(actual.doc["catalogue"]["objects"], json!([]));
            assert_eq!(actual.doc["counts"], reference.doc["counts"]);
            assert_eq!(actual.doc["image"], reference.doc["image"]);
        }
    }

    #[test]
    fn a_file_name_is_one_word_of_a_shell_or_nothing() {
        assert_eq!(shell_word("sky.fits").as_deref(), Some("sky.fits"));
        assert_eq!(shell_word("my image.fits").as_deref(), Some("'my image.fits'"));
        assert_eq!(shell_word("it's.fits").as_deref(), Some("'it'\\''s.fits'"));
        assert_eq!(shell_word("$(x);`y`.fits").as_deref(), Some("'$(x);`y`.fits'"));
        assert_eq!(shell_word("-x.fits").as_deref(), Some("./-x.fits"));
        assert_eq!(shell_word("a\nb.fits"), None);
        assert_eq!(shell_word("a\u{1b}[2J.fits"), None);
        assert_eq!(shell_word(""), None);
    }

    #[test]
    fn the_default_name_comes_from_the_file_name_without_its_folder_or_extension() {
        assert_eq!(stem(&basename("/home/someone/data/photo.fits.gz")), "photo");
        assert_eq!(stem(&basename("deep/M31.FITS")), "M31");
        assert_eq!(stem("plain"), "plain");
    }

    #[test]
    fn numbers_keep_the_digits_that_mean_something() {
        let mut v =
            json!({"ra": 150.105698123456, "x": 50.2634567, "measured": {"flux": 0.19413573341, "snr": 12.1234567891}});
        compact(&mut v, "");
        assert_eq!(v["ra"], 150.10569812);
        assert_eq!(v["x"], 50.263);
        assert_eq!(v["measured"]["flux"], 0.194136);
        assert_eq!(v["measured"]["snr"], 12.1235);
    }
}
