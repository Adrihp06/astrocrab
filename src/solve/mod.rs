//! Local astrometric calibration of one exposure. No catalogue engine or network.
mod evidence;
pub(crate) mod geometry;
mod index;
mod input;
#[cfg(feature = "desktop")]
pub(crate) use input::file_digest;
mod matching;
mod mosaic;
mod output;
mod pattern;
mod storage;
pub(crate) use evidence::{check_solution, extrapolated, read_solution, vertices};
#[cfg(feature = "desktop")]
pub(crate) use storage::open_reference;

use crate::geo::Position;
use geometry::{P, sky, sub};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, clap::Args)]
pub struct Options {
    /// FITS exposure (plain, gzip or lossless tiles). A prior WCS is optional and is never used for matching
    pub file: String,
    /// Local field in ICRS degrees (CSV or Astrocrab region/annotate JSON)
    #[arg(long, required_unless_present_any = ["reference", "index_dir"], conflicts_with_all = ["reference","index_dir"])]
    pub catalogue: Option<PathBuf>,
    /// Overlapping FITS image with a trusted celestial WCS. Repeat for up to eight
    /// references in the same celestial frame. They share --reference-part and --reference-plane
    #[arg(long, required_unless_present_any = ["catalogue", "index_dir"], conflicts_with = "index_dir")]
    pub reference: Vec<String>,
    /// Blind search with the local Astrometry.net engine and index files in this directory.
    /// No internet connection or coordinate hint. The reference positions still have to pass the local fit
    #[arg(long, required_unless_present_any = ["catalogue", "reference"], value_name = "DIR")]
    pub index_dir: Option<PathBuf>,
    /// Target HDU, starting at 0. Defaults to the first image with at least two axes
    #[arg(long)]
    pub part: Option<usize>,
    /// One-based target plane, with axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    pub plane: usize,
    /// Reference FITS HDU, starting at 0
    #[arg(long, requires = "reference")]
    pub reference_part: Option<usize>,
    /// One-based plane in the reference image
    #[arg(long, default_value_t = 1, requires = "reference")]
    pub reference_plane: usize,
    /// Detection threads
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=256))]
    pub threads: Option<u16>,
    /// New single-plane FITS at the target's original pixel precision
    #[arg(long, short)]
    pub output: PathBuf,
    /// Save a new JSON solution record, including held-out residuals
    #[arg(long)]
    pub report: Option<PathBuf>,
    /// Explicitly require local operation (already the default)
    #[arg(long)]
    pub offline: bool,
    /// Print the solution record as JSON
    #[arg(long)]
    pub json: bool,
}

fn statistics(errors: &[f64]) -> (f64, f64) {
    (
        (errors.iter().map(|x| x * x).sum::<f64>() / errors.len() as f64).sqrt(),
        errors.iter().copied().fold(0., f64::max),
    )
}

