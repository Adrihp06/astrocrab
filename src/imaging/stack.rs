//! Register exposures onto the first detector grid, then combine finite
//! samples. No sky subtraction or relative photometric scale is implied.
mod advanced;
pub mod calibration;
mod drizzle;
mod units;

use super::{align, check_output, coverage_keys, filter_name, input_history, metadata, read, threads};
use crate::{
    compare::{
        fitsout::{self, Data, Hdu, history, int, text},
        par,
        warp::Mapping,
    },
    detect, fits,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Align {
    Auto,
    Stars,
    Wcs,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Combine {
    Mean,
    Median,
    Clipped,
}

fn target(s: &str) -> Result<[f64; 2], String> {
    let (a, b) = s.split_once(',').ok_or("expected FITS X,Y")?;
    let pos = |n: &str| {
        n.trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 1.)
            .ok_or("expected positive one-based FITS coordinates")
    };
    Ok([pos(a)?, pos(b)?])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Weight {
    #[default]
    Equal,
    InverseVariance,
    Sharpness,
}

#[derive(Default, Clone, clap::Args)]
pub(crate) struct Masters {
    /// Combined bias master for this detector, in the same units as each input
    #[arg(long)]
    pub(crate) bias: Option<String>,
    /// Bias-subtracted dark current master. Scaled by science EXPTIME / dark EXPTIME
    #[arg(long)]
    pub(crate) dark: Option<String>,
    /// Exposure of the bias-free dark in seconds if its header lacks EXPTIME
    #[arg(long)]
    pub(crate) dark_seconds: Option<f64>,
    /// Calibrated same-band flat. Normalized by the median of finite positive pixels
    #[arg(long)]
    pub(crate) flat: Option<String>,
}

impl Masters {
    pub(super) fn any(&self) -> bool {
        self.bias.is_some() || self.dark.is_some() || self.flat.is_some()
    }
}

#[derive(Default, Clone, clap::Args)]
pub(crate) struct Extra {
    #[command(flatten)]
    pub(crate) masters: Masters,
    /// Fraction to retain in decreasing sharpness order (0,1]. At least two must survive
    #[arg(long, alias = "lucky")]
    pub(crate) keep_fraction: Option<f64>,
    /// Exposure weight before overlap correction. Sharpness uses noise-corrected edge power
    #[arg(long, value_enum, default_value = "equal")]
    pub(crate) weight: Weight,
    /// Reject isolated positive temporal outliers at 6 robust sigma (at least three samples)
    #[arg(long)]
    pub(crate) cosmic_rays: bool,
    /// Square-drop drizzle at this integer scale, 2 to 4. Requires measured subpixel translations
    #[arg(long,value_parser=clap::value_parser!(u8).range(2..=4))]
    pub(crate) drizzle: Option<u8>,
    /// Drop side in input pixels, 0.1 to 1 [default: 0.8 with drizzle]
    #[arg(long)]
    pub(crate) pixfrac: Option<f64>,
}
impl Extra {
    /// Share the preflight with the native controls. The ceiling applies to
    /// the preselected set, before per-pixel coverage and rejection.
    pub(crate) fn retained(
        &self,
        count: usize,
        minimum: usize,
        combine: Combine,
        align: Align,
        integer: bool,
    ) -> Result<usize, String> {
        let fraction = self.keep_fraction.unwrap_or(1.);
        if !(fraction > 0. && fraction <= 1.) {
            return Err("--keep-fraction must be greater than zero and at most one".into());
        }
        let keep = (fraction * count as f64).ceil() as usize;
        if keep < 2 || keep < minimum {
            return Err("Selection must retain at least two exposures and meet --min-count.".into());
        }
        if self.cosmic_rays && (keep < 3 || combine != Combine::Mean) {
            return Err("Positive outlier rejection needs a mean and at least three retained exposures.".into());
        }
        if combine == Combine::Clipped && keep < 3 {
            return Err("Clipping needs at least three retained frames.".into());
        }
        if combine == Combine::Median && (self.weight != Weight::Equal || self.drizzle.is_some()) {
            return Err("Select a mean for weighting or drizzle.".into());
        }
        if self.drizzle.is_some() && (integer || align == Align::None) {
            return Err("Drizzle needs measured fractional shifts.".into());
        }
        Ok(keep)
    }
    fn active(&self) -> bool {
        self.masters.any()
            || self.masters.dark_seconds.is_some()
            || self.keep_fraction.is_some()
            || self.weight != Weight::Equal
            || self.cosmic_rays
            || self.drizzle.is_some()
            || self.pixfrac.is_some()
    }
}

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    pub(crate) extra: Extra,
    /// Two or more same-band, equal-scale FITS exposures or a folder. The first file sets the output grid
    #[arg(required=true,num_args=1..,value_name="FITS")]
    pub(crate) files: Vec<String>,
    /// New uncompressed FITS file. Existing files are refused
    #[arg(short, long, value_name = "FITS")]
    pub(crate) output: PathBuf,
    /// Use the header WCS when available, otherwise a dominant disk or a consensus of stars. None assumes registered pixels
    #[arg(long, value_enum, default_value = "auto")]
    pub(crate) align: Align,
    /// Follow one isolated source or planet near this pixel in the first frame, even without WCS
    #[arg(long,value_name="X,Y",value_parser=target)]
    pub(crate) target: Option<[f64; 2]>,
    /// Largest translation to search in pixels for stars or a target
    #[arg(long, default_value_t = 128.)]
    pub(crate) max_shift: f64,
    /// Use whole-pixel translations without interpolation. Requires stars or a target
    #[arg(long)]
    pub(crate) integer: bool,
    /// Reduction of the registered samples. Clipped uses a median and MAD before averaging
    #[arg(long, value_enum, default_value = "mean")]
    pub(crate) combine: Combine,
    /// Rejection limit for clipped means in robust standard deviations [default: 3.5]
    #[arg(long)]
    pub(crate) sigma: Option<f64>,
    /// Output NaN below this number of usable samples. The NEXP extension always gives the count
    #[arg(long, default_value_t = 1)]
    pub(crate) min_count: usize,
    /// Zero-based FITS HDU. Defaults to the first image
    #[arg(long)]
    pub(crate) part: Option<usize>,
    /// One-based plane, axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    pub(crate) plane: usize,
    /// Number of CPU threads
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=256))]
    pub(crate) threads: Option<u16>,
    /// Print the measured shifts, coverage and warnings as JSON
    #[arg(long)]
    pub(crate) json: bool,
}

