//! `astrocrab compare`: the difference between two images of the same sky. The method and its limits are in docs/compare.md.
//! The images are only read; nothing the program writes can replace one of them.
#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::while_let_loop,
    clippy::collapsible_if,
    clippy::neg_cmp_op_on_partial_ord
)]
// Some measured quantities are kept in the structures for the reports and tests even where nothing reads them yet.
#![allow(dead_code)]
mod align;
mod analysis;
pub(crate) mod assoc;
mod checks;
mod conv;
mod diff;
pub(crate) mod fitsout;
mod frame;
mod inject;
mod mesh;
pub(crate) mod par;
mod psf;
mod psfmatch;
mod remote;
mod report;
mod spatial;
mod stamps;
pub(crate) mod warp;

use crate::geo::Position;
use analysis::{Analysis, Config, Rejected, Warning};
use frame::{Frame, Load};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

#[derive(clap::Args)]
pub struct Options {
    /// Science image: FITS (.fits, .fits.fz or .fits.gz) with a WCS. It is only read, never written
    science: String,
    /// Reference image: FITS with a WCS, of the same sky, in the same band. Alternatively, a survey with --survey
    #[arg(required_unless_present = "survey")]
    reference: Option<String>,
    /// Take the reference from a public survey instead of a file: legacy, panstarrs, decaps, or auto (the first that has the
    /// place). The band closest to the science filter is asked, at the native pixel size, for the footprint of the science
    /// image as far as one request reaches. Needs the network. Exit 3 if the survey cannot be asked, 4 if it has no data
    #[arg(long, value_name = "SURVEY", conflicts_with = "reference")]
    survey: Option<String>,
    /// Band of the survey to ask (g, r, i, z, y), instead of the one closest to the science filter
    #[arg(long, requires = "survey")]
    band: Option<String>,
    /// Part (HDU) of the science file, the first one being 0. By default, the first that is an image with a WCS
    #[arg(long)]
    science_part: Option<usize>,
    /// Part (HDU) of the reference file
    #[arg(long, requires = "reference")]
    reference_part: Option<usize>,
    /// One-based plane in the science HDU. Axis 3 varies first
    #[arg(long, default_value_t = 1)]
    science_plane: usize,
    /// One-based plane in the reference HDU. Defaults to the first plane
    #[arg(long, requires = "reference")]
    reference_plane: Option<usize>,
    /// Least significance of a residual, in sigmas of the calibrated difference
    #[arg(long, default_value_t = 5.0, value_parser = sigmas)]
    threshold: f32,
    /// Declare that both images are the same band when the headers do not say or use different names. Without it, bands
    /// known to differ are refused and unknown ones are warned about. The declaration never hides the headers: if they say
    /// the bands differ the run is degraded (exit 2) and says so
    #[arg(long)]
    same_band: bool,
    /// Compare two different bands anyway. Every residual then carries a colour term that is not a change, and the exit code is 2
    #[arg(long)]
    allow_different_bands: bool,
    /// How far, in arcseconds, the WCS of the images may disagree for the stars to be paired
    #[arg(long, default_value_t = 12.0, value_name = "ARCSEC", value_parser = arcsec)]
    search: f64,
    /// Fewest stars in common to verify the alignment
    #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u16).range(3..))]
    min_stars: u16,
    /// Polynomial of the offsets of the stars: 0 a shift, 1 an affine map, 2 a quadratic one. It is lowered when the stars
    /// are too few or leave a quadrant empty
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=2))]
    alignment_order: u8,
    /// With too few stars, go on with the WCS as it is (exit 2) instead of refusing
    #[arg(long)]
    trust_wcs: bool,
    /// Try a spatially varying PSF. Keep it only if it improves held-out stars
    #[arg(long)]
    spatial_psf: bool,
    /// Order of the polynomial that fits the difference of the backgrounds
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=2))]
    background_order: u8,
    /// Pixels at the border of the science image that are left out of the search
    #[arg(long, default_value_t = 4, value_name = "PIXELS")]
    edge: usize,
    /// Most residuals of each sign that are measured and listed
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u16).range(1..=5000))]
    max_residuals: u16,
    /// Catalogue to compare the residuals with, offline: the JSON of `region --json` or `annotate --report`, or a CSV with
    /// ra and dec in degrees. Can be repeated
    #[arg(long, value_name = "FILE")]
    catalogue: Vec<PathBuf>,
    /// Also ask the public services about the field, once, when there are residuals. A service that does not answer is said
    /// and the exit code is 3, never taken for an empty sky
    #[arg(long)]
    online: bool,
    /// How close a catalogue object must be to be listed, in arcseconds [default: 1.5 times the FWHM of the difference, at least 1.5]
    #[arg(long, value_name = "ARCSEC", value_parser = arcsec)]
    match_radius: Option<f64>,
    /// Add a fake star to the science pixels, in memory, to measure what is found: X,Y,FLUX (FITS pixels, flux in science
    /// units). Can be repeated. The files are not touched, and every product says it is simulated
    #[arg(long, value_name = "X,Y,FLUX", value_parser = fake)]
    inject: Vec<(f64, f64, f64)>,
    /// Add this many fake stars at random places and signal to noise (see --inject-snr), away from the border, each other
    /// and the residuals that were already there, and report completeness and spurious residuals
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=500))]
    inject_random: Option<u16>,
    /// Range of signal to noise of the random fake stars, as MIN,MAX
    #[arg(long, default_value = "4,40", value_name = "MIN,MAX", value_parser = snr_range)]
    inject_snr: (f64, f64),
    /// Seed of the random places, so that a run can be repeated
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Folder for the products: difference.fits (difference, sigma, significance, mask and reference model), residuals.csv,
    /// report.json, report.html and residuals.png. Created if needed. Existing files are never replaced without --overwrite
    #[arg(long, short, value_name = "DIR")]
    output: Option<PathBuf>,
    /// Replace the files of an earlier run in --output. Never an input
    #[arg(long)]
    overwrite: bool,
    /// Write cutouts of science, reference, difference, sigma, significance, model and mask around each residual, SIZE pixels
    /// a side (odd, 15 to 255, for instance 63), to DIR/stamps with a manifest.json. Needs --output
    #[arg(long, value_name = "SIZE", requires = "output", value_parser = stamp_size)]
    stamps: Option<usize>,
    /// Most residuals to cut out, the most significant first, of both signs
    #[arg(long, default_value_t = 50, requires = "stamps")]
    stamps_max: usize,
    /// Threads to use. By default, all there are. The result is the same
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Write the report as JSON (schema astrocrab.compare) on the standard output instead of text
    #[arg(long)]
    json: bool,
    /// Also write the JSON report to this file. It is refused if it would write over a FITS image
    #[arg(long, value_name = "JSON")]
    report: Option<PathBuf>,
}

