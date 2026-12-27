//! Multiscale diffuse-light footprints. Every detection pass includes
//! the negative control and retains the measured area and sky model.
mod background;
mod regions;
mod scales;

use crate::{
    detect, identify,
    observations::{Output, count},
};
use serde::Serialize;
use serde_json::json;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Options {
    /// Image in linear flux units, optionally with celestial WCS
    pub image: String,
    /// Image HDU from zero. The first image is the default
    #[arg(long)]
    part: Option<usize>,
    /// Plane from one, with axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Odd box widths in pixels, from 5 to 511. Default 9,17,33,65 where they fit
    #[arg(long, value_delimiter = ',', value_name = "WIDTHS")]
    scales: Vec<usize>,
    /// Sky grid spacing in pixels. Default at least twice the largest width
    #[arg(long, value_name = "PIXELS")]
    mesh_size: Option<usize>,
    /// Fixed sky in image units instead of the local sky estimate
    #[arg(long)]
    sky_level: Option<f32>,
    /// Minimum absolute detection score after the per-scale noise adjustment
    #[arg(long, default_value_t = 3.875)]
    threshold: f32,
    /// Fewest connected filter centres per region
    #[arg(long, default_value_t = 12)]
    min_area: usize,
    /// Extend a confirmed core by at most this many pixels. Zero leaves just the core
    #[arg(long, default_value_t = 24)]
    grow: usize,
    /// Smallest same-sign score for growing a footprint
    #[arg(long, default_value_t = 1.75)]
    grow_to: f32,
    /// Additional FITS mask on the same pixel grid. Nonzero and invalid pixels are excluded
    #[arg(long, value_name = "FITS")]
    mask: Option<String>,
    /// Mask individual excursions above this many local sigmas, in either direction
    #[arg(long, default_value_t = 5.5)]
    clip: f32,
    /// Enlarge the excursion and saturation mask by this many pixels in both axes
    #[arg(long, default_value_t = 3)]
    grow_mask: usize,
    /// Magnitude of an integrated flux of one in the input units
    #[arg(long)]
    zero_point: Option<f64>,
    /// New 8-bit FITS mask of positive (1), negative (2), background (0) and untested (255) centres
    #[arg(long, value_name = "FILE.fits")]
    map: Option<PathBuf>,
    /// New DS9 image regions showing footprint bounds in FITS pixel coordinates
    #[arg(long, value_name = "FILE.reg")]
    ds9: Option<PathBuf>,
    /// CPU threads, including FITS decoding
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=256))]
    threads: Option<u16>,
    #[command(flatten)]
    output: Output,
}

impl Options {
    fn check(&self) -> Result<(), String> {
        self.output.check(&self.image)?;
        if let Some(path) = &self.ds9 {
            if path.symlink_metadata().is_ok() || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("reg")) {
                return Err("give --ds9 a new file with the .reg extension".into());
            }
            if [self.output.report.as_ref(), self.output.csv.as_ref()].contains(&Some(path)) {
                return Err("choose different paths for the DS9 regions and tables".into());
            }
        }
        if let Some(path) = &self.map {
            if path.symlink_metadata().is_ok() {
                return Err(format!("{} already exists. Choose a new map", path.display()));
            }
            if !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "fits" | "fit" | "fts"))
            {
                return Err("give --map a new .fits, .fit or .fts name".into());
            }
        }
        if self.grow > 256 || !(0.5..=1000.).contains(&self.grow_to) {
            return Err("choose --grow in 0..256 and --grow-to in 0.5..1000".into());
        }
        if !(1.0..=1000.).contains(&self.threshold) || !(2.0..=1000.).contains(&self.clip) {
            return Err("choose --threshold in 1..1000 and --clip in 2..1000".into());
        }
        if self.mesh_size.is_some_and(|v| !(16..=8192).contains(&v)) || self.grow_mask > 256 || self.min_area == 0 {
            return Err("use --mesh-size 16..8192, --grow-mask 0..256 and a positive --min-area".into());
        }
        if self.zero_point.is_some_and(|v| !v.is_finite()) || self.sky_level.is_some_and(|v| !v.is_finite()) {
            return Err("sky and zero point must be finite".into());
        }
        Ok(())
    }
    fn widths(&self, short: usize) -> Result<Vec<usize>, String> {
        if short < 32 {
            return Err("deep needs at least 32 pixels along each axis".into());
        }
        let mut widths = if self.scales.is_empty() {
            [9, 17, 33, 65].into_iter().filter(|v| v * 3 <= short).collect()
        } else {
            self.scales.clone()
        };
        widths.sort_unstable();
        widths.dedup();
        if widths.len() > 16 || widths.iter().any(|&v| v.is_multiple_of(2) || !(5..=511).contains(&v) || v > short / 2)
        {
            return Err("choose up to 16 odd widths from 5 to 511, each at most half the shorter image axis".into());
        }
        Ok(widths)
    }
}

