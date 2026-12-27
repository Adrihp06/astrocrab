//! Fixed-position aperture photometry. Flux survives a non-detection.
//! Comparison stars, limits and rejected frames stay available in the JSON.
use crate::aperture::{Measurement, Raster, median, robust};
use crate::geo::{Motion, Position};
use crate::observations::{self, Inputs, Output, Series};
use crate::{annotate, detect, fits};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    input: Inputs,
    /// Fixed sky position, degrees or sexagesimal
    #[arg(long,num_args=2,allow_hyphen_values=true,value_names=["RA","DEC"],required_unless_present="selection",conflicts_with="selection")]
    sky: Option<Vec<String>>,
    /// JSON selection exported by the native viewer. Its FITS image must be in the series
    #[arg(long, value_name = "JSON")]
    selection: Option<PathBuf>,
    /// Propagate the target from a Julian year, with east (including cos Dec) and north motion in mas/yr
    #[arg(long,num_args=3,value_names=["REF_EPOCH","PMRA","PMDEC"],requires="sky")]
    motion: Option<Vec<f64>>,
    /// Radius of the circular aperture, 1 to 100 pixels
    #[arg(long, default_value_t = 4., value_name = "PIXELS")]
    radius: f64,
    /// Comparison star coordinates. Repeat for an ensemble
    #[arg(long,num_args=2,allow_hyphen_values=true,value_names=["RA","DEC"],action=clap::ArgAction::Append)]
    comparison: Vec<String>,
    /// Local table of comparison stars. Accepts the same epoch and motion columns as annotate
    #[arg(long, value_name = "FILE")]
    references: Option<PathBuf>,
    /// Explicit band for images with no FILTER or BAND keyword. Other filters stay separate
    #[arg(long, value_name = "BAND")]
    assume_band: Option<String>,
    /// Explicit zero point for the integrated aperture flux, overriding a FITS keyword
    #[arg(long)]
    zero_point: Option<f64>,
    #[command(flatten)]
    output: Output,
}
#[derive(Clone, Serialize)]
struct Object {
    name: String,
    position: Position,
    motion: Option<Motion>,
}
impl Object {
    fn at(&self, epoch: Option<f64>) -> Option<Position> {
        match self.motion {
            None => Some(self.position),
            Some(m) => epoch.map(|y| m.at(y)),
        }
    }
}

fn targets(o: &Options) -> Result<(Object, Vec<Object>), String> {
    let pos = if let Some(v) = &o.sky {
        Position::parse(&v[0], &v[1])?
    } else {
        observations::field_pos(
            &observations::read_selection(o.selection.as_deref().ok_or("give --sky or --selection")?)?["sky"],
        )?
    };
    let motion =
        if let Some(v) = &o.motion { Motion::from_columns(pos, Some(v[0]), Some(v[1]), Some(v[2]))? } else { None };
    let mut refs = vec![];
    for (i, p) in o.comparison.as_chunks::<2>().0.iter().enumerate() {
        refs.push(Object {
            name: format!("comparison {}", i + 1),
            position: Position::parse(&p[0], &p[1])?,
            motion: None,
        });
    }
    if let Some(path) = &o.references {
        let c = annotate::load_catalogue(path, o.input.threads())?;
        if let Some((id, e)) = c.rejected.first() {
            return Err(format!("invalid reference {id}: {e}"));
        }
        if c.objects.is_empty() {
            return Err("empty comparison table".into());
        }
        for star in c.objects {
            if !matches!(star.kind, None | Some(crate::model::Kind::Star)) {
                return Err(format!("{}: use a table of comparison stars", star.name));
            }
            refs.push(Object { name: star.name, position: star.pos, motion: star.motion });
        }
    }
    if refs.len() > 512 {
        return Err("select at most 512 nearby comparison stars".into());
    }
    Ok((Object { name: "target".into(), position: pos, motion }, refs))
}

#[derive(Serialize)]
struct Sample {
    position: Option<Position>,
    pixel: Option<[f64; 2]>,
    aperture: Option<Measurement>,
    flags: Vec<&'static str>,
}
impl Sample {
    fn value(&self) -> Option<(f64, f64)> {
        let m = self.aperture.as_ref()?;
        Some((m.flux?, m.flux_error?))
    }
    fn usable(&self) -> bool {
        self.flags.is_empty()
            && self.aperture.as_ref().is_some_and(|a| {
                a.flags.iter().all(|s| *s == "background_error_only") && a.snr.is_some_and(|n| n >= 10.)
            })
    }
}
#[derive(Serialize)]
struct Point {
    frame: usize,
    utc: Option<chrono::DateTime<chrono::Utc>>,
    group: usize,
    target: Sample,
    comparison: Vec<Sample>,
    zero_point: Option<f64>,
    zero_point_source: Option<&'static str>,
    aperture_mag: Option<f64>,
    aperture_mag_error: Option<f64>,
    ratio: Option<f64>,
    ratio_error: Option<f64>,
    relative_flux: Option<f64>,
    relative_flux_error: Option<f64>,
    differential_mag: Option<f64>,
    differential_mag_error: Option<f64>,
    warnings: Vec<&'static str>,
}

