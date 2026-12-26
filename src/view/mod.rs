//! `astrocrab view`: one local HTML page to look at a FITS image, pick a source and see what is known about it. The method and
//! its limits are in docs/view.md.
pub(crate) mod grid;
pub(crate) mod merge;
#[cfg(feature = "desktop")]
mod native;
mod page;
mod png;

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
/// The most pixels that the picture inside the page may have. A larger image is shown in blocks.
const PICTURE_PIXELS: usize = 16_000_000;
const PICTURE_SIDE: usize = 16_384;
const MAX_JSON: u64 = 64 << 20;

#[derive(clap::Args)]
pub struct Options {
    /// FITS image (.fits, .fits.fz or .fits.gz). It is only read: nothing is ever written to it
    image: String,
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
    /// mag, band, z, diameter (arcmin), axis_ratio, angle, error_arcsec and source
    #[arg(long, value_name = "FILE")]
    catalogue: Option<PathBuf>,
    /// Ask the catalogue services once for the whole field before the page or the window is made. Without it nothing is asked,
    /// and neither the page nor the window ever asks anything by itself (the window asks only when you press Query). What did not answer is shown, and a missing object then means nothing
    #[arg(long, conflicts_with = "offline")]
    online: bool,
    /// Never ask anything, whatever is pressed: in the window the Query button is off. It cannot be given together with --online
    #[arg(long)]
    offline: bool,
    /// Join a point report saved by `astrocrab identify --report FILE.json` to this field: its records and what each service
    /// answered go to the source it was made for, or to its pixel. It is checked first to be of this same image and of a
    /// source or pixel found here; otherwise it is refused with the reason. Can be repeated
    #[arg(long = "identify", value_name = "JSON")]
    identify: Vec<PathBuf>,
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
    /// Show the picture in blocks of this many pixels each way, to make a smaller page [default: none, or the least that keeps
    /// the picture under 16 megapixels]. Positions are always those of the pixels of the file
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=64))]
    bin: Option<u16>,
    /// Threads to detect with. By default, all there are
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
}

/// Marks, width, height, pixels, scale, projection, sky grid, catalogue summary, counts and the reason there is no sky.
type Analysed =
    (Vec<Value>, usize, usize, Vec<f32>, Option<f64>, Option<String>, Option<grid::Grid>, Value, Value, Option<String>);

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