pub(crate) enum Transform {
    Shift([f64; 2]),
    Sky(Mapping),
}

impl Transform {
    /// The interpolator is a backward mapping. A reported positive dx
    /// moves the source right, so the input is sampled to the left.
    pub(crate) fn sample(&self, p: &[f32], w: usize, h: usize, x: usize, y: usize) -> f32 {
        let (u, v) = match self {
            Self::Shift([dx, dy]) => (x as f64 - dx, y as f64 - dy),
            Self::Sky(map) => {
                let Some((u, v)) = map.nominal_at(x as f64, y as f64) else {
                    return f32::NAN;
                };
                // Nominal WCS interpolation is f32. Preserve integer grids.
                let snap = |v: f64| if (v - v.round()).abs() < 1e-5 { v.round() } else { v };
                (snap(u), snap(v))
            }
        };
        if !(0.0..=(w - 1) as f64).contains(&u) || !(0.0..=(h - 1) as f64).contains(&v) {
            return f32::NAN;
        }
        let (i, j) = (u as usize, v as usize);
        let (fx, fy) = (u - i as f64, v - j as f64);
        let at = |row: usize| {
            let a = f64::from(p[row * w + i]);
            if fx == 0. { a } else { a * (1. - fx) + f64::from(p[row * w + i + 1]) * fx }
        };
        if fy == 0. { at(j) as f32 } else { (at(j) * (1. - fy) + at(j + 1) * fy) as f32 }
    }
}