fn apply_mask(
    path: &str,
    pixels: &mut [f32],
    w: usize,
    h: usize,
    sky: Option<&crabfits::Sky>,
    threads: usize,
) -> Result<(usize, bool), String> {
    let file = crabfits::open(path).map_err(|e| format!("{path}: {e}"))?;
    let img = detect::read_plane(file, None, 1, threads, Vec::new())?;
    if (w, h) != (img.width, img.height) {
        return Err("mask dimensions differ from image".into());
    }
    let mut verified = false;
    if let (Some(a), Ok(b)) = (sky, img.sky) {
        for y in [1., (h as f64 + 1.) * 0.5, h as f64] {
            for x in [1., (w as f64 + 1.) * 0.5, w as f64] {
                let (ra, dec) = a.to_sky(x, y);
                if !b.to_pixel(ra, dec).is_some_and(|(u, v)| (x - u).hypot(y - v) < 0.05) {
                    return Err(
                        "mask and image celestial grids differ by 0.05 pixel or more, or cannot be compared".into()
                    );
                }
            }
        }
        verified = true;
    }
    let mut bad = 0;
    for (p, m) in pixels.iter_mut().zip(img.pixels) {
        if m != 0. {
            *p = f32::NAN;
            bad += 1
        }
    }
    Ok((bad, verified))
}

