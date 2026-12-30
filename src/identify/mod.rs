//! `astrocrab identify`: what is at one pixel of a FITS image. The method and its limits are in docs/identify.md.
pub(crate) mod measure;
mod sky;

use crate::cutout;
use crate::fits;
use crate::geo::{Observatory, Position};
use crate::model::{Kind, clean};
use crate::report::{self, Context};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

pub use sky::{Query, ask, ask_with, replay, services};

/// Pixels from the edge where a measurement is not to be trusted without a look.
const EDGE: f64 = 5.0;

#[derive(clap::Args)]
pub struct Options {
    /// FITS image that knows its place in the sky (.fits, .fits.fz or .fits.gz)
    image: String,
    /// FITS part (HDU), starting at 0. By default, use the first suitable image
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane in a cube, axis 3 varying fastest. A two-dimensional image has plane 1
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Pixel to identify: X then Y, decimals allowed. By default the centre of the first pixel is 1,1, as in the FITS
    /// standard. See --origin
    #[arg(long, num_args = 2, value_names = ["X", "Y"], required_unless_present = "ds9", conflicts_with = "ds9", allow_negative_numbers = true)]
    pixel: Vec<f64>,
    /// Instead of --pixel, click on the source in a running DS9 that shows this image: the pixel is asked of DS9 through XPA
    /// (`xpaget DS9 iexam`). Give the name of the viewer (`ds9 -title NAME`) if several are running. It checks that DS9 shows this
    /// file and part, no block factor and the same frame after the click; Escape in DS9 cancels. Needs `xpaget`. See docs/interchange.md
    #[arg(long, num_args = 0..=1, value_name = "NAME", default_missing_value = "")]
    ds9: Option<String>,
    /// Seconds to wait for the click in DS9
    #[arg(long, default_value_t = 300, value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..=86400))]
    ds9_wait: u32,
    /// Number of the first pixel in --pixel: 1 as in the FITS standard (the centre of the first pixel is 1,1); 0 for
    /// zero-based array indices, as in NumPy. Check the convention of the program that gave you the pixel
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=1))]
    origin: u8,
    /// Sources within this many pixels of the pixel are candidates for what it shows
    #[arg(long, default_value_t = 3.0, value_name = "PIXELS", value_parser = radius)]
    search: f64,
    /// Threads for reading the FITS window and measuring its sources. By default, all available CPUs
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Systematic error of the image's position in the sky, in arcseconds (1 sigma), added to the measured one. This is
    /// an assumption, not a measurement
    #[arg(long, default_value_t = 0.5, value_name = "ARCSEC", value_parser = error)]
    wcs_error: f64,
    /// When the image was taken, UTC, if it does not say so itself. It is reported as supplied by you, not as read from
    /// the file, and it replaces the date of the header if there is one. Asteroids depend on it
    #[arg(long)]
    date: Option<DateTime<Utc>>,
    /// IAU code of the observatory, or of the nearest one [default: the keyword OBSCODE or MPCCODE, or 500]
    #[arg(long)]
    observatory: Option<Observatory>,
    /// Show only these kinds. Every source is still asked and the verdict does not change
    #[arg(long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,
    /// Extend this one position to VizieR and registered VO cone services, as in look --all.
    /// Slow. Only the nearest candidate from each additional table is kept
    #[arg(long, conflicts_with_all=["offline","replay"])]
    all: bool,
    /// Do not ask any service: only measure the image. The report says that the sky was not asked
    #[arg(long, conflicts_with = "replay")]
    offline: bool,
    /// Read the sky answer from a file written by `astrocrab look --json` instead of asking, without any network
    #[arg(long, value_name = "FILE")]
    replay: Option<PathBuf>,
    /// Write a report (.html, .md or .json, by the name). Can be repeated
    #[arg(long, value_name = "PATH")]
    report: Vec<PathBuf>,
    /// Also write the picture of `astrocrab cutout` for this place: your image next to a survey (.png)
    #[arg(long, value_name = "PNG")]
    cutout: Option<PathBuf>,
    /// Side of that picture, in arcseconds
    #[arg(long, default_value_t = 60.0, value_name = "ARCSEC", value_parser = side)]
    cutout_size: f64,
    /// Write the report as JSON on the standard output instead of text
    #[arg(long)]
    json: bool,
}

fn radius(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (0.5..=50.0).contains(x)).ok_or("expected a number of pixels from 0.5 to 50".into())
}