fn registration(
    o: &Options,
    anchors: Option<&align::Anchors>,
    sky: Option<&crabfits::Sky>,
    b: &detect::Image,
    n: usize,
) -> Result<(Transform, Value), String> {
    let (w, h) = (b.width, b.height);
    if o.align == Align::None {
        return Ok((Transform::Shift([0.; 2]), json!({"method":"none","shift_px":[0,0]})));
    }
    if let Some(first) = anchors {
        let other = align::measure(&b.pixels, w, h);
        let fit = if o.target.is_some() || (o.align == Align::Auto && first.dominant()) {
            first.target(&other, o.target, o.max_shift)?
        } else {
            first.stars(&other, o.max_shift)?
        };
        let applied = if o.integer { fit.shift_px.map(f64::round) } else { fit.shift_px };
        let mut info = json!(fit);
        info["applied_px"] = json!(applied);
        return Ok((Transform::Shift(applied), info));
    }
    let from = sky.ok_or("reference header has no usable WCS")?;
    let to = b
        .sky
        .as_ref()
        .map_err(|why| format!("no usable WCS ({why}). Use --align stars or --target for translations"))?;
    sky_registration(from, to, w, h, n, o.extra.drizzle.is_some())
}

pub(crate) fn sky_registration(
    from: &crabfits::Sky,
    to: &crabfits::Sky,
    w: usize,
    h: usize,
    n: usize,
    drizzle: bool,
) -> Result<(Transform, Value), String> {
    if w < 2 || h < 2 {
        return Err("WCS registration needs at least 2 by 2 pixels".into());
    }
    let scale = |sky: &crabfits::Sky| crate::identify::scale(sky, (w + 1) as f64 / 2., (h + 1) as f64 / 2.);
    if !(0.99..=1.01).contains(&(scale(from) / scale(to))) {
        return Err("different pixel scales. Supply images calibrated to the same scale before stacking".into());
    }
    let map = Mapping::new(from, to, w, h, n);
    if !map.interpolation_error.is_finite() || map.interpolation_error >= 0.02 {
        return Err("interpolated WCS differs by 0.02 pixels or more".into());
    }
    let mut checked = 0;
    for y in 0..=8 {
        for x in 0..=8 {
            let (x, y) = ((w - 1) as f64 * x as f64 / 8., (h - 1) as f64 * y as f64 / 8.);
            let Some((u, v)) = map.nominal_at(x, y) else {
                continue;
            };
            if !(0.0..=(w - 1) as f64).contains(&u) || !(0.0..=(h - 1) as f64).contains(&v) {
                continue;
            }
            let world = to.to_sky(u + 1., v + 1.);
            let back = from.to_pixel(world.0, world.1);
            if !back.is_some_and(|(a, b)| (a - x - 1.).hypot(b - y - 1.) < 0.03) {
                return Err("WCS does not round trip between these exposures".into());
            }
            checked += 1;
        }
    }
    if checked < 3 {
        return Err("too little valid WCS overlap".into());
    }
    let info = json!({"method":"wcs","grid_error_px":map.interpolation_error,"checked":checked});
    if drizzle {
        return Ok((Transform::Shift(drizzle::translation(from, to, w, h)?), info));
    }
    Ok((Transform::Sky(map), info))
}

#[derive(Default, Clone, Copy)]
struct Sum {
    total: f64,
    count: u32,
}

impl Sum {
    fn add(&mut self, v: f32) {
        if v.is_finite() {
            self.total += f64::from(v);
            self.count += 1;
        }
    }
    fn value(self, minimum: usize) -> f32 {
        if (self.count as usize) < minimum { f32::NAN } else { (self.total / f64::from(self.count)) as f32 }
    }
}

fn middle(a: &mut [f32]) -> f64 {
    let even = a.len().is_multiple_of(2);
    let i = a.len() / 2;
    let (below, v, _) = a.select_nth_unstable_by(i, f32::total_cmp);
    let hi = f64::from(*v);
    if even { (hi + f64::from(below.iter().copied().fold(f32::NEG_INFINITY, f32::max))) * 0.5 } else { hi }
}