fn sigmas(s: &str) -> Result<f32, String> {
    s.parse().ok().filter(|x| (3.0..=1000.0).contains(x)).ok_or("expected a number from 3 to 1000".into())
}
fn arcsec(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (0.05..=3600.0).contains(x)).ok_or("expected arcseconds from 0.05 to 3600".into())
}
fn stamp_size(s: &str) -> Result<usize, String> {
    s.parse()
        .ok()
        .filter(|x: &usize| (15..=255).contains(x) && x % 2 == 1)
        .ok_or("expected an odd number of pixels from 15 to 255".into())
}
fn fake(s: &str) -> Result<(f64, f64, f64), String> {
    let v: Vec<f64> = s
        .split(',')
        .map(|t| t.trim().parse::<f64>().map_err(|_| format!("{t:?} is not a number")))
        .collect::<Result<_, _>>()?;
    match v[..] {
        [x, y, f] if x.is_finite() && y.is_finite() && f.is_finite() => Ok((x, y, f)),
        _ => Err("expected X,Y,FLUX".into()),
    }
}
fn snr_range(s: &str) -> Result<(f64, f64), String> {
    let v: Vec<f64> = s
        .split(',')
        .map(|t| t.trim().parse::<f64>().map_err(|_| format!("{t:?} is not a number")))
        .collect::<Result<_, _>>()?;
    match v[..] {
        [a, b] if a > 0.5 && b > a => Ok((a, b)),
        _ => Err("expected MIN,MAX with 0.5 < MIN < MAX".into()),
    }
}