fn error(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|x: &f64| x.is_finite() && (0.0..=60.0).contains(x))
        .ok_or("expected 0 to 60 arcseconds".into())
}

fn side(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (5.0..=600.0).contains(x)).ok_or("expected a number from 5 to 600".into())
}

/// Arcseconds that a pixel takes where it is: the square root of its area.
pub(crate) fn scale(sky: &crabfits::Sky, x: f64, y: f64) -> f64 {
    sky.arcsec_per_pixel(x, y)
}

pub(crate) fn sha256(path: &str) -> Result<String, String> {
    sha256_checked(path, || Ok(()))
}

/// Allow a viewer to cancel a large file read between blocks.
pub(crate) fn sha256_checked(path: &str, mut check: impl FnMut() -> Result<(), String>) -> Result<String, String> {
    use std::io::Read;
    check()?;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("{path}: {e}"))?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
        check()?;
    }
    Ok(ctx.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

fn header_text(h: &crabfits::Header, keys: &[&str]) -> Value {
    keys.iter().find_map(|k| h.text(k).map(|t| clean(&t)).filter(|t| !t.is_empty())).map_or(Value::Null, Value::from)
}

/// What the header says, and what it does not.
fn image_section(path: &str, image: &fits::Image, spp: f64) -> Result<Value, String> {
    let h = &image.header;
    let exposure = h.float("EXPTIME").ok().flatten().or(h.float("EXPOSURE").ok().flatten());
    let date = match (image.date, fits::date_key(h)) {
        (Some(d), Some(k)) => json!({"utc": d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true), "source": k,
            "meaning": "middle of the exposure"}),
        _ => json!({"utc": null, "source": null, "meaning": null}),
    };
    let projection = h.text("CTYPE1").map(|t| clean(&t)).unwrap_or_default();
    Ok(json!({
        "file": clean(path), "sha256": sha256(path)?, "part": image.part, "plane": image.plane,
        "width": image.width as u64, "height": image.height as u64, "arcsec_per_pixel": (spp * 1e4).round() / 1e4,
        "date": date, "exposure_s": exposure,
        "filter": header_text(h, &["FILTER", "FPA.FILTERID", "FILTNAM", "FILTER1"]),
        "telescope": header_text(h, &["TELESCOP"]), "instrument": header_text(h, &["INSTRUME"]),
        "observatory_header": header_text(h, &["OBSERVAT", "OBSCODE", "MPCCODE"]),
        "wcs": {"projection": projection},
    }))
}

