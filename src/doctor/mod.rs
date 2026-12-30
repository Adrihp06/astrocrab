//! `astrocrab doctor`: is this image fit to be used, and does its WCS put the stars where they are? The method and its
//! limits are in docs/doctor.md. The image is only read.
pub(crate) mod astrometry;
mod headers;
mod pixels;
mod report;

use crate::annotate::{self, Cat};
use crate::detect::{self, Frame, Settings};
use crate::geo::Position;
use crate::model::{Kind, clean};
use astrometry::{Input, Outcome, RefStar, Star};
use chrono::Utc;
use crabfits::Content;
pub(crate) use report::Status;
use report::{Check, n};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Options {
    /// FITS image to check (.fits, .fits.fz or .fits.gz). It is only read, never written
    file: String,
    /// Part (HDU) of the file to check, the first one being 0. By default, the first that is an image
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane to inspect. For a cube, the third axis varies first
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Reference stars saved before, to compare the WCS with: the JSON of `astrocrab region --json` or of `annotate
    /// --report`, or a CSV with the columns ra and dec in degrees and, if there are, name, kind, mag and error_arcsec.
    /// Only stars (or objects with no kind) are used. Without a reference, and without --online, nothing is asked and
    /// the astrometry check is not evaluable
    #[arg(long, value_name = "FILE")]
    catalogue: Option<PathBuf>,
    /// Also ask the public services for the stars of the field (needs the network; a service that does not answer is
    /// said, never taken for an empty sky)
    #[arg(long)]
    online: bool,
    /// How far the WCS may be from the stars, in arcseconds, for a shift to be found [default: 100 pixels, or a quarter of
    /// the image if that is less]
    #[arg(long, value_name = "ARCSEC", value_parser = search)]
    search: Option<f64>,
    /// Displacement of the WCS, in arcseconds, at which the astrometry check fails; half of it is a warning [default: one
    /// pixel]
    #[arg(long, value_name = "ARCSEC", value_parser = tolerance)]
    tolerance: Option<f64>,
    /// Least signal to noise of a compact source
    #[arg(long, default_value_t = 5.0, value_parser = sigmas)]
    threshold: f32,
    /// Fewest connected pixels of a compact source
    #[arg(long, default_value_t = 3, value_name = "PIXELS", value_parser = clap::value_parser!(u32).range(1..))]
    min_size: u32,
    /// Threads to use. By default, all there are
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Write the report as JSON (schema astrocrab.doctor) on the standard output instead of text
    #[arg(long)]
    json: bool,
    /// Also write the JSON report to this file. It is refused if it would write over a FITS image
    #[arg(long, value_name = "JSON")]
    report: Option<PathBuf>,
}

fn sigmas(s: &str) -> Result<f32, String> {
    s.parse().ok().filter(|x| (2.0..=1000.0).contains(x)).ok_or("expected a number from 2 to 1000".into())
}

fn search(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (1.0..=7200.0).contains(x)).ok_or("expected a number of arcseconds from 1 to 7200".into())
}

fn tolerance(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|x| (0.001..=600.0).contains(x))
        .ok_or("expected a number of arcseconds from 0.001 to 600".into())
}

/// What the reference holds and how it was got.
struct Reference {
    stars: Vec<RefStar>,
    description: String,
    json: Value,
    /// Why nothing could be compared, if so
    missing: Option<String>,
    incomplete: Vec<String>,
}

fn stars_of(objects: Vec<Cat>) -> Vec<RefStar> {
    objects
        .into_iter()
        .map(|c| RefStar {
            pos: c.pos,
            error_arcsec: c.error_arcsec,
            magnitude: c.magnitude,
            position_only: matches!(c.kind, None | Some(Kind::Unknown)),
        })
        .collect()
}

