//! Shared local series input, exposure provenance and output policy.
use crate::aperture::Raster;
use crate::fits::{self, Image};
use crate::geo::Position;
use crate::moving::frames::{self, Exposure, Load, Time};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub(crate) struct Inputs {
    /// FITS files or folders in input order. Folders expand in file name order
    #[arg(required = true, value_name = "FITS")]
    pub files: Vec<String>,
    /// Image HDU, from zero. By default use the first image with celestial WCS
    #[arg(long)]
    pub part: Option<usize>,
    /// One-based plane, axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    pub plane: usize,
    /// Worker threads per exposure. Each image is released before the next
    #[arg(long, value_parser=clap::value_parser!(u16).range(1..))]
    pub threads: Option<u16>,
}

impl Inputs {
    pub fn threads(&self) -> usize {
        self.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from)
    }
}

#[derive(clap::Args)]
pub(crate) struct Output {
    /// Print one JSON document
    #[arg(long)]
    pub json: bool,
    /// Save a detailed JSON report in a new file
    #[arg(long, value_name = "FILE")]
    pub report: Option<PathBuf>,
    /// Save a compact CSV in a new file
    #[arg(long, value_name = "FILE")]
    pub csv: Option<PathBuf>,
}

pub(crate) fn count(n: usize, unit: &str) -> String {
    if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") }
}

pub(crate) fn new_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    let mut f = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(contents).and_then(|_| f.flush()).map_err(|e| format!("{}: {e}", path.display()))
}

impl Output {
    pub fn check(&self, image: &str) -> Result<(), String> {
        if self.csv.is_some() && self.csv == self.report {
            return Err("give the CSV and JSON different paths".into());
        }
        for (flag, path) in [("report", &self.report), ("csv", &self.csv)] {
            if let Some(p) = path {
                if p.symlink_metadata().is_ok() {
                    return Err(format!("--{flag}: {} already exists. Choose a new file", p.display()));
                }
                fits::refuse_over_image(flag, image, p)?;
            }
        }
        Ok(())
    }