fn observatory(o: &Options, image: &fits::Image) -> (Observatory, String) {
    if let Some(c) = o.observatory {
        return (c, "option".into());
    }
    for key in ["OBSCODE", "MPCCODE"] {
        if let Some(c) = image.header.text(key).and_then(|t| t.trim().parse::<Observatory>().ok()) {
            return (c, format!("header {key}"));
        }
    }
    (Observatory::EARTH_CENTRE, "default: centre of the Earth, asteroids may be arcseconds off".into())
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    report::check_paths(&o.report)?;
    for (what, p) in o.report.iter().map(|p| ("report", p)).chain(o.cutout.iter().map(|p| ("cutout", p))) {
        fits::refuse_over_image(what, &o.image, p)?;
        if let Some(r) = &o.replay {
            fits::refuse_over_input(what, r, p)?;
        }
    }
    let place = |e: String| format!("{}: {e}", o.image);
    let (file, image) = fits::open_at(&o.image, o.part, o.plane)?;
    fits::require_science(&image.header, &o.image)?;
    if o.ds9.is_some() && file.image(image.part).is_ok_and(|im| im.shape().iter().skip(2).any(|n| *n > 1)) {
        return Err("DS9 cannot verify which cube plane was clicked. Use --plane and --pixel".into());
    }
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);
    let file = file.threads(threads);
    let mut picked = None;
    let (given_x, given_y, origin) = match &o.ds9 {
        Some(name) => {
            // The image has been read: DS9 is checked against it, then asked for the click. A pixel from DS9 is a FITS pixel.
            let say = |t: &str| eprintln!("{t}");
            let p = crate::ds9::pick(
                Some(name.as_str()).filter(|n| !n.is_empty()),
                &o.image,
                &image,
                std::time::Duration::from_secs(u64::from(o.ds9_wait)),
                &say,
            )
            .map_err(|e| match e {
                crate::ds9::Error::Cancelled(m) => m,
                crate::ds9::Error::Failed(m) => place(m),
            })?;
            let xy = (p.x, p.y);
            picked = Some(p);
            (xy.0, xy.1, 1u8)
        }
        None => (o.pixel[0], o.pixel[1], o.origin),
    };
    let fits_pixel = (given_x + f64::from(1 - origin), given_y + f64::from(1 - origin));
    let (x, y) = fits_pixel;
    if !x.is_finite() || !y.is_finite() {
        return Err("the pixel is not a number".into());
    }
    let first = if origin == 1 { "1,1" } else { "0,0" };
    if !(0.5..image.width + 0.5).contains(&x) || !(0.5..image.height + 0.5).contains(&y) {
        let lo = f64::from(origin) - 0.5;
        return Err(place(format!(
            "pixel {given_x},{given_y} is outside the image ({} x {} pixels; with the first pixel as {first}, x is from {} \
             to {} and y from {} to {})",
            image.width,
            image.height,
            lo,
            lo + image.width,
            lo,
            lo + image.height
        )));
    }
    let sky = image.sky();
    let (ra, dec) = sky.to_sky(x, y);
    let clicked = Position::new(ra, dec).map_err(|e| place(format!("the image's WCS gives no position here: {e}")))?;
    let spp = scale(sky, x, y);
    if !spp.is_finite() || spp <= 0.0 {
        return Err(place("the image's WCS has no pixel scale here: it is singular".into()));
    }
    // A transform that does not invert cannot be trusted for anything below.
    let roundtrip = sky.to_pixel(ra, dec).map(|(a, b)| (a - x).hypot(b - y));
    match roundtrip {
        Some(r) if r < 1e-3 => {}
        Some(r) => {
            return Err(place(format!("the image's WCS does not invert: the pixel comes back {r:.4} pixel away")));
        }
        None => return Err(place("the image's WCS does not invert: the position has no pixel".into())),
    }
    let mut image_json = image_section(&o.image, &image, spp).map_err(place)?;
    image_json["wcs"]["roundtrip_pixels"] = json!(roundtrip.unwrap_or(f64::NAN));
    let mut warnings: Vec<String> = vec![];
    let edge = (x - 0.5).min(image.width + 0.5 - x).min(y - 0.5).min(image.height + 0.5 - y);
    if edge < EDGE {
        warnings.push(format!(
            "the pixel is {edge:.1} pixels from the edge: a source there may be cut and its position biased"
        ));
    }
    if !(0.01..=100.0).contains(&spp) {
        warnings.push(format!("the pixel scale is {spp:.4} arcseconds: check that the WCS is right"));
    }
    let mut request = json!({
        "given": {"x": given_x, "y": given_y, "origin": origin, "origin_text": first},
        "fits": {"x": x, "y": y}, "sky": clicked, "warnings": warnings,
    });

    if let Some(p) = &picked {
        request["picked_in_ds9"] = json!({"viewer": clean(&p.viewer), "frame": clean(&p.frame), "file": clean(&p.file),
            "event": clean(&p.event), "checks": p.checks.iter().map(|c| clean(c)).collect::<Vec<_>>(),
            "coordinates": "image: the centre of the first pixel is 1,1",
            "note": "the pixel is where you clicked, not a source: the source is the measurement below"});
    }
    let measured = measure::measure(&file, &image, x, y, spp, o.search, threads);
    // Release the inflated source before the lookup unless a cutout still needs it.
    let picture = o.cutout.as_ref().map(|to| (to, file));
    let (measurement, source) = match measured {
        Ok(m) => (m.json, m.source),
        Err(e) => (
            json!({"status": "unavailable", "summary": format!("no source could be measured: {e}"), "source": null,
                "candidates": [], "neighbours": [], "notes": [format!("The sky was asked at the pixel itself: {e}")]}),
            None,
        ),
    };

    // Where the question goes: the measured centre only if there is one source and no doubt about which.
    let (pos, err, basis) = match &source {
        Some(s) => (s.position, s.error_arcsec(spp, o.wcs_error), "the centre measured in the image"),
        None => (
            clicked,
            (0.5 * spp).hypot(o.wcs_error),
            "the centre of the pixel that was given: no single source was measured",
        ),
    };
    let date = o.date.or(image.date);
    let date_source = match (o.date, image.date) {
        (Some(_), None) => "supplied with --date: the header has no date",
        (Some(_), Some(_)) => "supplied with --date: it replaces the date of the header",
        (None, Some(_)) => "image header",
        _ => "none",
    };
    if let Some(d) = o.date {
        image_json["date"]["supplied"] = json!({"utc": d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "source": "--date", "meaning": "as given by the user, taken as the time of the observation"});
    }
    let (obs, obs_source) = observatory(o, &image);
    let (ctx_sky, why, outcome, unanswered) = if o.offline {
        (report::Sky::NotAsked, Some("--offline".to_string()), None, false)
    } else if let Some(file) = &o.replay {
        let (outcome, note) = replay(file, pos)?;
        (report::Sky::Replayed, Some(note), Some(outcome), false)
    } else {
        let q = sky::Query { pos, error: err, date, observatory: obs, kinds: o.kinds.clone() };
        let (outcome, unanswered) = sky::search(&q, verbose, o.all)?;
        (report::Sky::Asked, None, Some(outcome), unanswered)
    };
    // What the Solar System services said, and for which night. A replayed answer is of the night it was asked.
    let answer_date =
        outcome.as_ref().and_then(|v| v["date"].as_str()).and_then(|d| DateTime::parse_from_rfc3339(d).ok());
    let same_night = match (date, answer_date) {
        (Some(d), Some(a)) => (d - a.with_timezone(&Utc)).num_seconds().abs() <= 60,
        _ => false,
    };
    let solar_system_asked = match ctx_sky {
        report::Sky::Asked => date.is_some(),
        report::Sky::Replayed => same_night,
        report::Sky::NotAsked => false,
    };
    let solar_text = match ctx_sky {
        report::Sky::NotAsked => "not asked: --offline".to_string(),
        report::Sky::Replayed if same_night => format!(
            "not asked now; the replayed answer was asked for {}, the date of this query",
            answer_date.map_or(String::new(), |a| a.to_rfc3339())
        ),
        report::Sky::Replayed => format!(
            "not asked now; the replayed answer was asked for {}, which is not the date of this image ({}): its Solar System results are not used",
            answer_date.map_or("an unknown date".into(), |a| a.to_rfc3339()),
            date.map_or("none".into(), |d| d.to_rfc3339())
        ),
        report::Sky::Asked => match (o.date, image.date) {
            (Some(_), _) => "asked now, with the date supplied with --date".into(),
            (None, Some(_)) => "asked now, with the date of the image header".into(),
            _ => "not asked: no date".into(),
        },
    };
    let query = json!({
        "position": pos, "basis": if source.is_some() { "measured" } else { "requested_pixel" }, "basis_text": basis,
        "error_arcsec": (err * 1e4).round() / 1e4, "wcs_error_arcsec": o.wcs_error,
        "date": date.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)), "date_source": date_source,
        "observatory": format!("{} ({obs_source})", obs.code()),
        "solar_system": solar_text,
        "sent": match ctx_sky {
            report::Sky::NotAsked => "no: --offline",
            report::Sky::Replayed => "no: replayed answer, nothing was asked now",
            report::Sky::Asked => "yes",
        },
    });
    let ctx = Context {
        sky: ctx_sky,
        why,
        solar_system_asked,
        query: Some(pos),
        clicked: Some(clicked),
        measured: source.as_ref().map(|s| s.position),
    };

    let cutout = picture.map(|(to, file)| {
        let online = !o.offline && o.replay.is_none();
        match cutout::compare_open(Some((file, image.part, image.plane)), &o.image, pos, o.cutout_size, online, to) {
            Ok(m) => {
                let mut notes = m.notes.clone();
                if let Some(e) = &m.write_error {
                    notes.push(format!("the picture could not be written: {e}"));
                }
                let name = to.file_name().map(|n| n.to_string_lossy().into_owned());
                json!({"file": if m.write_error.is_none() { name } else { None }, "path": to.display().to_string(),
                    "survey": m.survey.unwrap_or_else(|| if online { "no survey image".into() } else { "no survey was asked".into() }),
                    "notes": notes.iter().map(|n| clean(n)).collect::<Vec<_>>(), "error": m.write_error,
                    "survey_unanswered": m.unanswered})
            }
            Err(e) => json!({"file": null, "error": clean(&e), "survey": null, "notes": []}),
        }
    });
    let unanswered = unanswered || cutout.as_ref().is_some_and(|c| c["survey_unanswered"] == true);

    let mut parts = vec![("image", image_json), ("request", request), ("measurement", measurement), ("query", query)];
    if let Some(c) = cutout {
        parts.push(("cutout", c));
    }
    let mut doc = report::document("identify", parts, outcome, &ctx);
    if !o.kinds.is_empty() {
        doc["analysis"]["filter"] = json!(o.kinds);
    }
    report::write(&doc, &o.report)?;
    if o.json {
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else {
        print_text(&doc, &o.report);
    }
    Ok(if unanswered || (ctx_sky == report::Sky::Asked && doc["analysis"]["verdict"]["value"] == "inconclusive") {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    })
}