#[derive(Serialize)]
struct Document<'a> {
    schema: &'static str,
    version: u8,
    astrocrab: &'static str,
    image: serde_json::Value,
    settings: serde_json::Value,
    background: &'a background::Grid,
    filters: &'a [scales::Filter],
    coverage: serde_json::Value,
    counts: serde_json::Value,
    regions: &'a [regions::Region],
    warnings: &'a [String],
    limits: [&'static str; 3],
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    o.check()?;
    let start = std::time::Instant::now();
    let threads =
        o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |s| s.get()).min(256), usize::from);
    let file = crabfits::open(&o.image).map_err(|e| format!("{}: {e}", o.image))?;
    let headers: Vec<_> = file.parts().iter().map(|p| p.header.clone()).collect();
    let mut img = detect::read_plane(file, o.part, o.plane, threads, Vec::new())?;
    crate::fits::require_science(&img.header, &o.image)?;
    let (w, h) = (img.width, img.height);
    let sizes = o.widths(w.min(h))?;
    let largest = *sizes.last().ok_or("no usable width")?;
    let mesh = o.mesh_size.unwrap_or((2 * largest).max(64));
    let zero = o.zero_point.map(|v| (v, "--zero-point")).or(img.units.zero);
    let sky = img.sky.as_ref().ok();
    let mut notes = img.notes;
    if let Err(e) = &img.sky {
        notes.push(format!("No usable celestial WCS. Pixel coordinates only. {e}"))
    }
    if mesh < 2 * largest && o.sky_level.is_none() {
        notes.push("Small sky cells can subtract extended signal at the largest width.".into())
    }
    let mask = if let Some(file) = &o.mask {
        let (bad, verified) = apply_mask(file, &mut img.pixels, w, h, sky, threads)?;
        if !verified {
            notes.push("External mask assumed to share the pixel grid. WCS alignment unverified.".into())
        }
        Some(json!({"path":file,"masked_pixels":bad,"wcs_checked":verified,"sha256":identify::sha256(file)?}))
    } else {
        None
    };
    let mut saturated = Vec::new();
    if let Some(limit) = img.units.saturation {
        saturated.resize(w * h, 0u8);
        for (z, p) in saturated.iter_mut().zip(&mut img.pixels) {
            if p.is_finite() && *p >= limit {
                *z = 1;
                *p = f32::NAN
            }
        }
    }
    let grid = background::Grid::fit(&img.pixels, w, h, mesh, o.sky_level, threads)?;
    if grid.fallback_cells > 0 {
        notes.push(format!(
            "No reliable local sky estimate in {}. Inspect masks and nearby regions.",
            count(grid.fallback_cells, "cell")
        ))
    }
    let mut z = grid.standardize(&img.pixels, w, h, threads);
    let valid = background::mask(&mut z, w, h, o.clip, o.grow_mask, &saturated);
    drop(saturated);
    let usable = valid.iter().map(|v| *v as usize).sum::<usize>();
    let (peaks, filters) =
        scales::Field { w, h, z: &z, good: &valid, threads }.filter(&sizes, o.sky_level.is_some())?;
    drop(z);
    drop(valid);
    let partial = filters.len() != sizes.len();
    if partial {
        notes.push("One or more widths lack enough valid samples. Only entries in filters were used.".into())
    }
    let (map, regions) = regions::Search {
        w,
        h,
        pixels: &img.pixels,
        peaks: &peaks,
        grid: &grid,
        sky,
        zero: zero.map(|v| v.0),
        threshold: o.threshold,
        min_area: o.min_area,
        grow: o.grow,
        include_runs: o.output.report.is_some() || o.output.json,
        grow_to: o.grow_to,
    }
    .run();
    drop(peaks);
    let positive = regions.iter().filter(|r| r.sign == "positive").count();
    let negative = regions.len() - positive;
    let tested = map.iter().filter(|&&m| m != 255).count();
    let area = sky.and_then(|s| regions::area(s, (w as f64 + 1.) * 0.5, (h as f64 + 1.) * 0.5));
    let area_arcmin2 = area.map(|a| a * tested as f64 / 3600.);
    let hash = if o.output.json || o.output.report.is_some() { Some(identify::sha256(&o.image)?) } else { None };
    if let Some(path) = &o.map {
        let header =
            sky.map(|_| if img.part == 0 { headers[0].clone() } else { headers[img.part].with_primary(&headers[0]) });
        crate::compare::fitsout::classification(
            path,
            (w, h),
            &map,
            header.as_ref(),
            &[
                "0 below cut, 1 positive region, 2 negative region, 255 untested",
                "Pixel centres. External masks and unusable borders remain untested.",
                &format!("Source HDU {} plane {}. Widths {:?}", img.part, o.plane, sizes),
            ],
            o.threshold as f64,
        )?;
    }
    if let Some(path) = &o.ds9 {
        let mut lines = String::from(
            "# Region file format: DS9 version 4.1\n# Footprint bounds, not photometric apertures\nimage\n",
        );
        for r in &regions {
            let [x, y, x2, y2] = r.bounds_xyxy;
            let (colour, sign) = if r.sign == "positive" { ("orange", "+") } else { ("cyan", "-") };
            let _ = writeln!(
                lines,
                "box({:.1},{:.1},{},{},0) # color={} text={{{}{}}}",
                (x + x2) as f64 / 2.,
                (y + y2) as f64 / 2.,
                x2 - x + 1,
                y2 - y + 1,
                colour,
                sign,
                r.id
            );
        }
        crate::observations::new_file(path, lines.as_bytes())?;
    }
    let mut csv = csv::Writer::from_writer(Vec::new());
    csv.write_record([
        "id",
        "sign",
        "x",
        "y",
        "ra",
        "dec",
        "score",
        "scale_px",
        "area_px",
        "core_px",
        "cores",
        "area_arcsec2",
        "flux",
        "mean_per_pixel",
        "mag_per_arcsec2",
        "major_rms_px",
        "minor_rms_px",
        "angle_ccw_from_x_deg",
        "flags",
    ])
    .map_err(|e| e.to_string())?;
    let mut text = format!(
        "{w} × {h} px. {}. {} ({positive} positive, {negative} negative).\n",
        count(tested, "tested centre"),
        count(regions.len(), "region")
    );
    for line in &notes {
        let _ = writeln!(text, "Warning: {line}");
    }
    if !regions.is_empty() {
        text.push_str("  ID   Sign           X         Y   Score   Width    Pixels       Net flux    Flags\n")
    }
    for r in &regions {
        let flags = r.flags.join("|");
        if r.id <= 24 {
            let _ = writeln!(
                text,
                "{:>4}   {:<8} {:>9.2} {:>9.2} {:>7.2} {:>6} {:>9} {:>14.4}    {flags}",
                r.id, r.sign, r.x, r.y, r.score, r.scale_px, r.area_px, r.flux
            );
        }
        if o.output.csv.is_some() {
            csv.serialize((
                r.id,
                r.sign,
                r.x,
                r.y,
                r.sky.map(|q| q.ra),
                r.sky.map(|q| q.dec),
                r.score,
                r.scale_px,
                r.area_px,
                (r.core_px, r.cores),
                r.area_arcsec2,
                r.flux,
                r.mean_per_pixel,
                r.mag_per_arcsec2,
                r.major_rms_px,
                (r.minor_rms_px, r.angle_ccw_from_x_deg, flags),
            ))
            .map_err(|e| e.to_string())?;
        }
    }
    if regions.len() > 24 {
        text.push_str("Showing the first 24 by absolute score. Use --csv or --json for all regions.\n")
    }
    let limits = [
        "Overlapping filters and correlated sky structure make this score unsuitable as a false-alarm probability.",
        "Footprint flux omits masked pixels and light outside the threshold. Sky subtraction can remove diffuse emission.",
        "Positive and negative structures need checks in independent exposures. No catalogue or discovery claim is made.",
    ];
    let _ = writeln!(text, "{}", limits[2]);
    let doc = Document {
        schema: "astrocrab.deep",
        version: 1,
        astrocrab: env!("CARGO_PKG_VERSION"),
        image: json!({"file":o.image,"part":img.part,"plane":o.plane,"width":w,"height":h,"sha256":hash,
            "zero_point":zero.map(|z|z.0),"zero_point_source":zero.map(|z|z.1),"celestial":sky.is_some()}),
        settings: json!({"widths_px":sizes,"threshold":o.threshold,"min_area":o.min_area,"clip_sigma":o.clip,
            "grow_mask_px":o.grow_mask,"grow":o.grow,"grow_to":o.grow_to,"minimum_valid_fraction":0.65,"mesh_size":mesh,"sky_level":o.sky_level,"mask":mask}),
        background: &grid,
        filters: &filters,
        coverage: json!({"usable_pixels":usable,"tested_centres":tested,
            "area_arcmin2_at_central_scale":area_arcmin2,"untested":w*h-tested}),
        counts: json!({"positive":positive,"negative":negative}),
        regions: &regions,
        warnings: &notes,
        limits,
    };
    o.output.finish(&doc, csv, &text)?;
    if verbose {
        eprintln!("Deep search in {:.3} s", start.elapsed().as_secs_f64())
    }
    Ok(ExitCode::from(if partial { 2 } else { 0 }))
}