/// Every file that the run would write, checked before anything is read: none may be an input, and none may exist without --overwrite.
fn check_outputs(o: &Options, inputs: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = vec![];
    if let Some(d) = &o.output {
        if d.exists() && !d.is_dir() {
            return Err(format!("--output {}: exists and is not a folder", d.display()));
        }
        for f in ["difference.fits", "residuals.csv", "report.json", "report.html", "residuals.png"] {
            files.push(d.join(f));
        }
        if o.stamps.is_some() {
            files.push(d.join("stamps").join("manifest.json"));
        }
    }
    if let Some(r) = &o.report {
        fits::refuse_over_image("report", inputs[0], r)?;
        files.push(r.clone());
    }
    for f in &files {
        for i in inputs.iter().map(Path::new).chain(o.catalogue.iter().map(PathBuf::as_path)) {
            if fits::same_file(f, i) {
                return Err(format!("{}: is an input of this run: nothing is ever written over an input", f.display()));
            }
        }
        if f.exists() && !o.overwrite {
            return Err(format!(
                "{}: exists already; use --overwrite to replace the files of an earlier run",
                f.display()
            ));
        }
    }
    if let (Some(d), Some(_)) = (&o.output, o.stamps) {
        let s = d.join("stamps");
        if s.exists() && !s.is_dir() {
            return Err(format!("{}: exists and is not a folder", s.display()));
        }
    }
    Ok(files)
}

use crate::fits;