fn same_file(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (x.dev(), x.ino()) == (y.dev(), y.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = (x, y);
        std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(p, q)| p == q)
    }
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
    for (what, other) in
        o.catalogue.iter().map(|p| ("--catalogue", p)).chain(o.identify.iter().map(|p| ("--identify", p)))
    {
        if same_file(&out, other) {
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
fn write_page(out: &Path, text: &str) -> Result<(), String> {
    let name = out.file_name().map_or_else(|| "page".to_string(), |n| n.to_string_lossy().into_owned());
    let tmp = out.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, out).map_err(|e| {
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

/// The picture: blocks of `bin` pixels, the stretch of `annotate`, rows from the top (FITS y = height) and columns from x = 1.
struct Picture {
    bin: usize,
    width: usize,
    height: usize,
    png: Vec<u8>,
    /// Grey level and whether there is a value, for the window (rows from the top).
    grey: Vec<u8>,
    solid: Vec<bool>,
}

fn picture(pixels: &[f32], w: usize, h: usize, wanted: Option<u16>) -> Result<Picture, String> {
    let mut bin = usize::from(wanted.unwrap_or(1));
    while (w.div_ceil(bin)) * (h.div_ceil(bin)) > PICTURE_PIXELS || w.div_ceil(bin).max(h.div_ceil(bin)) > PICTURE_SIDE
    {
        bin += 1;
    }
    let (dw, dh) = (w.div_ceil(bin), h.div_ceil(bin));
    let tone = crate::cutout::picture::tone(pixels);
    let (mut grey, mut solid) = (vec![0u8; dw * dh], vec![false; dw * dh]);
    for j in 0..dh {
        // Display row j covers FITS rows (h - (j + 1) * bin, h - j * bin], that is, array rows from the bottom.
        let top = h.saturating_sub(j * bin);
        let bottom = h.saturating_sub((j + 1) * bin);
        for i in 0..dw {
            let (x0, x1) = (i * bin, ((i + 1) * bin).min(w));
            let (mut sum, mut n) = (0.0f64, 0u32);
            for row in bottom..top {
                for v in &pixels[row * w + x0..row * w + x1] {
                    if v.is_finite() {
                        sum += f64::from(*v);
                        n += 1;
                    }
                }
            }
            if n > 0
                && let Some(t) = &tone
            {
                grey[j * dw + i] = t.grey((sum / f64::from(n)) as f32);
                solid[j * dw + i] = true;
            }
        }
    }
    // The array is by rows from y = 1: display row 0 is the last one. `top` and `bottom` above are array rows from y = 1 too.
    let png = png::grey_alpha(dw, dh, &grey, &solid).map_err(|e| e.to_string())?;
    Ok(Picture { bin, width: dw, height: dh, png, grey, solid })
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
fn mark(o: &Value) -> Value {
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
        if !o[k].is_null() {
            m.insert(k.to_string(), o[k].clone());
        }
    }
    m.insert("position".into(), o["position"].clone());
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
    pub pixels: Vec<f32>,
    pub grey: Vec<u8>,
    pub solid: Vec<bool>,
    pub threads: usize,
    pub grid: Option<grid::Grid>,
    pub part: usize,
    pub steps: Vec<(&'static str, std::time::Duration)>,
    started: Instant,
    pub bin: usize,
}

fn build(o: &Options, verbose: bool) -> Result<Built, String> {
    let started = Instant::now();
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
    let image = fits::open(&o.image);
    let (marks, w, h, pixels, spp, wcs, sky_grid, catalogue, counts, no_sky): Analysed;
    let mut sha = None;
    let mut asked_at = None;
    match &image {
        Ok(im) => {
            let mut args: Vec<String> = vec![o.image.clone()];
            if o.catalogue.is_none() && !o.online {
                args.push("--offline".into());
            }
            if o.online {
                args.push("--online".into());
            }
            if let Some(c) = &o.catalogue {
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
            let cap = annotate::analyse(&options, verbose)?;
            lap("analysis (read, detect, pair)", &mut steps);
            let doc = &cap.doc;
            w = cap.width;
            h = cap.height;
            pixels = cap.pixels;
            marks = doc["objects"].as_array().map_or_else(Vec::new, |a| a.iter().map(mark).collect());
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
            let saved = o.catalogue.as_ref().map(|p| saved_list(p));
            let (failed, complete) = match (mode, &saved) {
                ("file", Some(Some((complete, f)))) => (f.clone(), Some(*complete)),
                ("file", _) => (vec![], None),
                _ => (failed, doc["catalogue"]["complete"].as_bool()),
            };
            catalogue = json!({
                "mode": mode,
                "file": o.catalogue.as_ref().map(|p| basename(&p.to_string_lossy())),
                "objects": k["objects_read"].as_u64().or(k["services"]["objects"].as_u64()),
                "asked": k["services"]["asked"], "failed": failed,
                "complete": complete, "at": asked_at,
                "radius_arcsec": k["services"]["query"]["radius_arcsec"],
                "match_radius_arcsec": doc["settings"]["match_radius_arcsec"],
                "threshold_sigma": doc["settings"]["detection_threshold_sigma"],
            });
            counts = doc["counts"].clone();
            no_sky = None;
            if !o.identify.is_empty() {
                sha = doc["image"]["sha256"].as_str().map(String::from);
            }
            let _ = &sha;
            // The document of annotate is dropped here: only the marks are kept.
            let _ = doc;
        }
        Err(e) => {
            if o.catalogue.is_some() || o.online || !o.identify.is_empty() {
                return Err(format!(
                    "{}: --catalogue, --online and --identify need a place in the sky, and {e}",
                    o.image
                ));
            }
            let mut data = detect::read_file(&o.image, None, threads).map_err(|_| format!("{}: {e}", o.image))?;
            w = data.width;
            h = data.height;
            pixels = data.pixels.clone();
            let mut frame = Frame {
                width: data.width,
                height: data.height,
                pixels: &mut data.pixels,
                gain: data.units.gain,
                saturation: data.units.saturation,
            };
            let found = detect::detect(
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
            )
            .map_err(|e| format!("{}: {e}", o.image))?;
            lap("reading and detection", &mut steps);
            marks = found
                .sources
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
            notes.push("This image has no usable place in the sky, so only pixels and detections are shown.".into());
        }
    }

    // 2. Saved point reports.
    let mut marks = marks;
    let mut reports: Vec<Value> = vec![];
    let mut pins: Vec<Value> = vec![];
    if !o.identify.is_empty() {
        let sha = sha.clone().ok_or("the image has no checksum")?;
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
            sha256: &sha,
            part: image.as_ref().map_or(0, |i| i.part),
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
            let verdict = read.and_then(|doc| merge::merge(&doc, &file, &field));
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

    // 3. The picture and the page.
    let pic = picture(&pixels, w, h, o.bin)?;
    if pic.bin > 1 {
        notes.push(format!(
            "The picture is shown in blocks of {0} x {0} pixels because the image is large. Positions are still those of the \
             pixels of the file.",
            pic.bin
        ));
    }
    let keep_values = pic.bin == 1 && w * h <= VALUES_UP_TO;
    let prefix = shell_word(&name).filter(|_| spp.is_some()).map(|n| format!("astrocrab identify {n} --pixel "));
    if spp.is_some() && prefix.is_none() {
        notes.push(
            "The file name has characters that cannot be copied safely into a command, so none is offered.".into(),
        );
    }
    let detections = marks.iter().filter(|m| m["measured"].is_object()).count();
    let data = json!({
        "version": 1, "astrocrab": env!("CARGO_PKG_VERSION"),
        "file": name, "width": w, "height": h, "arcsec_per_pixel": spp.map(|s| round(s, 5)), "projection": wcs,
        "no_sky": no_sky.map(|e| clean(&e.replace(&o.image, &name))),
        "picture": {"bin": pic.bin, "width": pic.width, "height": pic.height, "png": annotate::draw::base64(&pic.png)},
        "values": keep_values.then(|| values(&pixels)),
        "sky": sky_grid.as_ref().map(|g| json!({
            "nx": g.nx, "ny": g.ny, "ra0": g.ra0, "dra": g.dra, "dec": g.dec, "error_arcsec": round(g.error_arcsec, 5),
        })),
        "command": prefix, "catalogue": catalogue, "counts": counts, "detections": detections,
        "marks": marks, "pins": pins, "reports": reports, "notes": notes,
    });
    lap("picture and data", &mut steps);
    let part = image.as_ref().map_or(0, |i| i.part);
    Ok(Built {
        data,
        pixels,
        grey: pic.grey,
        solid: pic.solid,
        threads,
        grid: sky_grid,
        part,
        steps,
        started,
        bin: pic.bin,
    })
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let to_html = o.html || o.output.is_some() || o.no_open;
    #[cfg(feature = "desktop")]
    if !to_html {
        match native::unavailable(o.window) {
            None => {
                let b = build(o, verbose)?;
                return native::open(o, b, verbose);
            }
            Some(why) if o.window => return Err(format!("--window: no window, because {why}")),
            Some(why) => eprintln!("No window, because {why}. Writing the HTML page instead."),
        }
    }
    #[cfg(not(feature = "desktop"))]
    if o.window {
        return Err(
            "--window: this build has no window. Build with `--features desktop`, or use the HTML page (--html)".into(),
        );
    }
    let _ = to_html;
    let out = output_path(o)?;
    let b = build(o, verbose)?;
    let (name, data, steps, started) = (basename(&o.image), &b.data, &b.steps, b.started);
    let mut steps = steps.clone();
    let mut clock = Instant::now();
    let detections = data["detections"].as_u64().unwrap_or(0) as usize;
    let html = page::render(&name, env!("CARGO_PKG_VERSION"), data);
    write_page(&out, &html)?;
    steps.push(("writing", clock.elapsed()));
    clock = Instant::now();
    let _ = clock;
    let shown = std::fs::canonicalize(&out).unwrap_or_else(|_| out.clone());
    println!("{}", shown.display());
    eprintln!(
        "{} detections and {} catalogue marks in a page of {:.1} MB; {:.2} s{}",
        detections,
        data["marks"].as_array().map_or(0, Vec::len) - detections,
        html.len() as f64 / 1e6,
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

    #[test]
    fn the_picture_is_in_blocks_only_when_it_has_to_be_and_rows_start_at_the_top() {
        let (w, h) = (4usize, 3usize);
        // Row 0 of the array is FITS y = 1, the bottom: the last row of the picture
        let pixels: Vec<f32> = (0..w * h).map(|i| (i / w) as f32 * 100.0).collect();
        let p = picture(&pixels, w, h, None).unwrap();
        assert_eq!((p.bin, p.width, p.height), (1, 4, 3));
        let b = picture(&pixels, w, h, Some(2)).unwrap();
        assert_eq!((b.bin, b.width, b.height), (2, 2, 2));
    }
}