fn read(p: Raster<'_>, img: &fits::Image, goal: &Object, refs: &[Object], o: &Options) -> Point {
    let epoch = observations::epoch(&img.header);
    let measure = |star: &Object| {
        let position = star.at(epoch);
        let mut flags = Vec::new();
        let xy =
            position.and_then(|q| img.sky().to_pixel(q.ra, q.dec).filter(|&(x, y)| x.is_finite() && y.is_finite()));
        let ap = if let Some((x, y)) = xy {
            Some(p.measure(x, y, o.radius))
        } else {
            flags.push(if position.is_none() { "unknown_epoch" } else { "outside_projection" });
            None
        };
        Sample { position, pixel: xy.map(|(x, y)| [x, y]), aperture: ap, flags }
    };
    let target = measure(goal);
    let mut comparison: Vec<_> = refs.iter().map(measure).collect();
    let overlap = |a: &Sample, b: &Sample| {
        a.pixel.zip(b.pixel).is_some_and(|([x, y], [u, v])| (x - u).hypot(y - v) < 2. * o.radius)
    };
    for j in 0..comparison.len() {
        if overlap(&target, &comparison[j]) {
            comparison[j].flags.push("target_overlap")
        }
        if comparison.iter().enumerate().any(|(i, f)| i != j && overlap(f, &comparison[j])) {
            comparison[j].flags.push("comparison_overlap")
        }
    }
    let zp = o.zero_point.map(|v| (v, "--zero-point")).or_else(|| detect::units(&img.header).ok()?.zero);
    let calibrated =
        zp.and_then(|(z, _)| target.aperture.as_ref()?.flux.filter(|v| *v > 0.).map(|f| z - 2.5 * f.log10()));
    let err = calibrated.and_then(|_| target.value().map(|(f, s)| 2.5 * std::f64::consts::LOG10_E * s / f));
    Point {
        frame: 0,
        utc: None,
        group: 0,
        target,
        comparison,
        zero_point: zp.map(|v| v.0),
        zero_point_source: zp.map(|v| v.1),
        aperture_mag: calibrated,
        aperture_mag_error: err,
        ratio: None,
        ratio_error: None,
        relative_flux: None,
        relative_flux_error: None,
        differential_mag: None,
        differential_mag_error: None,
        warnings: vec![],
    }
}

// Find a single comparison set usable in every eligible exposure of the
// group. A varying denominator should never be mistaken for a light curve.
fn ensemble(v: &[Point], ids: &[usize], n: usize) -> (Vec<usize>, Vec<Value>) {
    let initial: Vec<usize> =
        (0..n).filter(|&j| !ids.is_empty() && ids.iter().all(|i| v[*i].comparison[j].usable())).collect();
    let mut per_star = Vec::new();
    let mut keep = vec![];
    let medians: Vec<f64> = initial
        .iter()
        .map(|&j| {
            median(&mut ids.iter().filter_map(|&i| v[i].comparison[j].value().map(|p| p.0.ln())).collect::<Vec<_>>())
        })
        .collect();
    let check = initial.len() >= 3 && ids.len() >= 5;
    let mut errors = vec![vec![]; n];
    if check {
        for &i in ids {
            let fluxes: Vec<f64> =
                initial.iter().zip(&medians).map(|(&j, m)| v[i].comparison[j].value().unwrap().0.ln() - m).collect();
            let offset = median(&mut fluxes.clone());
            for (&j, &value) in initial.iter().zip(&fluxes) {
                let (f, err) = v[i].comparison[j].value().unwrap();
                errors[j].push((value - offset) / (err / f).max(0.005));
            }
        }
    }
    for (j, e) in errors.iter_mut().enumerate() {
        let scatter = (!e.is_empty()).then(|| robust(e).1);
        let excursions = e.iter().filter(|x| x.abs() > 6.).count();
        let reason = if !initial.contains(&j) {
            Some("not_clean_in_all_frames")
        } else if (n > 1 && initial.len() == 1) || (n >= 3 && ids.len() >= 5 && initial.len() < 3) {
            Some("ensemble_not_verifiable")
        } else if scatter.is_some_and(|s| s > 4.) || excursions >= 2 {
            Some("unstable_comparison")
        } else {
            keep.push(j);
            None
        };
        per_star.push(json!({"index":j+1,"reason":reason,"scatter_in_sigma":scatter,"excursions":excursions}));
    }
    if n > 1 && keep.len() == 1 {
        per_star[keep[0]]["reason"] = json!("ensemble_not_verifiable");
        keep.clear();
    }
    (keep, per_star)
}