fn csv_text(s: &str) -> String {
    let t = crate::model::clean(s);
    if t.starts_with(['=', '+', '-', '@']) { format!(" {t}") } else { t }
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let started = Instant::now();
    let threads =
        o.threads.map(|t| t as usize).unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let mut inputs: Vec<&str> = vec![o.science.as_str()];
    if let Some(r) = &o.reference {
        inputs.push(r);
    }
    check_outputs(o, &inputs)?;
    let load = Load { threshold: 5.0, min_size: 3, threads, part: o.science_part, plane: o.science_plane };
    let sci = frame::from_file("science", &o.science, &load, None)?;
    // The reference.
    let mut extra: Vec<Warning> = vec![];
    let mut notes: Vec<String> = vec![];
    let reference_failure: Option<String> = None;
    let (refr, reference_source): (Option<Frame>, Value) = if let Some(path) = &o.reference {
        let l = Load { part: o.reference_part, plane: o.reference_plane.unwrap_or(1), ..load };
        let f = frame::from_file("reference", path, &l, None)?;
        let same_file = f.sha256.is_some() && f.sha256 == sci.sha256;
        let identical = same_file && f.part == sci.part && f.plane == sci.plane;
        if same_file && !identical {
            notes.push(
                "Both slices come from one file. Verify their dates and independence before interpreting a change."
                    .into(),
            );
        }
        if identical {
            notes.push(
                "the reference is the same file as the science image: the difference is zero by construction".into(),
            );
        }
        (Some(f), json!({"kind": "file", "same_container":same_file, "identical_to_science": identical}))
    } else {
        let key = o.survey.as_deref().unwrap_or("auto");
        match remote::fetch(&sci, key, o.band.as_deref(), &Load { part: None, plane: 1, ..load }, verbose) {
            Ok(f) => {
                if f.band_assumed {
                    extra.push(Warning { info: false, code: "band_assumed", text: format!("the science filter is not known: band {} of the survey was taken, and nothing says it is the same band", f.band) });
                }
                if f.capped {
                    extra.push(Warning {
                        info: false,
                        code: "reference_footprint_partial",
                        text: format!(
                            "the science image is {:.0} arcseconds across and one request gives {:.0}: only the middle square of the survey reference was fetched, so only the part of the science image inside it was compared; the rest was not compared, which says nothing about the sky",
                            f.footprint_arcsec, f.side_arcsec
                        ),
                    });
                }
                let mut j = f.json();
                j["kind"] = json!("survey");
                (Some(f.frame), j)
            }
            Err(e) => {
                let (code, text) = match e {
                    remote::Failure::NoCoverage(t) => (
                        "reference_has_no_data",
                        format!(
                            "the survey has no data for this place: {t}. Nothing was compared; this says nothing about the sky"
                        ),
                    ),
                    remote::Failure::NoAnswer(t) => {
                        ("reference_unavailable", format!("the survey did not answer: {t}. Nothing was compared"))
                    }
                    remote::Failure::Other(t) => ("reference_failed", t),
                };
                let exit = if code == "reference_unavailable" { 3 } else { 4 };
                return finish_without_reference(o, &sci, code, &text, exit, verbose);
            }
        }
    };
    let refr = refr.expect("a reference");
    let band = checks::band(&sci, &refr, o.same_band);
    let cfg = Config {
        threshold: o.threshold,
        search_arcsec: o.search,
        min_stars: o.min_stars as usize,
        alignment_order: o.alignment_order as usize,
        trust_wcs: o.trust_wcs,
        spatial_psf: o.spatial_psf,
        background_order: o.background_order as usize,
        edge: o.edge,
        max_candidates: o.max_residuals as usize,
        threads,
    };
    let mut result: Result<Analysis, Rejected> = if band.status == "incompatible" && !o.allow_different_bands {
        Err(Rejected {
            code: "incompatible_bands",
            cause: format!(
                "{} Use --allow-different-bands to compare them anyway; the residuals would then carry a colour term.",
                band.text
            ),
            facts: json!({}),
        })
    } else {
        analysis::run(&sci, &refr, &cfg)
    };
    if band.status == "incompatible" && o.allow_different_bands {
        extra.push(Warning {
            info: false,
            code: "bands_differ_allowed",
            text: format!(
                "{} The user allowed the comparison: every residual may be a colour term and not a change.",
                band.text
            ),
        });
    } else if band.status == "declared_against_headers" {
        extra.push(Warning {
            info: false,
            code: "band_declared_against_headers",
            text: format!("{} Every residual may be a colour term and not a change.", band.text),
        });
    } else if band.status == "declared" {
        extra.push(Warning { info: false, code: "band_declared", text: band.text.clone() });
    } else if band.status == "unverified" {
        extra.push(Warning { info: false, code: "band_unverified", text: band.text.clone() });
    } else if band.status == "similar" {
        extra.push(Warning { info: true, code: "band_similar", text: band.text.clone() });
    }
    let adequacy = result.as_ref().ok().map(|a| checks::adequacy(&sci, &refr, a));
    if let Some(a) = adequacy.as_ref().filter(|a| a.level == "poor") {
        extra.push(Warning {
            info: false,
            code: "reference_inadequate",
            text: format!("the reference is not adequate for this image: {}", a.reasons.join("; ")),
        });
    }
    // Fake sources, if asked: a second run of everything, on the science pixels with them.
    let mut injection: Option<Value> = None;
    let science_for_products: Frame;
    let mut sci_ref: &Frame = &sci;
    if (o.inject_random.is_some() || !o.inject.is_empty())
        && let Ok(base) = &result
    {
        let positions: Vec<(f64, f64)> = base.registration.pairs.iter().take(60).map(|p| (p.sx, p.sy)).collect();
        let fwhm = sci.found.fwhm;
        let spsf = psf::Psf::from_stars(&sci.px, sci.w, sci.h, &positions, fwhm);
        let mut list: Vec<inject::Injected> =
            o.inject.iter().map(|(x, y, f)| inject::Injected { x: x - 1.0, y: y - 1.0, flux: *f, snr: None }).collect();
        if let Some(n) = o.inject_random {
            list.extend(inject::place(n as usize, o.seed, o.inject_snr, base, base.psf.fwhm.max(fwhm)));
        }
        let before = |px: &mut [f32], w: usize, h: usize| inject::apply(px, w, h, &spsf, &list);
        let injected = frame::from_file("science", &o.science, &load, Some(&before))?;
        match analysis::run(&injected, &refr, &cfg) {
            Ok(run) => {
                let tol = (1.0 * base.psf.fwhm.max(fwhm)).max(2.0);
                let scored = inject::score(&list, &run, base, tol);
                let mut ij = inject::json(&scored, tol, o.inject_random.map(|_| o.seed), o.threshold);
                if let Some(why) = &run.unverified {
                    ij["calibration_verified"] = json!(false);
                    ij["calibration_note"] = json!(format!(
                        "{why}: the recovered fluxes and the completeness below are not a validation of this comparison"
                    ));
                } else if run.noise_suppressed || run.same_exposure {
                    ij["calibration_verified"] = json!(false);
                    ij["calibration_note"] =
                        json!("the images may share noise: completeness and pulls are not a validation of the depth");
                }
                injection = Some(ij);
                extra.push(Warning {
                    info: false,
                    code: "simulated_injection",
                    text: format!(
                        "{} added to the science pixels: every product of this run is simulated",
                        report::count(list.len(), "fake source")
                    ),
                });
                science_for_products = injected;
                sci_ref = &science_for_products;
                result = Ok(run);
            }
            Err(r) => {
                notes.push(format!("the run with the injected sources was rejected ({}): {}", r.code, r.cause));
            }
        }
    }
    let sci = sci_ref;
    // Catalogues.
    let target_arcsec = result.as_ref().ok().map_or(sci.found.fwhm * sci.scale, |a| a.target_fwhm * sci.scale);
    let match_radius = o.match_radius.unwrap_or((1.5 * target_arcsec).max(1.5));
    let wants_catalogue = !o.catalogue.is_empty() || o.online;
    let has_residuals = result.as_ref().is_ok_and(|a| !a.candidates.is_empty() || !a.negatives.is_empty());
    let mut catalogue = assoc::Catalogue::none();
    if wants_catalogue && result.is_ok() {
        let online = (o.online && has_residuals).then(|| {
            let (cx, cy) = ((sci.w as f64 + 1.0) / 2.0, (sci.h as f64 + 1.0) / 2.0);
            let (ra, dec) = sci.sky.to_sky(cx, cy);
            let centre = Position { ra, dec };
            let mut radius: f64 = 0.0;
            for (x, y) in [
                (0.5, 0.5),
                (sci.w as f64 + 0.5, 0.5),
                (0.5, sci.h as f64 + 0.5),
                (sci.w as f64 + 0.5, sci.h as f64 + 0.5),
            ] {
                let (a, b) = sci.sky.to_sky(x, y);
                radius = radius.max(centre.separation(&Position { ra: a, dec: b }));
            }
            (centre, radius.min(900.0))
        });
        catalogue = assoc::load(&o.catalogue, online, threads)?;
        if let Some(stats) =
            crate::annotate::at_epoch(&mut catalogue.objects, sci.header.as_ref().and_then(crate::observations::epoch))
        {
            if stats["year"].is_null() {
                catalogue.failed.push((
                    "proper motion".into(),
                    "No reliable epoch for the science image. Moving catalogue positions omitted.".into(),
                ));
            } else {
                catalogue
                    .notes
                    .push(format!("{} positions propagated to Julian epoch {}", stats["propagated"], stats["year"]));
            }
        }
        if o.online && !has_residuals {
            catalogue.online = true;
            catalogue.notes.push("--online asked nothing because there is no residual to look up".into());
            catalogue.from.push("no service (no residual to look up)".into());
        }
    }
    // Exit code and status.
    let all_warnings: Vec<&Warning> = match &result {
        Ok(a) => a.warnings.iter().chain(extra.iter()).collect(),
        Err(_) => extra.iter().collect(),
    };
    let degraded = all_warnings.iter().any(|w| !w.info);
    let incomplete = !catalogue.failed.is_empty();
    let (exit, status) = match &result {
        Err(_) => (4, "rejected"),
        Ok(_) if incomplete => (3, "incomplete"),
        Ok(_) if degraded => (2, "degraded"),
        Ok(_) => (0, "compared"),
    };
    let mut ctx = report::Ctx {
        sci,
        refr: &refr,
        reference: reference_source,
        band: &band,
        adequacy,
        result: &result,
        catalogue: &catalogue,
        match_radius,
        injection,
        exit,
        status,
        threshold: o.threshold,
        outputs: vec![],
        stamps: None,
        extra_warnings: extra,
        notes,
        reference_failure,
        total_ms: 0.0,
    };
    // Products.
    if let (Some(dir), Ok(a)) = (&o.output, &result) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_products(o, dir, &mut ctx, a, threads)?;
    }
    ctx.total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let doc = report::json(&ctx);
    emit(o, dir_of(o), &ctx, &doc, result.is_ok())?;
    Ok(ExitCode::from(exit))
}