fn robust_pixel(values: &mut [f32], deviations: &mut Vec<f32>, mode: Combine, sigma: f64) -> Sum {
    let n = values.len();
    if n == 0 {
        return Sum::default();
    }
    let med = middle(values);
    if mode == Combine::Median {
        return Sum { total: med * n as f64, count: n as u32 };
    }
    let mut result = Sum::default();
    deviations.clear();
    deviations.extend(values.iter().map(|&v| (f64::from(v) - med).abs() as f32));
    let limit = sigma * 1.4826 * middle(deviations);
    for &v in values.iter() {
        if n < 3 || (f64::from(v) - med).abs() <= limit {
            result.add(v);
        }
    }
    result
}

/// Separate contiguous planes avoid alignment padding on every pixel. Counts
/// are needed during accumulation only once part of a frame is missing.
#[derive(Default)]
struct Mean {
    sum: Vec<f64>,
    count: Vec<u32>,
    frames: u32,
}

fn paired_rows<L: Send, R: Send>(
    n: usize,
    w: usize,
    left: &mut [L],
    right: &mut [R],
    f: impl Fn(usize, &mut [L], &mut [R]) + Sync,
) {
    debug_assert_eq!(left.len(), right.len());
    let mut rows = left.chunks_mut(w).zip(right.chunks_mut(w)).collect::<Vec<_>>();
    par::rows(n, 1, &mut rows, |y, pair| {
        let (l, r) = &mut pair[0];
        f(y, l, r)
    });
}