    pub fn finish<T: Serialize>(&self, doc: &T, table: csv::Writer<Vec<u8>>, human: &str) -> Result<(), String> {
        let bytes = || serde_json::to_vec(doc).map_err(|e| e.to_string());
        let serialized = (self.json || self.report.is_some()).then(bytes).transpose()?;
        if let Some(path) = &self.csv {
            new_file(path, &table.into_inner().map_err(|e| e.to_string())?)?;
        }
        if let Some(path) = &self.report {
            new_file(path, serialized.as_deref().unwrap_or_default())?;
        }
        let mut out = std::io::stdout().lock();
        let data = if self.json { serialized.as_deref().unwrap_or_default() } else { human.trim_end().as_bytes() };
        match out.write_all(data).and_then(|_| out.write_all(b"\n")) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

pub(crate) fn epoch(h: &crabfits::Header) -> Option<f64> {
    if h.text("TIMESYS").is_some_and(|s| !s.trim().eq_ignore_ascii_case("UTC")) {
        return None;
    }
    let t = frames::header_time(h, fits::date(h).ok().flatten()).ok()?;
    Some(crate::geo::julian_epoch(t.utc))
}

pub(crate) fn field_pos(v: &Value) -> Result<Position, String> {
    let number = |name: &str| v[name].as_f64().ok_or_else(|| format!("missing number {name}"));
    Position::new(number("ra")?, number("dec")?)
}

pub(crate) fn read_selection(path: &Path) -> Result<Value, String> {
    let s: Value = serde_json::from_reader(std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if s["schema"] != "astrocrab.view.selection" || s["version"] != 1 {
        return Err("expected a selection JSON from the native viewer".into());
    }
    Ok(s)
}
pub(crate) fn selection(path: &Path, exposures: &[Exposure]) -> Result<Position, String> {
    let s = read_selection(path)?;
    // Selections from 0.6.3 always referred to the first plane.
    let plane = match s.get("plane") {
        None => 1,
        Some(p) => p.as_u64().filter(|n| *n > 0).ok_or("invalid FITS plane in viewer selection")?,
    };
    let input = exposures
        .iter()
        .find(|f| s["sha256"] == f.sha256 && s["part"] == f.image.part && plane == f.image.plane as u64)
        .ok_or("selection has no matching FITS checksum, HDU and plane in this series")?;
    let pixel = |axis: &str| s["target_pixel"][axis].as_f64().ok_or("selection has no target pixel");
    let p = input.image.at(pixel("x")?, pixel("y")?)?;
    let q = field_pos(&s["sky"])?;
    if !p.separation(&q).is_finite() || p.separation(&q) > (0.03 * input.scale).max(0.001) {
        return Err("selection and image disagree about the sky position".into());
    }
    Ok(p)
}

#[derive(Serialize, Debug)]
pub(crate) struct Provenance {
    pub pixels_sha256: String,
    pub exposure_ids: Vec<String>,
    pub filter: Option<String>,
    pub instrument: Option<String>,
    pub excluded: Vec<String>,
    #[serde(skip)]
    size: (usize, usize),
    #[serde(skip)]
    signs: Vec<(u64, u64)>,
}

pub(crate) fn exposure_key(key: &str) -> bool {
    matches!(key, "EXPID" | "EXPNUM" | "FRAMEID" | "ROOTNAME" | "EXP_ID" | "EXPOSID") || key.starts_with("IMCMB")
}

pub(crate) fn combined(h: &crabfits::Header) -> bool {
    ["NCOMBINE", "NEXP", "NCOADD", "NCOMB"].iter().any(|k| h.float(k).ok().flatten().is_some_and(|n| n > 1.))
        || h.cards().filter(|c| c.key.starts_with("IMCMB") && c.valued).count() > 1
}

fn signature(r: Raster<'_>, image: &Image) -> Provenance {
    use aws_lc_rs::digest;
    let mut hash = digest::Context::new(&digest::SHA256);
    hash.update(&(r.width as u64).to_le_bytes());
    hash.update(&(r.height as u64).to_le_bytes());
    let mut buf = [0_u8; 8192];
    for values in r.pixels.chunks(buf.len() / 4) {
        for (p, b) in values.iter().zip(buf.as_chunks_mut::<4>().0.iter_mut()) {
            let v = if p.is_nan() {
                f32::NAN
            } else if *p == 0. {
                0.
            } else {
                *p
            };
            b.copy_from_slice(&v.to_le_bytes());
        }
        hash.update(&buf[..values.len() * 4]);
    }
    provenance(r, image, hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn provenance(r: Raster<'_>, image: &Image, pixels_sha256: String) -> Provenance {
    // A conservative shared-noise check, also sensitive to an affine rescaling
    // of the pixels. Filter out smooth sky gradients with a second difference.
    let mut signs = vec![(0u64, 0u64); 64];
    let len = r.pixels.len();
    let n = 4096.min(len / 3);
    for j in 0..n {
        let i = j * len / n;
        if i % r.width + 2 >= r.width || i + 2 >= len {
            continue;
        }
        let a = r.pixels[i] - 2. * r.pixels[i + 1] + r.pixels[i + 2];
        if a.is_finite() && a != 0. {
            let bit = 1 << (j % 64);
            signs[j / 64].0 |= bit;
            if a > 0. {
                signs[j / 64].1 |= bit;
            }
        }
    }
    let h = &image.header;
    let text = |k: &str| h.text(k).map(|s| crate::model::clean(s.trim())).filter(|s| !s.is_empty());
    let mut exposure_ids: Vec<_> = h
        .cards()
        .filter(|c| c.valued && exposure_key(c.key))
        .filter_map(|c| text(c.key))
        .filter(|s| !matches!(s.to_ascii_uppercase().as_str(), "UNKNOWN" | "NONE" | "N/A" | "NULL" | "0"))
        .collect();
    exposure_ids.sort();
    exposure_ids.dedup();
    let mut excluded = Vec::new();
    if combined(h) {
        excluded.push("combined_exposures".into());
    }
    if text("TIMESYS").is_some_and(|s| !s.eq_ignore_ascii_case("UTC")) {
        excluded.push("unsupported_time_scale".into());
    }
    Provenance {
        pixels_sha256,
        signs,
        size: (r.width, r.height),
        exposure_ids,
        excluded,
        filter: text("FILTER").or_else(|| text("BAND")),
        instrument: text("INSTRUME").or_else(|| text("TELESCOP")),
    }
}

pub(crate) fn shared_noise(a: &Provenance, b: &Provenance) -> bool {
    if a.size != b.size {
        return false;
    }
    let (mut n, mut disagree) = (0, 0);
    for (&(aa, av), &(ba, bv)) in a.signs.iter().zip(&b.signs) {
        let valid = aa & ba;
        n += valid.count_ones();
        disagree += ((av ^ bv) & valid).count_ones();
    }
    n >= 512 && disagree.min(n - disagree) * 100 < 34 * n
}

/// Reject overlap conservatively even between instruments. A positive duration
/// and a UTC midpoint are required for an independent measurement.
pub(crate) fn overlap(a: &Time, b: &Time) -> bool {
    let time = (a.utc - b.utc).num_microseconds().map_or(f64::INFINITY, |s| s.unsigned_abs() as f64 / 1e6);
    time < 0.5 * (a.exposure_s.unwrap_or_default() + b.exposure_s.unwrap_or_default()) - 0.000001 || time == 0.
}

fn exclude(p: &mut Provenance, e: &Exposure, provenance: &[Provenance], exposures: &[Exposure]) {
    match &e.time {
        None => p.excluded.push("unknown_time".into()),
        Some(t) if !t.exposure_s.is_some_and(|s| s > 0. && s <= 86400.) => p.excluded.push("unknown_duration".into()),
        Some(_) => (),
    }
    for (prev, f) in provenance.iter().zip(exposures) {
        let reason = if e.sha256 == f.sha256 {
            "same_file"
        } else if p.pixels_sha256 == prev.pixels_sha256 {
            "same_pixels"
        } else if p.exposure_ids.iter().any(|s| prev.exposure_ids.contains(s)) {
            "shared_exposure_id"
        } else if shared_noise(p, prev) {
            "shared_noise_suspected"
        } else if prev.excluded.is_empty() && e.time.iter().zip(&f.time).any(|(a, b)| overlap(a, b)) {
            "overlapping_times"
        } else {
            continue;
        };
        p.excluded.push(format!("{reason}:{}", f.index + 1));
        break;
    }
}

pub(crate) struct Series<T> {
    pub frames: Vec<Exposure>,
    pub provenance: Vec<Provenance>,
    pub extra: Vec<T>,
    pub skipped: Vec<Value>,
}

impl<T> Series<T> {
    pub fn eligible(&self, i: usize) -> bool {
        self.provenance[i].excluded.is_empty()
    }
    pub fn dated(&self) -> Vec<usize> {
        let mut ids: Vec<_> = (0..self.frames.len()).filter(|&i| self.eligible(i)).collect();
        ids.sort_by_key(|&i| self.frames[i].time.as_ref().map(|t| t.utc));
        ids
    }
    pub fn describe(&self) -> Vec<Value> {
        self.frames
            .iter()
            .map(|e| {
                json!({
                    "frame":e.index+1, "file":crate::model::clean(&e.file),"sha256":e.sha256,
                    "part":e.image.part,"plane":e.image.plane,"width":e.image.width,"height":e.image.height,
                    "utc":e.time.as_ref().map(|t|t.utc),"exposure_s":e.time.as_ref().and_then(|t|t.exposure_s),
                    "time_source":e.time.as_ref().map(|t|t.source),"time_problem":e.time_problem,
                    "arcsec_per_pixel":e.scale,"fwhm_px":e.fwhm_px,"sky":e.sky_level,"noise":e.noise,
                    "saturation":e.saturation,"notes":e.notes,"provenance":self.provenance[e.index],
                    "counts_for_repetition":self.eligible(e.index)
                })
            })
            .collect()
    }
}

pub(crate) fn read_series<T>(
    i: &Inputs,
    threshold: f32,
    verbose: bool,
    inspect: impl Fn(Raster<'_>, &Image) -> T,
) -> Result<Series<T>, String> {
    let paths = fits::paths(&i.files)?;
    if i.plane == 0 || !(2.0..=1000.0).contains(&threshold) {
        return Err("expected a one-based plane and a threshold from 2 to 1000".into());
    }
    let load =
        Load { threshold, min_size: 3, threads: i.threads(), part: i.part, supplied: None, spare: Default::default() };
    let mut series = Series { frames: vec![], provenance: vec![], extra: vec![], skipped: vec![] };
    for path in paths {
        let result = frames::load_slice(
            &path,
            series.frames.len(),
            &load,
            i.plane,
            |r, img| (signature(r, img), inspect(r, img)),
            true,
        );
        let (e, (mut p, extra)) = match result {
            Err(reason) => {
                series.skipped.push(json!({"file":crate::model::clean(&path),"reason":reason}));
                continue;
            }
            Ok(r) => r,
        };
        if !e.scale.is_finite() || e.scale <= 0. || Position::new(e.centre.0, e.centre.1).is_err() {
            series.skipped.push(json!({"file":crate::model::clean(&path),"reason":"unusable celestial transform"}));
            continue;
        }
        exclude(&mut p, &e, &series.provenance, &series.frames);
        if verbose {
            eprintln!("{}   {}   {:?}", crate::model::clean(&path), count(e.dets.len(), "detection"), p.excluded);
        }
        series.frames.push(e);
        series.provenance.push(p);
        series.extra.push(extra);
    }
    if series.frames.is_empty() {
        return Err(format!(
            "no usable FITS images with WCS. First error: {}",
            series.skipped.first().and_then(|s| s["reason"].as_str()).unwrap_or("empty input")
        ));
    }
    let first: Option<DateTime<Utc>> = series.frames.iter().filter_map(|e| e.time.as_ref().map(|t| t.utc)).min();
    if let Some(start) = first {
        for e in &mut series.frames {
            if let Some(t) = &e.time {
                e.t = (t.utc - start).num_microseconds().unwrap_or(0) as f64 / 1e6;
            }
        }
    }
    Ok(series)
}