fn print_text(doc: &Value, paths: &[PathBuf]) {
    let t = |v: &Value| match v {
        Value::Null => "-".to_string(),
        Value::String(s) => s.clone(),
        o => o.to_string(),
    };
    let (i, r, m, q, a) = (&doc["image"], &doc["request"], &doc["measurement"], &doc["query"], &doc["analysis"]);
    println!(
        "Image    {} (part {}, {} x {} pixels of {}\")",
        t(&i["file"]),
        t(&i["part"]),
        t(&i["width"]),
        t(&i["height"]),
        t(&i["arcsec_per_pixel"])
    );
    println!(
        "Date     {}",
        match i["date"]["utc"].as_str() {
            Some(d) => format!("header {d} ({}, from {})", t(&i["date"]["meaning"]), t(&i["date"]["source"])),
            None => "header: MISSING".to_string(),
        }
    );
    let used = if t(&q["sent"]) == "yes" { "used for the query" } else { "date of the query (nothing was asked now)" };
    let day = q["date"].as_str().unwrap_or("no date");
    println!("         {used}: {day}; Solar System: {}", t(&q["solar_system"]));
    println!(
        "Pixel    {} {} (first pixel is {}) = FITS {:.3} {:.3} = {:.7} {:+.7}",
        t(&r["given"]["x"]),
        t(&r["given"]["y"]),
        t(&r["given"]["origin_text"]),
        r["fits"]["x"].as_f64().unwrap_or(f64::NAN),
        r["fits"]["y"].as_f64().unwrap_or(f64::NAN),
        r["sky"]["ra"].as_f64().unwrap_or(f64::NAN),
        r["sky"]["dec"].as_f64().unwrap_or(f64::NAN)
    );
    for w in r["warnings"].as_array().into_iter().flatten() {
        println!("Warning  {}", t(w));
    }
    println!("Source   {}", t(&m["summary"]));
    println!(
        "Query    {:.7} {:+.7} +- {}\" ({}); sent to the services: {}",
        q["position"]["ra"].as_f64().unwrap_or(f64::NAN),
        q["position"]["dec"].as_f64().unwrap_or(f64::NAN),
        t(&q["error_arcsec"]),
        t(&q["basis_text"]),
        t(&q["sent"])
    );
    let v = &a["verdict"];
    println!("\n{}: {}", report::title(&t(&v["value"])), t(&v["reason"]));
    println!("{}", t(&v["meaning"]));
    for w in a["warnings"].as_array().into_iter().flatten() {
        println!("Warning: {}", t(w));
    }
    for (n, g) in a["groups"].as_array().into_iter().flatten().enumerate() {
        let many = g["members"].as_array().is_some_and(|m| m.len() > 1);
        println!(
            "\nCoincidence group {}{}:",
            n + 1,
            if many {
                format!(
                    " (entries within {}\" of each other; a coincidence of positions, not an identity)",
                    g["max_member_separation_arcsec"].as_f64().map_or("-".into(), |x| format!("{x:.2}"))
                )
            } else {
                " (one entry)".into()
            }
        );
        for m in g["members"].as_array().into_iter().flatten() {
            println!(
                "  {:<12} {:<28} {:<22} {:>7}\" from the position asked{}",
                t(&m["source"]),
                t(&m["name"]),
                t(&m["class"]),
                m["separation_query_arcsec"].as_f64().map_or("-".into(), |x| format!("{x:.2}")),
                if m["compatible"] == true { "" } else { "  (nearby, not compatible)" }
            );
        }
        if let Some(d) = g["disagreement"].as_str() {
            println!("  Disagreement: {d}");
        }
        if g["same_service_distinct"].as_array().is_some_and(|v| !v.is_empty()) {
            println!("  Note: {}", t(&g["reading"]));
        }
    }
    let c = &a["coverage"];
    if c.is_object() {
        println!(
            "\nServices: {} with objects, {} covering and listing nothing, {} not covering this place, {} with no answer, {} pending",
            t(&c["match"]),
            t(&c["no_match"]),
            t(&c["not_covered"]),
            t(&c["no_answer"]),
            t(&c["pending"])
        );
    }
    print_services(a);
    print_hosts(a);
    print_links(a);
    for p in paths {
        println!("Report   {}", p.display());
    }
    if let Some(c) = doc.get("cutout").filter(|c| c.is_object()) {
        match c["file"].as_str() {
            Some(_) => println!("Cutout   {}", t(&c["path"])),
            None => println!("Cutout   not made: {}", t(&c["error"])),
        }
    }
}