enum Accumulator {
    Mean(Mean),
    Order(Vec<Vec<f32>>),
}
impl Accumulator {
    fn new(mode: Combine, size: usize, n: usize) -> Result<Self, String> {
        if mode == Combine::Mean {
            return Ok(Self::Mean(Mean { sum: vec![0.; size], ..Mean::default() }));
        }
        if size.saturating_mul(n) > 128 * 1024 * 1024 {
            return Err("median and clipped stacks need more than 512 MiB of sample storage. Use streaming --combine mean or fewer exposures".into());
        }
        Ok(Self::Order(Vec::with_capacity(n)))
    }
    fn add(&mut self, mut exposure: Vec<f32>, w: usize, transform: Transform, n: usize) -> Result<Vec<f32>, String> {
        use std::sync::atomic::Ordering;
        let h = exposure.len() / w;
        let identity = matches!(transform, Transform::Shift([0., 0.]));
        let used = AtomicBool::new(false);
        match self {
            Self::Mean(m) => {
                if identity && m.count.is_empty() && exposure.iter().all(|x| x.is_finite()) {
                    par::rows(n, w, &mut m.sum, |y, row| {
                        let input = &exposure[y * w..(y + 1) * w];
                        for (a, &v) in row.iter_mut().zip(input) {
                            *a += f64::from(v);
                        }
                    });
                    m.frames += 1;
                    return Ok(exposure);
                }
                if m.count.is_empty() {
                    m.count = vec![m.frames; m.sum.len()];
                }
                let integer = match &transform {
                    Transform::Shift([dx, dy]) if dx.fract() == 0. && dy.fract() == 0. => {
                        Some((*dx as isize, *dy as isize))
                    }
                    _ => None,
                };
                paired_rows(n, w, &mut m.sum, &mut m.count, |y, total, count| {
                    let mut any = false;
                    if let Some((dx, dy)) = integer {
                        let j = y as isize - dy;
                        if !(0..h as isize).contains(&j) || dx.unsigned_abs() >= w {
                            return;
                        }
                        let left = dx.max(0) as usize;
                        let right = w - (-dx).max(0) as usize;
                        let start = j as usize * w + (-dx).max(0) as usize;
                        for ((t, c), &v) in total[left..right]
                            .iter_mut()
                            .zip(&mut count[left..right])
                            .zip(&exposure[start..start + right - left])
                        {
                            if v.is_finite() {
                                *t += f64::from(v);
                                *c += 1;
                                any = true;
                            }
                        }
                    } else {
                        for (x, (t, c)) in total.iter_mut().zip(count).enumerate() {
                            let v = transform.sample(&exposure, w, h, x, y);
                            if v.is_finite() {
                                *t += f64::from(v);
                                *c += 1;
                                any = true;
                            }
                        }
                    }
                    if any {
                        used.store(true, Ordering::Relaxed);
                    }
                });
                m.frames += 1;
            }
            Self::Order(planes) => {
                if identity {
                    planes.push(std::mem::take(&mut exposure));
                    return Ok(exposure);
                }
                let mut out = vec![f32::NAN; w * h];
                par::rows(n, w, &mut out, |y, row| {
                    let mut any = false;
                    for (x, v) in row.iter_mut().enumerate() {
                        *v = transform.sample(&exposure, w, h, x, y);
                        any |= v.is_finite();
                    }
                    if any {
                        used.store(true, Ordering::Relaxed);
                    }
                });
                planes.push(out);
            }
        }
        if !used.load(Ordering::Relaxed) {
            return Err("no finite samples overlap the reference grid".into());
        }
        Ok(exposure)
    }
    fn finish(self, w: usize, o: &Options, n: usize, mut output: Vec<f32>) -> (Vec<f32>, Vec<u32>) {
        let count = match self {
            Self::Mean(m) => {
                debug_assert_eq!(output.len(), m.sum.len());
                if m.count.is_empty() {
                    par::rows(n, w, &mut output, |y, row| {
                        for (v, &t) in row.iter_mut().zip(&m.sum[y * w..(y + 1) * w]) {
                            *v = (t / f64::from(m.frames)) as f32;
                        }
                    });
                } else {
                    par::rows(n, w, &mut output, |y, row| {
                        let s = y * w;
                        for ((v, &total), &count) in row.iter_mut().zip(&m.sum[s..s + w]).zip(&m.count[s..s + w]) {
                            *v = Sum { total, count }.value(o.min_count);
                        }
                    });
                }
                m.count
            }
            Self::Order(planes) => {
                output.resize(planes[0].len(), 0.);
                let mut count = vec![0; output.len()];
                paired_rows(n, w, &mut output, &mut count, |y, row, numbers| {
                    let mut values = Vec::with_capacity(planes.len());
                    let mut deviations = Vec::with_capacity(planes.len());
                    for (x, (p, k)) in row.iter_mut().zip(numbers).enumerate() {
                        values.clear();
                        values.extend(planes.iter().map(|a| a[y * w + x]).filter(|v| v.is_finite()));
                        let sum = robust_pixel(&mut values, &mut deviations, o.combine, o.sigma.unwrap_or(3.5));
                        *p = sum.value(o.min_count);
                        *k = sum.count;
                    }
                });
                count
            }
        };
        (output, count)
    }
}

#[derive(Default)]
struct Headers {
    band: Option<String>,
    unit: Option<String>,
    time: Option<f64>,
    missing: [bool; 3],
}
impl Headers {
    fn check(&mut self, h: &crabfits::Header) -> Result<(), String> {
        if h.text("ACPROD").is_some_and(|p| p != "CALIB") {
            return Err("use the original exposures, not an already derived product".into());
        }
        for (i, dest, value, label) in
            [(0, &mut self.band, filter_name(h), "filters"), (1, &mut self.unit, h.text("BUNIT"), "pixel units")]
        {
            if let Some(s) = value.filter(|s| !s.trim().is_empty()) {
                if dest.as_ref().is_some_and(|x| x.trim() != s.trim()) {
                    return Err(format!("different {label} in the stack"));
                }
                *dest = Some(s);
            } else {
                self.missing[i] = true;
            }
        }
        if let Some(t) = h.float("EXPTIME").map_err(|e| e.to_string())?.filter(|t| *t > 0.) {
            if self.time.is_some_and(|a| (a - t).abs() > 1e-6 * a.max(t)) {
                return Err("different exposure times. Supply calibrated, equal exposures".into());
            }
            self.time = Some(t);
        } else {
            self.missing[2] = true;
        }
        Ok(())
    }
}