fn reference(
    o: &Options,
    threads: usize,
    field: Option<(Position, f64)>,
    year: Option<f64>,
) -> Result<Reference, String> {
    let mut stars = vec![];
    let mut shifts = vec![];
    let mut parts: Vec<String> = vec![];
    let mut j = json!({"mode": "none"});
    let (mut incomplete, mut missing) = (vec![], None);
    if let Some(file) = &o.catalogue {
        let (mut l, read) = annotate::catalogue::load_references(file, threads)?;
        let left = read - l.objects.len();
        if let Some(stats) = annotate::at_epoch(&mut l.objects, year) {
            shifts.push(stats)
        }
        let s = stars_of(l.objects);
        let position_only = s.iter().filter(|r| r.position_only).count();
        parts.push(format!(
            "file {} ({} of {})",
            clean(&file.display().to_string()),
            n(s.len(), if position_only > 0 { "reference position" } else { "catalogued star" }),
            n(read, "object")
        ));
        if position_only > 0 {
            parts.push(format!(
                "{} without a stellar classification, used for position only",
                n(position_only, "candidate")
            ));
        }
        j = json!({"mode": "file", "file": clean(&file.display().to_string()), "format": l.format, "objects_read": read,
            "stars_used": s.len(), "position_only":position_only, "left_out_not_stars": left, "rows_rejected": l.rejected.len()});
        stars = s;
    }
    if o.online {
        match field {
            None => {
                missing =
                    Some("the services were not asked: the image has no usable WCS to say where to look".to_string());
                parts.push("services not asked (no WCS)".into());
            }
            Some((centre, radius)) => match annotate::ask_services(centre, radius.min(7200.0), &[Kind::Star]) {
                Ok(mut a) => {
                    incomplete = a.failed.iter().map(|(s, e)| format!("{s}: {e}")).collect();
                    let got = a.objects.len();
                    if let Some(stats) = annotate::at_epoch(&mut a.objects, year) {
                        shifts.push(stats)
                    }
                    let total = a.objects.len();
                    a.objects.retain(|c| matches!(c.kind, None | Some(Kind::Star) | Some(Kind::Variable)));
                    let s = stars_of(a.objects);
                    let left = total - s.len();
                    parts.push(format!(
                        "services ({} of {}; {} of {} did not answer)",
                        n(s.len(), "catalogued star"),
                        n(got, "object"),
                        a.failed.len(),
                        a.asked.len()
                    ));
                    let services = json!({"asked": a.asked, "failed": a.failed.iter().map(|(s, e)| json!({"source": s, "why": e})).collect::<Vec<_>>(),
                        "objects": got, "stars_used": s.len(), "left_out_not_stars": left, "complete": a.failed.is_empty(),
                        "cone": {"ra": centre.ra, "dec": centre.dec, "radius_arcsec": radius.min(7200.0)}});
                    j = if o.catalogue.is_some() {
                        json!({"file": j, "services": services, "mode": "file and services"})
                    } else {
                        json!({"mode": "services", "services": services})
                    };
                    if s.is_empty() && stars.is_empty() && !a.failed.is_empty() && a.failed.len() == a.asked.len() {
                        missing = Some(format!(
                            "no service answered ({} asked): the reference is unavailable, which says nothing about the sky",
                            a.asked.len()
                        ));
                    }
                    stars.extend(s);
                }
                Err(e) => {
                    missing = Some(format!("the services could not be asked: {e}"));
                    parts.push("services failed".into());
                }
            },
        }
    }
    if o.catalogue.is_none() && !o.online {
        missing = Some(
            "no reference catalogue: give --catalogue FILE with stars, or --online to ask the services".to_string(),
        );
    }
    if !shifts.is_empty() {
        let n: u64 = shifts.iter().filter_map(|s| s["propagated"].as_u64()).sum();
        let skipped: u64 = shifts.iter().filter_map(|s| s["without_image_epoch"].as_u64()).sum();
        j["proper_motion"] =
            json!({"year":year,"propagated":n,"without_image_epoch":skipped,"model":"linear_tangent_plane_mas_yr"});
        if let Some(y) = year {
            parts.push(format!("proper motion applied to {n} at J{y:.4}"));
        } else {
            parts.push(format!("{skipped} with proper motion left out, no reliable image epoch"));
        }
    }
    let description =
        if parts.is_empty() { "none (local mode, nothing asked)".to_string() } else { parts.join(" and ") };
    Ok(Reference { stars, description, json: j, missing, incomplete })
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    if std::fs::metadata(&o.file).is_err() {
        return Err(format!("{}: cannot read the file", o.file));
    }
    if let Some(p) = &o.report {
        if p.as_os_str().is_empty() || p.is_dir() {
            return Err(format!("--report: {} is not a file name", p.display()));
        }
        if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty())
            && !dir.is_dir()
        {
            return Err(format!("--report: the folder {} does not exist", dir.display()));
        }
        crate::fits::refuse_over_image("report", &o.file, p)?;
    }
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);
    let mut checks: Vec<Check> = vec![];
    let mut notes: Vec<String> = vec![];
    let started = std::time::Instant::now();

    // 1. The file
    let mut fits = Check::new("fits", "FITS file");
    let file = match crabfits::open(&o.file) {
        Ok(f) => f.threads(threads),
        Err(e) => {
            fits.fix("check that the file is a FITS file and complete (compare its size with the original); astrocrab read nothing else of it");
            fits.limit("nothing else could be checked because nothing could be read");
            let mut all = vec![fits.say(Status::Fail, format!("the file cannot be opened as FITS: {e}"))];
            for (id, title) in [
                ("date", "Date of the observation"),
                ("wcs", "Coordinates (WCS)"),
                ("scale", "Pixel scale"),
                ("stars", "Compact sources (star candidates)"),
                ("saturation", "Saturation"),
                ("nodata", "Pixels without data"),
                ("astrometry", "Astrometry against catalogue positions"),
            ] {
                all.push(Check::cannot(id, title, "the file could not be opened"));
            }
            return finish(
                o,
                None,
                "none (the file could not be opened)",
                json!({"mode": "none"}),
                all,
                notes,
                started,
                verbose,
            );
        }
    };
    let parts = file.parts();
    let images: Vec<usize> = (0..parts.len()).filter(|i| parts[*i].content() == Content::Image).collect();
    let part = o.part.or_else(|| {
        let flat = |i: &usize| file.image(*i).is_ok_and(|m| m.shape().len() > 1);
        images.iter().find(|i| flat(i)).or(images.first()).copied()
    });
    let Some(part) = part.filter(|p| *p < parts.len() && parts[*p].content() == Content::Image) else {
        fits.fix("if the image is in another file or part, point doctor at it (--part N)");
        let why = match o.part {
            Some(p) => format!("part {p} is not an image of this file ({})", n(parts.len(), "part")),
            None => format!("the file has {} and none is an image", n(parts.len(), "part")),
        };
        let mut all = vec![fits.say(Status::Fail, why)];
        for (id, title) in [
            ("date", "Date of the observation"),
            ("wcs", "Coordinates (WCS)"),
            ("scale", "Pixel scale"),
            ("stars", "Compact sources (star candidates)"),
            ("saturation", "Saturation"),
            ("nodata", "Pixels without data"),
            ("astrometry", "Astrometry against catalogue positions"),
        ] {
            all.push(Check::cannot(id, title, "there is no image to check"));
        }
        return finish(o, None, "none (no image)", json!({"mode": "none"}), all, notes, started, verbose);
    };
    let header = if part == 0 { parts[0].header.clone() } else { parts[part].header.with_primary(&parts[0].header) };
    let shape: Vec<usize> = file.image(part).map(|m| m.shape().to_vec()).unwrap_or_default();
    let integrity = file.check(part).ok();
    let mut fits_m = json!({"parts": parts.iter().enumerate().map(|(i, p)| json!({"index": i, "content": format!("{:?}", p.content()).to_lowercase(), "name": p.name().map(|n| clean(&n))})).collect::<Vec<_>>(),
        "part_checked": part, "shape": shape, "bitpix": header.int("BITPIX").ok().flatten(),
        "datasum_agrees": integrity.and_then(|c| c.data), "checksum_agrees": integrity.and_then(|c| c.whole)});
    let mut fits_status = Status::Ok;
    let mut fits_summary = format!(
        "a FITS image of {} pixels, part {part} of {}",
        shape.iter().map(ToString::to_string).collect::<Vec<_>>().join(" x "),
        parts.len()
    );
    if o.part.is_none() && images.len() > 1 {
        fits.saw(format!("the file has {} images; part {part} was checked (use --part for another)", images.len()));
    }
    if shape.len() > 2 && shape[2..].iter().product::<usize>() > 1 {
        fits.saw(format!("the image has {} planes. Checking plane {}", shape[2..].iter().product::<usize>(), o.plane));
    }
    match integrity {
        Some(c) => {
            fits.saw(format!(
                "DATASUM {}, CHECKSUM {}",
                c.data.map_or("is not in the file", |b| if b {
                    "agrees with the data"
                } else {
                    "does NOT agree with the data"
                }),
                c.whole.map_or("is not in the file", |b| if b { "agrees" } else { "does NOT agree" })
            ));
            if c.data == Some(false) {
                fits_status = Status::Fail;
                fits_summary = "the data do not agree with DATASUM: they changed after the file was written, or the file is damaged".into();
                fits.fix("get the file again from its source and compare; if it was edited on purpose, the sums were not updated");
            } else if c.whole == Some(false) {
                fits_status = Status::Warning;
                fits_summary = "the header does not agree with CHECKSUM (the data do, if DATASUM is there): the header was edited after the sums were written".into();
                fits.fix("if the header was edited on purpose, recompute the sums (for instance with `fitsverify` or Astropy `add_checksum`) in a copy");
            }
        }
        None => fits.saw("the sums could not be computed (compressed or unusual data)"),
    }
    let sky = file.sky(part);
    let mut data = match detect::read_plane(file, Some(part), o.plane, threads, Vec::new()) {
        Ok(d) => {
            for n in &d.notes {
                fits.saw(clean(n));
            }
            Some(d)
        }
        Err(e) => {
            fits_status = Status::Fail;
            fits_summary = format!("the pixels cannot be read: {}", clean(&e));
            if e.contains("memory") {
                fits.fix("the size in the header is more than this machine can hold: if the size is wrong, the header is damaged; if it is right, check a part of the image with another tool");
            } else {
                fits.fix("the file is damaged or incomplete (a truncated copy looks like this): copy it again from its source and compare sizes. The header was read, so the checks that need only it still ran");
            }
            None
        }
    };
    fits_m["pixels_read"] = json!(data.is_some());
    let fits = fits.measured(fits_m).say(fits_status, fits_summary);
    checks.push(fits);

    // 2. Header: date, coordinates
    checks.push(headers::date(&header, Utc::now()));
    let (width, height) = match (&data, shape.as_slice()) {
        (Some(d), _) => (d.width as f64, d.height as f64),
        (None, [w, h, ..]) => (*w as f64, *h as f64),
        _ => (0.0, 0.0),
    };
    let (wcs_check, wcs) = if width >= 1.0 {
        headers::wcs(&header, width, height, sky)
    } else {
        (Check::cannot("wcs", "Coordinates (WCS)", "the image has no size"), None)
    };
    let wcs_status = wcs_check.status;
    checks.push(wcs_check);
    let scale_at = wcs.as_ref().map(|w| w.scale);

    // 3. Pixels: saturation, empty zones, stars
    let mut usable: Vec<detect::Source> = vec![];
    let mut sat_check = Check::cannot("saturation", "Saturation", "the pixels could not be read");
    let mut empty_check = Check::cannot("nodata", "Pixels without data", "the pixels could not be read");
    let mut stars_check = Check::cannot("stars", "Compact sources (star candidates)", "the pixels could not be read");
    let mut frame_pixels: Vec<f32> = vec![];
    let mut padding = None;
    let mut width_from_sources: Option<(f64, usize)> = None;
    if let Some(d) = data.as_mut() {
        let (w, h) = (d.width, d.height);
        let empty = pixels::empty(&d.pixels, w, h);
        let storage = pixels::storage(&header);
        let (sat, level) =
            pixels::saturation(&d.pixels, w, h, &header, d.units.saturation, d.units.arcsine.is_some(), &storage);
        sat_check = sat;
        let mut pix = std::mem::take(&mut d.pixels);
        let found = {
            let mut frame = Frame {
                width: w,
                height: h,
                pixels: &mut pix,
                gain: d.units.gain,
                saturation: level.value.or(d.units.saturation),
            };
            let settings = Settings { threshold: o.threshold, pixels: o.min_size as usize, fwhm: None, threads };
            let mut first = detect::detect_preserving(&mut frame, &settings);
            // Without enough bright stars to measure their width, `detect` guesses it and flags the real stars as extended.
            // The width of the sources it did find is a better one.
            if let Ok(f) = &first
                && f.stars < 5
                && f.sources.len() >= 3
            {
                let mut widths: Vec<f64> = f.sources.iter().map(|s| s.fwhm).filter(|v| v.is_finite()).collect();
                widths.sort_by(f64::total_cmp);
                if let Some(&width) = widths.get(widths.len() / 2)
                    && (1.0..=30.0).contains(&width)
                    && let Ok(again) =
                        detect::detect_preserving(&mut frame, &Settings { fwhm: Some(width), ..settings })
                {
                    width_from_sources = Some((width, f.sources.len()));
                    first = Ok(again);
                }
            }
            first
        };
        padding = found.as_ref().ok().and_then(|f| f.padding);
        let padded = padding.map(|v| (v, pix.iter().filter(|&&p| p == v).count()));
        empty_check = pixels::empty_check(&empty, padded);
        let (c, u) = pixels::stars(found.as_ref().map_err(String::as_str), scale_at, o.threshold, width_from_sources);
        stars_check = c;
        usable = u;
        frame_pixels = pix;
    }

    // 4. The stars against a reference
    let width_px = width as usize;
    let valid = |x: f64, y: f64| {
        let (i, j) = (x.round() as i64 - 1, y.round() as i64 - 1);
        frame_pixels.is_empty()
            || (i >= 0
                && j >= 0
                && (i as usize) < width_px
                && frame_pixels
                    .get(j as usize * width_px + i as usize)
                    .is_some_and(|v| v.is_finite() && Some(*v) != padding))
    };
    let field = wcs.as_ref().map(|w| {
        let (cx, cy) = ((width + 1.0) / 2.0, (height + 1.0) / 2.0);
        let at = |x: f64, y: f64| {
            let (ra, dec) = w.sky.to_sky(x, y);
            Position { ra, dec }
        };
        let o = at(cx, cy);
        let r = [(0.5, 0.5), (width + 0.5, height + 0.5), (0.5, height + 0.5), (width + 0.5, 0.5)]
            .iter()
            .map(|(x, y)| o.separation(&at(*x, *y)))
            .fold(0.0, f64::max);
        (o, r)
    });
    let search_arcsec = o.search.unwrap_or_else(|| {
        let px = (0.25 * width.min(height)).clamp(10.0, 100.0);
        px * scale_at.unwrap_or(1.0)
    });
    let tolerance_px = o.tolerance.map_or(1.0, |t| t / scale_at.unwrap_or(1.0));
    let search_for_reference = field.map(|(c, r)| (c, r + search_arcsec));
    let reference = reference(o, threads, search_for_reference, crate::observations::epoch(&header))?;
    if reference.json["proper_motion"]["without_image_epoch"].as_u64().unwrap_or(0) > 0 {
        notes.push("Reference positions with a supplied motion need a reliable UTC epoch. They were omitted.".into());
    }
    for f in &reference.incomplete {
        notes.push(format!("a service did not answer: {f}"));
    }
    let outcome = match (&wcs, data.is_some(), &reference.missing) {
        (None, ..) => Outcome::NotEvaluable(
            if wcs_status == Status::Fail {
                "there is no usable WCS to compare with catalogue positions".to_string()
            } else {
                "the WCS could not be read here".to_string()
            },
            json!({}),
        ),
        (_, false, _) => Outcome::NotEvaluable(
            "the pixels could not be read, so there are no compact sources to compare".into(),
            json!({}),
        ),
        (_, _, Some(why)) => Outcome::NotEvaluable(why.clone(), json!({})),
        (Some(w), true, None) => {
            let stars: Vec<Star> = usable.iter().map(|s| Star { x: s.x, y: s.y, snr: s.snr }).collect();
            astrometry::compare(&Input {
                stars: &stars,
                refs: &reference.stars,
                sky: &w.sky,
                width,
                height,
                scale: w.scale,
                search_arcsec,
                has_data: &valid,
            })
        }
    };
    let crpix = header.float("CRPIX1").ok().flatten().zip(header.float("CRPIX2").ok().flatten());
    let mut astro = astrometry::check(&outcome, scale_at.unwrap_or(1.0), tolerance_px, crpix);
    if !reference.incomplete.is_empty() {
        astro.limit(format!(
            "the reference is incomplete: {} did not answer, so it may lack stars that only a service that did not answer holds (see the notes)",
            n(reference.incomplete.len(), "service")
        ));
    }
    let fit = match &outcome {
        Outcome::Fit(f) => Some(&**f),
        _ => None,
    };
    checks.push(headers::scale(&header, wcs.as_ref(), fit));
    checks.push(stars_check);
    checks.push(sat_check);
    checks.push(empty_check);
    checks.push(astro);
    finish(o, Some(part), &reference.description, reference.json, checks, notes, started, verbose)
}