/// Which services said what, by name: "nothing found" is only said of those that cover the place.
fn print_services(a: &Value) {
    let names = |class: &str| -> Vec<String> {
        a["services"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["class"] == class)
            .filter_map(|r| r["source"].as_str().map(str::to_string))
            .collect()
    };
    for (class, text) in [
        ("no_match", "Covering this place and listing nothing"),
        ("no_match_coverage_unknown", "Listing nothing, coverage not stated (no conclusion)"),
        ("not_covered", "Not covering this place (nothing can be said)"),
        ("no_answer", "No answer (nothing can be said)"),
        ("pending", "Still pending"),
    ] {
        let n = names(class);
        if !n.is_empty() {
            println!("  {text}: {}", n.join(", "));
        }
    }
    if a["services"]
        .as_array()
        .is_some_and(|s| s.iter().any(|r| r["class"] == "not_covered" || r["class"] == "no_answer"))
    {
        println!(
            "  Missing coverage or an answer that did not come is not evidence of absence, and never a new object."
        );
    }
}

/// Galaxies that could hold the position, as candidates with how they were read.
fn print_hosts(a: &Value) {
    let hosts = a["possible_hosts"].as_array().filter(|h| !h.is_empty());
    let Some(hosts) = hosts else { return };
    let h = &a["host"];
    if let Some(coverage) = a["host_coverage"].as_str() {
        println!("  {coverage}");
    }
    println!(
        "\nNearby galaxies that could hold the position (candidates by distance in galaxy radii; below 1 the position is inside the galaxy):"
    );
    for g in hosts {
        println!(
            "  {:<28} {:>7}\" away, {} radii{}; listed by {}{}",
            g["name"].as_str().unwrap_or("-"),
            g["separation_arcsec"].as_f64().map_or("-".into(), |x| format!("{x:.2}")),
            g["radii"].as_f64().map_or("-".into(), |x| format!("{x:.2}")),
            g["redshift"].as_f64().map_or(String::new(), |z| format!(", z = {z:.4}")),
            g["sources"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            match (g["shape"].is_null(), g["pairing_unverified"] == true) {
                (true, true) => " [size not measured; pairing from the saved query, not verified]",
                (true, false) => " [size not measured: 4\" assumed]",
                (false, true) => " [pairing from the saved query, not verified]",
                _ => "",
            }
        );
        for p in g["merged_from"].as_array().into_iter().flatten() {
            println!(
                "      {} {}{} ({}\" from the merged position)",
                p["source"].as_str().unwrap_or("-"),
                p["name"].as_str().unwrap_or("-"),
                p["redshift"].as_f64().map_or_else(String::new, |z| format!(", z = {z}")),
                p["from_merged_position_arcsec"].as_f64().map_or("-".into(), |x| format!("{x:.2}"))
            );
        }
    }
    if h.is_object() {
        match h["doubt"].as_str() {
            Some(d) if h["saved_answer_unverified"] == true => {
                println!("  Saved host {}. {d}.", h["name"].as_str().unwrap_or("-"))
            }
            Some(d) => println!("  Host preferred by geometry: {}. Not sure: {d}.", h["name"].as_str().unwrap_or("-")),
            None => println!(
                "  Host preferred by geometry: {}. No other listed galaxy holds the position inside its extent. This is a position coincidence, not an identification.",
                h["name"].as_str().unwrap_or("-")
            ),
        }
    }
}

/// Links to look at the data. Each one says what it is made from, so a position link is not taken for a record.
fn print_links(a: &Value) {
    let links = a["links"].as_array().filter(|l| !l.is_empty());
    let Some(links) = links else { return };
    println!("\nLinks (built from fixed patterns; open them to check the data):");
    for kind in ["object", "entry_position", "position"] {
        for l in links.iter().filter(|l| l["kind"] == kind) {
            let what = match kind {
                "object" => "record of that name at its own service",
                "entry_position" => "sky at the position that service gives, not its record",
                _ => "sky at the position asked, not a record",
            };
            println!("  [{what}]\n    {}: {}", l["label"].as_str().unwrap_or("-"), l["url"].as_str().unwrap_or("-"));
        }
    }
}