fn validate(o: &Options, paths: &[String]) -> Result<(), String> {
    check_output(&o.output)?;
    if paths.len() < 2 || paths.len() > 1 << 24 {
        return Err("expected at least two FITS exposures".into());
    }
    if o.min_count == 0 || o.min_count > paths.len() {
        return Err("--min-count must be from 1 to the input count".into());
    }
    if o.target.is_some() && o.align != Align::Auto {
        return Err("use --target without --align".into());
    }
    if o.integer && matches!(o.align, Align::None | Align::Wcs) {
        return Err("--integer requires translation registration".into());
    }
    if !o.max_shift.is_finite() || !(0.01..=1_000_000.).contains(&o.max_shift) {
        return Err("invalid --max-shift".into());
    }
    if o.combine == Combine::Clipped && paths.len() < 3 {
        return Err("clipping needs at least three input frames".into());
    }
    if o.sigma.is_some_and(|s| o.combine != Combine::Clipped || !(1.0..=50.).contains(&s)) {
        return Err("--sigma expects --combine clipped and a value from 1 to 50".into());
    }
    #[cfg(unix)]
    let mut ids = std::collections::HashSet::new();
    #[cfg(unix)]
    for path in paths {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).map_err(|why| format!("{path}: {why}"))?;
        if !ids.insert((meta.dev(), meta.ino())) {
            return Err(format!("{path}: duplicate exposure path"));
        }
    }
    #[cfg(not(unix))]
    for (i, path) in paths.iter().enumerate() {
        if paths[..i].iter().any(|a| fits::same_file(a, path)) {
            return Err(format!("{path}: duplicate exposure path"));
        }
    }
    Ok(())
}