fn dir_of(o: &Options) -> Option<&Path> {
    o.output.as_deref()
}

/// A run that could not even get a reference: the report says why, and nothing was compared.
fn finish_without_reference(
    o: &Options,
    sci: &Frame,
    code: &'static str,
    text: &str,
    exit: u8,
    _verbose: bool,
) -> Result<ExitCode, String> {
    let doc = json!({
        "schema": report::SCHEMA, "version": report::VERSION,
        "tool": {"name": "astrocrab", "version": env!("CARGO_PKG_VERSION")},
        "status": if exit == 3 { "reference_unavailable" } else { "rejected" }, "exit_code": exit,
        "science": {"name": sci.name, "sha256": sci.sha256, "part":sci.part, "plane":sci.plane, "width": sci.w, "height": sci.h, "pixel_scale_arcsec": sci.scale, "filter": sci.filter},
        "rejected": {"code": code, "cause": text, "facts": {}},
        "wording": "A reference that could not be fetched or that has no data says nothing about the sky: nothing was compared and no residual, or absence of one, is claimed.",
        "limits": report::limits(),
    });
    if let Some(r) = &o.report {
        std::fs::write(r, serde_json::to_vec_pretty(&doc).unwrap_or_default())
            .map_err(|e| format!("{}: {e}", r.display()))?;
    }
    if o.json {
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        println!("compare: {}\nstatus: {} (exit {exit})\n{}", sci.name, doc["status"].as_str().unwrap_or(""), text);
        println!("Nothing was compared. This says nothing about the sky.");
    }
    Ok(ExitCode::from(exit))
}