/// Write a new image and optional report. An inconclusive solve is an error.
pub fn execute(o: &Options) -> Result<Value, String> {
    output::check(o)?;
    if o.threads.is_some_and(|n| !(1..=256).contains(&n)) {
        return Err("Use 1 to 256 threads".into());
    }
    let threads = o
        .threads
        .map(usize::from)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from).min(256));
    let image = input::image(&o.file, o.part, o.plane, threads, true)?;
    let pixels: Vec<P> = image.stars.iter().take(512).map(|s| sub([s.x, s.y], image.centre)).collect();
    if pixels.len() < 12 {
        return Err(format!("Only {} clean compact detections. At least 12 are required", pixels.len()));
    }
    let mut groups = Vec::new();
    let (mut reference, solution) = if let Some(dir) = &o.index_dir {
        if o.catalogue.is_some() || !o.reference.is_empty() || o.reference_part.is_some() || o.reference_plane != 1 {
            return Err("Supply just one of --index-dir, --reference and --catalogue".into());
        }
        index::solve(dir, &image, &pixels)?
    } else {
        let reference = if o.reference.len() > 1 {
            let set = mosaic::read(o, &image, threads)?;
            groups = set.1;
            set.0
        } else {
            input::reference(o, image.epoch, threads)?
        };
        let coords: Vec<_> = reference.stars.iter().map(|s| s.pos).collect();
        let solution = matching::solve(&pixels, image.half, &coords)?;
        (reference, solution)
    };
    let coords: Vec<_> = reference.stars.iter().map(|s| s.pos).collect();
    let wcs = solution.plate.wcs(solution.origin, image.centre, reference.frame)?;
    let predict = |i: usize| sky(solution.origin, solution.plate.at(pixels[i]));
    let errors =
        |pairs: &[matching::Pair]| pairs.iter().map(|p| predict(p.i).separation(&coords[p.j])).collect::<Vec<_>>();
    let check = errors(&solution.check);
    let fit = errors(&solution.train);
    let (vrms, vmax) = statistics(&check);
    let (rms, max) = statistics(&fit);
    if !groups.is_empty() {
        mosaic::check_fit(&mut reference.info, &groups, &solution)?;
    }
    let reference_hash = reference.info["sha256"].as_str().ok_or("Missing reference digest")?;
    let (bytes, written) =
        output::encode(&image, &wcs, reference_hash, &evidence::reference_id(&reference.info), (check.len(), vrms))?;
    let mut matches = vec![];
    for (role, pairs) in [("fit", &solution.train), ("held_out", &solution.check)] {
        for pair in pairs {
            let s = &image.stars[pair.i];
            let r = &reference.stars[pair.j];
            let (ra, dec) = written.to_sky(s.x, s.y);
            let solved = Position::new(ra, dec)?;
            if solved.separation(&predict(pair.i)) > 1e-6
                || written.to_pixel(ra, dec).is_none_or(|(x, y)| (x - s.x).hypot(y - s.y) > 0.01)
            {
                return Err("The emitted WCS fails the independent pixel round trip".into());
            }
            let previous = image.wcs.as_ref().ok().and_then(|w| {
                let (ra, dec) = w.to_sky(s.x, s.y);
                Position::new(ra, dec).ok().map(|p| p.separation(&r.pos))
            });
            let mut row = json!({"x":s.x,"y":s.y,"snr":s.snr,"centroid_error_pixels":s.error,
                "name":r.name,"ra":r.pos.ra,"dec":r.pos.dec,"reference_xy":r.xy,"reference_error_arcsec":r.error,
                "role":role,"residual_arcsec":solved.separation(&r.pos),"previous_residual_arcsec":previous});
            if !groups.is_empty() {
                row["reference_members"] = json!(&groups[pair.j]);
            }
            matches.push(row);
        }
    }
    let footprint = geometry::footprint(
        solution
            .train
            .iter()
            .map(|t| {
                let s = &image.stars[t.i];
                [s.x, s.y]
            })
            .collect(),
    );
    let mut limitations = vec![
        "Held-out radial residuals measure internal agreement. The absolute reference frame and its systematic errors have not been independently checked.",
        "The solution is local to the supplied field. Outside the matched footprint the WCS is extrapolated.",
        "One plane only. The original spatial model and higher-axis metadata were replaced. No resampling was applied.",
    ];
    if o.index_dir.is_some() {
        limitations.push("A local Astrometry.net index supplied sky positions, assumed ICRS. The digest covers ordered reference coordinates. Testing index order cannot guarantee all-sky uniqueness. No proper-motion correction or object identification.");
    } else if !o.reference.is_empty() {
        if !groups.is_empty() {
            limitations.push("A group contributes one spherical mean position. Agreement across reference images cannot detect a common astrometric bias. The merge does not establish physical identity.");
        }
        if reference.info["storage"]["exact_export"] == false
            || reference.info["frames"]
                .as_array()
                .is_some_and(|frames| frames.iter().any(|f| f["storage"]["exact_export"] == false))
        {
            limitations.push("Reference tiles may be lossy. Compression can bias the reference centroids.");
        }
        limitations
            .push("A reference image transfers its WCS errors. No stellar motions between exposures were applied.");
    } else {
        limitations.push("Missing proper motions are treated as stationary positions. Parallax and radial velocities are not modelled.");
    }
    let hash: String = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let result = json!({"schema":"astrocrab.solve","version":1,"status":"solved",
        "input":image.info,"reference":reference.info,"output":{"file":o.output,"sha256":hash,"part":0,"plane":1},
        "wcs":wcs,"quality":{"inliers":matches.len(),"fit_stars":fit.len(),"held_out":check.len(),
        "rms_arcsec":rms,"fit_rms_arcsec":rms,"fit_rms_pixels":rms/wcs.arcsec_per_pixel,"max_arcsec":max,"held_out_rms_arcsec":vrms,"held_out_max_arcsec":vmax,
        "held_out_rms_pixels":vrms/wcs.arcsec_per_pixel,"held_out_candidates":pixels.len()/4,
        "held_out_search_radius_pixels":2.5,"coverage_fraction":solution.area,"footprint_pixels":footprint,
        "absolute_error_arcsec":null,"expected_random_within_one_pixel":solution.expected_random,
        "tested_hypotheses":solution.hypotheses,"detections_considered":pixels.len()},
        "matches":matches,"limitations":limitations});
    let verify = |file: &Value| -> Result<(), String> {
        let path = Path::new(file["file"].as_str().ok_or("Missing input path")?);
        if file["sha256"] != input::digest(path)? {
            return Err(format!("{} changed during the solve", path.display()));
        }
        Ok(())
    };
    verify(&result["input"])?;
    if let Some(frames) = result["reference"]["frames"].as_array() {
        for frame in frames {
            verify(frame)?;
        }
    } else if o.index_dir.is_none() {
        verify(&result["reference"])?;
    }
    let report = serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?;
    output::write(&o.output, &bytes)?;
    if let Some(path) = &o.report
        && let Err(e) = output::write(path, &report)
    {
        if input::digest(&o.output).is_ok_and(|s| s == hash) {
            let _ = std::fs::remove_file(&o.output);
        }
        return Err(e);
    }
    Ok(result)
}

pub fn run(o: &Options) -> Result<ExitCode, String> {
    let result = execute(o)?;
    if o.json {
        println!("{result}");
    } else {
        let q = &result["quality"];
        println!(
            "Saved {}. Fit RMS {:.4} arcsec ({} stars). Held-out RMS {:.4} arcsec ({} stars). Absolute accuracy depends on the reference. The WCS is extrapolated outside the matched area.",
            o.output.display(),
            q["fit_rms_arcsec"].as_f64().unwrap(),
            q["fit_stars"],
            q["held_out_rms_arcsec"].as_f64().unwrap(),
            q["held_out"]
        );
    }
    Ok(ExitCode::SUCCESS)
}