pub(crate) fn process(o: &Options, verbose: bool, cancel: &AtomicBool) -> Result<serde_json::Value, String> {
    super::check_cancel(cancel)?;
    let paths = fits::paths(&o.files)?;
    validate(o, &paths)?;
    let n = threads(o.threads);
    let a = read(&paths[0], o.part, o.plane, n, vec![])?;
    let (w, h) = (a.width, a.height);
    if o.target.is_some_and(|[x, y]| x > w as f64 || y > h as f64) {
        return Err("--target outside the first exposure".into());
    }
    if o.extra.active() {
        return advanced::process(o, &paths, a, n, verbose, cancel);
    }
    let pixel_align =
        o.target.is_some() || o.align == Align::Stars || (o.align == Align::Auto && (a.sky.is_err() || o.integer));
    let anchors = pixel_align.then(|| align::measure(&a.pixels, w, h));
    let mut acc = Accumulator::new(o.combine, w * h, paths.len())?;
    let mut headers = Headers::default();
    headers.check(&a.header)?;
    let mut keys = metadata(&a.header, [0, 0], "STACK");
    keys.push(int("NCOMBINE", paths.len() as i64, "input frames"));
    keys.push(int("MINCOUNT", o.min_count as i64, "minimum required support"));
    keys.push(text("COMBINE", &format!("{:?}", o.combine), ""));
    if o.combine == Combine::Clipped {
        keys.push(fitsout::float("CLIPSIG", o.sigma.unwrap_or(3.5), "MAD sigma"));
    }
    keys.extend(history("Equal weights. No exposure or photometric scaling."));
    keys.extend(input_history(&paths[0], a.part, o.plane)?);
    let mut warnings = Vec::new();
    let mut entries =
        vec![json!({"file":paths[0],"method":"reference","part":a.part,"plane":o.plane,"applied_px":[0,0]})];
    let mut spare = acc.add(a.pixels, w, Transform::Shift([0.; 2]), n)?;
    for path in &paths[1..] {
        super::check_cancel(cancel)?;
        let b = read(path, o.part, o.plane, n, spare)?;
        if (b.width, b.height) != (w, h) {
            return Err(format!("{path}: different dimensions. Expected {w} by {h}"));
        }
        headers.check(&b.header).map_err(|e| format!("{path}: {e}"))?;
        let (transform, mut info) =
            registration(o, anchors.as_ref(), a.sky.as_ref().ok(), &b, n).map_err(|e| format!("{path}: {e}"))?;
        info["file"] = json!(path);
        info["part"] = json!(b.part);
        info["plane"] = json!(o.plane);
        let method = info["method"].as_str().unwrap();
        let log = if let Transform::Shift([dx, dy]) = &transform {
            format!("{method} applied dx={dx:.6} dy={dy:.6} pixels")
        } else {
            "WCS projection, bilinear sampling".to_string()
        };
        if verbose || !o.json {
            eprintln!("{path}  {log}");
        }
        keys.extend(input_history(path, b.part, o.plane)?);
        keys.extend(history(&log));
        entries.push(info);
        spare = acc.add(b.pixels, w, transform, n)?;
    }
    for (absent, label) in headers.missing.into_iter().zip(["filter", "pixel unit", "exposure time"]) {
        if absent {
            warnings.push(format!("Missing {label} in at least one header. Check comparable inputs."));
        }
    }
    if a.sky.is_err() && a.header.has("CTYPE1") {
        warnings.push("Unsupported spatial WCS omitted. Use pixel coordinates.".into());
    }
    if entries.iter().any(|e| e["method"] == "target") {
        warnings.push("One target defines the shift. Rotation and the rest of the field are unverified.".into());
    }
    if entries.iter().any(|e| e["method"] == "wcs") {
        warnings
            .push("Registration trusts the header WCS. The reported grid error is interpolation error only.".into());
    }
    if o.align == Align::None {
        warnings.push("Alignment was assumed, not measured.".into());
    }
    super::check_cancel(cancel)?;
    let (pixels, counts) = acc.finish(w, o, n, spare);
    let len = pixels.len();
    let (finite, all, overlap) = if counts.is_empty() {
        (len, len, len)
    } else {
        counts.iter().fold((0usize, 0usize, 0usize), |(v, a, b), &c| {
            (
                v + usize::from(c as usize >= o.min_count),
                a + usize::from(c as usize == paths.len()),
                b + usize::from(c >= 2),
            )
        })
    };
    // FITS BITPIX=8 is unsigned. Above 255 inputs, every allowed count
    // remains exactly representable in a 32-bit floating-point plane.
    let bytes;
    let floats;
    let coverage = if paths.len() <= 255 {
        bytes =
            if counts.is_empty() { vec![paths.len() as u8; len] } else { counts.iter().map(|&v| v as u8).collect() };
        Data::U8(&bytes)
    } else {
        floats =
            if counts.is_empty() { vec![paths.len() as f32; len] } else { counts.iter().map(|&v| v as f32).collect() };
        Data::F32(&floats)
    };
    drop(counts);
    if finite == 0 || overlap == 0 {
        return Err("no usable overlap at the requested support".into());
    }
    for msg in &warnings {
        keys.extend(history(msg));
        if !o.json || verbose {
            eprintln!("Warning: {msg}");
        }
    }
    let hdus = [
        Hdu { name: "STACK", w, h, cards: keys, data: Data::F32(&pixels) },
        Hdu { name: "NEXP", w, h, cards: coverage_keys(&a.header, paths.len()), data: coverage },
    ];
    super::check_cancel(cancel)?;
    fitsout::create(&o.output, &hdus)?;
    Ok(serde_json::json!({"schema":"astrocrab.stack","version":1,"width":w,"height":h,"output":o.output,
            "combine":format!("{:?}",o.combine).to_lowercase(),"min_count":o.min_count,"inputs":entries,
            "finite_pixels":finite,"full_support":all,"overlap":overlap,"warnings":warnings}))
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let summary = process(o, verbose, &AtomicBool::new(false))?;
    if o.json {
        println!("{summary}");
    } else {
        println!(
            "{}  {} frames  {:?}  {}/{} pixels with full support  NEXP in HDU 1",
            o.output.display(),
            summary["retained"].as_u64().unwrap_or(summary["inputs"].as_array().unwrap().len() as u64),
            o.combine,
            summary["full_support"],
            summary["width"].as_u64().unwrap() * summary["height"].as_u64().unwrap()
        );
    }
    Ok(ExitCode::SUCCESS)
}