fn write_products(o: &Options, dir: &Path, ctx: &mut report::Ctx, a: &Analysis, _threads: usize) -> Result<(), String> {
    let sci = ctx.sci;
    let ow = o.overwrite;
    let mut cards = vec![];
    if let Some(h) = &sci.header {
        cards.extend(fitsout::wcs_cards(h, 0.0, 0.0));
    }
    let sim = ctx.injection.is_some();
    cards.push(fitsout::text("ORIGIN", "astrocrab compare", "program"));
    cards.push(fitsout::text("SCIENCE", &sci.name, "science image (file name)"));
    cards.push(fitsout::text("REFER", &ctx.refr.name, "reference image (file name or survey)"));
    if let Some(t) = sci.date {
        cards.push(fitsout::text(
            "DATE-OBS",
            &t.format("%Y-%m-%dT%H:%M:%S%.3f").to_string(),
            "middle of the science exposure, UTC",
        ));
    }
    cards.push(fitsout::float("PIXSCALE", sci.scale, "arcsec per pixel"));
    cards.push(fitsout::float("PSFFWHM", a.target_fwhm, "FWHM in pixels of the stars of the difference"));
    cards.push(fitsout::text(
        "CONVOLVD",
        if a.convolved_is_science { "science" } else { "reference" },
        "which image was blurred to match",
    ));
    cards.push(fitsout::float("FLUXSCAL", a.flux_scale_sci_over_ref, "science flux per reference flux (kernel)"));
    cards.push(fitsout::float("NOISEINF", a.inflation, "noise inflation applied to the significance"));
    cards.push(fitsout::card(
        "CALVER",
        fitsout::Value::Bool(a.unverified.is_none()),
        "scale and PSF calibration verified",
    ));
    cards.push(fitsout::text("SIGN", "science minus reference", "a positive pixel is brighter in the science image"));
    if sim {
        cards.push(fitsout::card(
            "SIMULATD",
            fitsout::Value::Bool(true),
            "fake sources were added to the science pixels",
        ));
    }
    let unit = sci.unit.clone().unwrap_or_else(|| "unknown".into());
    let sigma: Vec<f32> = a.var.iter().map(|v| v.sqrt()).collect();
    let with = |u: &str, note: &str| {
        let mut c = cards.clone();
        c.push(fitsout::text("BUNIT", u, "unit of the pixels"));
        c.push(fitsout::text("NOTE", note, ""));
        c
    };
    let hdus = [
        fitsout::Hdu {
            name: "DIFFERENCE",
            w: a.w,
            h: a.h,
            cards: with(&unit, "science minus reference, NaN where not compared"),
            data: fitsout::Data::F32(&a.d),
        },
        fitsout::Hdu {
            name: "SIGMA",
            w: a.w,
            h: a.h,
            cards: with(&unit, "1 sigma of DIFFERENCE, propagated"),
            data: fitsout::Data::F32(&sigma),
        },
        fitsout::Hdu {
            name: "SIGNIFICANCE",
            w: a.w,
            h: a.h,
            cards: with("sigma", "matched filter, see CALVER"),
            data: fitsout::Data::F32(&a.z),
        },
        fitsout::Hdu {
            name: "MODEL",
            w: a.w,
            h: a.h,
            cards: with(&unit, "reference as subtracted, in science units"),
            data: fitsout::Data::F32(&a.model),
        },
        fitsout::Hdu {
            name: "MASK",
            w: a.w,
            h: a.h,
            cards: with(
                "bits",
                "1 no data, 2 saturated, 4 outside reference, 8 reference masked, 16 convolution border, 32 low coverage or edge, 64 bilinear",
            ),
            data: fitsout::Data::U8(&a.mask),
        },
    ];
    fitsout::write(&dir.join("difference.fits"), &hdus, ow)?;
    ctx.outputs.push(("difference".into(), "difference.fits".into()));
    // The residuals as a table.
    let mut w = csv::Writer::from_writer(vec![]);
    w.write_record([
        "sign",
        "id",
        "x",
        "y",
        "ra",
        "dec",
        "flux",
        "flux_error",
        "significance",
        "chi2",
        "flags",
        "catalogue_status",
        "nearest_object",
        "nearest_separation_arcsec",
        "nearest_source",
    ])
    .map_err(|e| e.to_string())?;
    for c in a.candidates.iter().chain(&a.negatives) {
        let (ra, dec) = sci.sky.to_sky(c.x, c.y);
        let pos = Position { ra, dec };
        let found = assoc::near(ctx.catalogue, &pos, ctx.match_radius);
        let status = assoc::status(ctx.catalogue, assoc::covered(ctx.catalogue, &pos), &found);
        let first = found.first();
        w.write_record([
            if c.negative { "negative" } else { "positive" }.to_string(),
            c.id.to_string(),
            format!("{:.3}", c.x),
            format!("{:.3}", c.y),
            format!("{ra:.7}"),
            format!("{dec:.7}"),
            format!("{:.6e}", c.flux),
            format!("{:.6e}", c.flux_error),
            format!("{:.2}", c.significance),
            format!("{:.3}", c.chi2),
            c.flags.join(";"),
            status.to_string(),
            first.map_or(String::new(), |f| csv_text(&f.cat.name)),
            first.map_or(String::new(), |f| format!("{:.3}", f.separation)),
            first.map_or(String::new(), |f| csv_text(&f.cat.sources.join("; "))),
        ])
        .map_err(|e| e.to_string())?;
    }
    write_file(&dir.join("residuals.csv"), &w.into_inner().map_err(|e| e.to_string())?, ow)?;
    ctx.outputs.push(("residuals".into(), "residuals.csv".into()));
    // The picture of the strongest residuals.
    let mut top: Vec<&analysis::Candidate> = a.candidates.iter().take(6).chain(a.negatives.iter().take(2)).collect();
    top.truncate(8);
    let mut picture = None;
    if let Some(png) = report::montage(ctx, a, &top, 15) {
        write_file(&dir.join("residuals.png"), &png, ow)?;
        ctx.outputs.push(("picture".into(), "residuals.png".into()));
        picture = Some("residuals.png".to_string());
    }
    if let Some(size) = o.stamps {
        let mut all: Vec<&analysis::Candidate> = a.candidates.iter().chain(&a.negatives).collect();
        all.sort_by(|x, y| y.significance.abs().total_cmp(&x.significance.abs()));
        all.truncate(o.stamps_max);
        let provenance = json!({
            "science": {"name": sci.name, "sha256": sci.sha256, "part":sci.part, "plane":sci.plane, "filter": sci.filter, "date_utc": sci.date.map(|d| d.to_rfc3339())},
            "reference": {"name": ctx.refr.name, "sha256": ctx.refr.sha256,"part":ctx.refr.part,"plane":ctx.refr.plane, "filter": ctx.refr.filter, "credit": ctx.refr.credit, "source": ctx.reference},
            "program": {"name": "astrocrab", "version": env!("CARGO_PKG_VERSION"), "command": "compare"},
            "registration": a.registration.json(),
        });
        let src = stamps::Source { sci, refr: ctx.refr, a, simulated: sim, provenance };
        let sdir = dir.join("stamps");
        let manifest = stamps::write(&sdir, &all, size, &src, ow)?;
        write_file(&sdir.join("manifest.json"), &serde_json::to_vec_pretty(&manifest).unwrap_or_default(), ow)?;
        ctx.outputs.push(("stamps".into(), format!("stamps/ ({} files and manifest.json)", all.len())));
        ctx.stamps = Some(
            json!({"folder": "stamps", "manifest": "stamps/manifest.json", "size_pixels": size, "residuals": all.len()}),
        );
    }
    ctx.outputs.push(("report".into(), "report.json".into()));
    ctx.outputs.push(("page".into(), "report.html".into()));
    let _ = picture;
    Ok(())
}

fn write_file(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), String> {
    if path.exists() && !overwrite {
        return Err(format!(
            "{}: exists already; use --overwrite to replace the files of an earlier run",
            path.display()
        ));
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

fn emit(o: &Options, dir: Option<&Path>, ctx: &report::Ctx, doc: &Value, ok: bool) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(doc).unwrap_or_default();
    if let Some(d) = dir {
        if ok || ctx.result.is_err() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            write_file(&d.join("report.json"), &bytes, o.overwrite)?;
            let links: Vec<(String, String)> =
                ctx.outputs.iter().map(|(k, v)| (k.clone(), v.split(' ').next().unwrap_or("").to_string())).collect();
            let picture = d.join("residuals.png").exists().then_some("residuals.png");
            write_file(&d.join("report.html"), report::html(ctx, doc, &links, picture).as_bytes(), o.overwrite)?;
        }
    }
    if let Some(r) = &o.report {
        write_file(r, &bytes, o.overwrite)?;
    }
    if o.json {
        println!("{}", String::from_utf8_lossy(&bytes));
    } else {
        print!("{}", report::text(ctx, doc));
    }
    Ok(())
}