#[allow(clippy::too_many_arguments)]
fn finish(
    o: &Options,
    part: Option<usize>,
    reference: &str,
    reference_json: Value,
    checks: Vec<Check>,
    notes: Vec<String>,
    started: std::time::Instant,
    verbose: bool,
) -> Result<ExitCode, String> {
    let (verdict, code) = report::overall(&checks);
    let doc = json!({
        "schema": "astrocrab.doctor", "version": 1,
        "file": clean(&o.file), "part": part, "plane": o.plane,
        "overall": {"verdict": verdict, "exit_code": code, "counts": report::counts(&checks)},
        "reference": reference_json,
        "checks": checks,
        "notes": notes,
        "exit_codes": {"0": "every check ok", "2": "a warning and no failure", "3": "nothing wrong found, but a check could not be evaluated", "4": "a failure"},
    });
    let text = if o.json {
        serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n"
    } else {
        let mut t = report::text(&clean(&o.file), part, reference, &checks);
        for n in &notes {
            t += &format!("note: {n}\n");
        }
        t
    };
    if let Some(p) = &o.report {
        write_new(p, &(serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n"))?;
    }
    {
        use std::io::Write;
        std::io::stdout().lock().write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if verbose {
        eprintln!("doctor took {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(ExitCode::from(code))
}

fn write_new(p: &Path, text: &str) -> Result<(), String> {
    std::fs::write(p, text).map_err(|e| format!("--report {}: {e}", p.display()))
}