#[derive(Serialize)]
struct Calibration {
    group: usize,
    band: Option<String>,
    instrument: Option<String>,
    bunit: String,
    eligible: usize,
    used_comparisons: Vec<usize>,
    comparison_screen: Vec<Value>,
    median_ratio: Option<f64>,
}

fn calibrate(data: &mut Series<Point>, refs: &[Object], o: &Options) -> Vec<Calibration> {
    let mut groups = BTreeMap::new();
    for (i, p) in data.extra.iter_mut().enumerate() {
        let e = &data.frames[i];
        p.frame = i + 1;
        p.utc = e.time.as_ref().map(|t| t.utc);
        let prov = &data.provenance[i];
        let band = prov.filter.clone().or_else(|| o.assume_band.clone());
        if prov.filter.is_none() {
            p.warnings.push(if o.assume_band.is_some() { "assumed_band" } else { "unknown_band" })
        }
        if !prov.excluded.is_empty() {
            p.warnings.push("excluded_exposure")
        }
        let unit = e.image.header.text("BUNIT").unwrap_or_default();
        groups.entry((band, prov.instrument.clone(), unit)).or_insert_with(Vec::new).push(i);
        // Keep forced target flux even when a neighbour or suspect pixel
        // prevents a reliable differential interpretation.
        for sample in std::iter::once(&mut p.target).chain(&mut p.comparison) {
            let Some([x, y]) = sample.pixel else { continue };
            let mut central = 0;
            for d in &e.dets {
                let r = (x - d.x).hypot(y - d.y);
                if r <= o.radius {
                    if r < 0.5 * o.radius {
                        central += 1;
                        if d.flags.iter().any(|s| *s != "extended") {
                            sample.flags.push("flagged_detection")
                        }
                    } else {
                        sample.flags.push("aperture_neighbour")
                    }
                }
            }
            if central > 1 {
                sample.flags.push("blended_aperture")
            }
            sample.flags.sort();
            sample.flags.dedup();
        }
    }
    let mut result = vec![];
    for ((band, instrument, unit), rows) in groups {
        let number = result.len() + 1;
        let ids: Vec<_> = rows.iter().copied().filter(|&i| data.eligible(i) && band.is_some()).collect();
        let (use_ref, stats) = ensemble(&data.extra, &ids, refs.len());
        let mut ratios = vec![];
        for &i in &rows {
            let p = &mut data.extra[i];
            p.group = number;
            if use_ref.is_empty() {
                if !refs.is_empty() {
                    if stats.iter().any(|s| s["reason"] == "ensemble_not_verifiable") {
                        p.warnings.push("ensemble_not_verifiable")
                    } else {
                        p.warnings.push("no_common_comparison")
                    }
                }
                continue;
            }
            if use_ref.len() < 3 || ids.len() < 5 {
                p.warnings.push("comparison_stability_unchecked")
            }
            if !ids.contains(&i) {
                continue;
            }
            if !p.target.flags.is_empty()
                || p.target.aperture.as_ref().is_some_and(|m| m.flags.iter().any(|s| *s != "background_error_only"))
            {
                p.warnings.push("check_aperture");
                continue;
            }
            let Some((f, err)) = p.target.value() else { continue };
            let mut sum = 0.;
            let mut variance = 0.;
            for &j in &use_ref {
                let (g, s) = p.comparison[j].value().unwrap();
                sum += g;
                variance += s * s;
            }
            let ratio = f / sum;
            let sigma = err.hypot(ratio * variance.sqrt()) / sum;
            p.ratio = Some(ratio);
            p.ratio_error = Some(sigma);
            ratios.push(ratio);
            if ratio > 0. {
                p.differential_mag = Some(-2.5 * ratio.log10());
                p.differential_mag_error = Some(2.5 * std::f64::consts::LOG10_E * sigma / ratio)
            }
        }
        let norm = (ratios.len() >= 2).then(|| median(&mut ratios)).filter(|n| *n > 0.);
        if let Some(a) = norm {
            for &i in &rows {
                let p = &mut data.extra[i];
                p.relative_flux = p.ratio.map(|r| r / a);
                p.relative_flux_error = p.ratio_error.map(|s| s / a);
            }
        }
        result.push(Calibration {
            group: number,
            band,
            instrument,
            bunit: unit,
            eligible: ids.len(),
            used_comparisons: use_ref.iter().map(|j| j + 1).collect(),
            comparison_screen: stats,
            median_ratio: norm,
        });
    }
    result
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    o.output.check(&o.input.files[0])?;
    if !(1.0..=100.0).contains(&o.radius)
        || o.zero_point.is_some_and(|x| !x.is_finite())
        || o.assume_band.as_ref().is_some_and(|s| s.trim().is_empty())
    {
        return Err("give a radius from 1 to 100 pixels, a finite zero point and a non-empty passband".into());
    }
    let (goal, refs) = targets(o)?;
    let mut data = observations::read_series(&o.input, 5., verbose, |r, img| read(r, img, &goal, &refs, o))?;
    if let Some(path) = &o.selection {
        let q = observations::selection(path, &data.frames)?;
        if q.separation(&goal.position) > 0.001 {
            return Err("saved selection changed during analysis".into());
        }
    }
    let groups = calibrate(&mut data, &refs, o);
    let mut csv = csv::Writer::from_writer(Vec::new());
    csv.write_record([
        "frame",
        "utc",
        "group",
        "x",
        "y",
        "sky",
        "flux",
        "flux_error",
        "snr",
        "aperture_mag",
        "aperture_mag_error",
        "ratio",
        "ratio_error",
        "relative_flux",
        "relative_flux_error",
        "differential_mag",
        "differential_mag_error",
        "flags",
    ])
    .map_err(|e| e.to_string())?;
    let mut text = format!("Aperture {:.2} px. Raw flux in image units. Errors assume independent pixels.\n", o.radius);
    if !refs.is_empty() {
        let supplied = observations::count(refs.len(), "comparison star");
        for g in &groups {
            let _ = writeln!(text, "Set {} retained {} of {supplied}.", g.group, g.used_comparisons.len());
        }
    }
    let _ = writeln!(text, "Frame  UTC                          Set          flux       error     relative   flags");
    let mut partial = !data.skipped.is_empty();
    let mut light: Vec<_> = data.extra.iter().collect();
    light.sort_by_key(|r| (r.utc.is_none(), r.utc));
    let fmt = |x: Option<f64>, digits| x.map_or_else(|| "-".into(), |x| format!("{x:.digits$}"));
    for p in &light {
        let m = p.target.aperture.as_ref();
        let flux = m.and_then(|m| m.flux);
        let err = m.and_then(|m| m.flux_error);
        let utc = p.utc.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let flags = p
            .warnings
            .iter()
            .chain(&p.target.flags)
            .chain(m.into_iter().flat_map(|m| m.flags.iter()))
            .copied()
            .collect::<Vec<_>>()
            .join("|");
        partial |= !data.eligible(p.frame - 1) || err.is_none() || (!refs.is_empty() && p.ratio.is_none());
        let _ = writeln!(
            text,
            "{:>5}  {:<27} {:>4}  {:>12} {:>11}  {:>11}   {flags}",
            p.frame,
            utc.as_deref().unwrap_or("-"),
            p.group,
            fmt(flux, 3),
            fmt(err, 3),
            fmt(p.relative_flux, 5)
        );
        csv.serialize((
            p.frame,
            utc,
            p.group,
            p.target.pixel.map(|p| p[0]),
            p.target.pixel.map(|p| p[1]),
            m.and_then(|m| m.sky),
            flux,
            err,
            m.and_then(|m| m.snr),
            p.aperture_mag,
            p.aperture_mag_error,
            p.ratio,
            p.ratio_error,
            (p.relative_flux, p.relative_flux_error, p.differential_mag, p.differential_mag_error, flags),
        ))
        .map_err(|e| e.to_string())?;
    }
    for skipped in &data.skipped {
        let _ = writeln!(text, "Skipped {}: {}", skipped["file"], skipped["reason"]);
    }
    let doc = json!({"schema":"astrocrab.photometry","version":1,"astrocrab":env!("CARGO_PKG_VERSION"),"target":goal,
        "radius_px":o.radius,"comparison_stars":refs,"groups":groups,"frames":data.describe(),
        "skipped":data.skipped,"points":light,"incomplete":partial,
        "error_model":"Independent pixels, local clipped median sky, source shot noise only with valid gain. Ratios exclude covariance, zero-point and normalization uncertainty."});
    o.output.finish(&doc, csv, &text)?;
    Ok(ExitCode::from(if partial { 2 } else { 0 }))
}
