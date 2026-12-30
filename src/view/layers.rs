//! Reproject a display layer onto the science plane. Neither detections nor
//! photometry ever use the interpolated samples. All coordinates are FITS 1-based.
use super::counterparts::{self, Metadata, Review, Targets};
use super::photometry::{Calibration, Epoch};
use super::{Options, Raster, Stats, basename, clean};
use crate::{cutout::survey, detect, fits::Image, geo::Position};
use crabfits::Sky;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub sha: String,
    pub survey: Option<Arc<Vec<u8>>>,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    crate::annotate::draw::base64(d.as_ref())
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    File(PathBuf),
    Survey(&'static survey::Survey, &'static str),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => basename(&path.to_string_lossy()),
            Self::Survey(s, b) => format!("{} · {b}", s.name),
        }
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        let (key, band) = spec.split_once(':').ok_or("Use --survey NAME:BAND, for example legacy:g")?;
        let s = survey::SURVEYS
            .iter()
            .find(|s| s.is_called(key))
            .ok_or_else(|| format!("Unknown survey {key}. Use legacy, ps1 or decaps"))?;
        let b = s
            .bands()
            .iter()
            .find(|(b, _)| b.eq_ignore_ascii_case(band))
            .ok_or_else(|| format!("{} has no band {band}", s.name))?;
        Ok(Self::Survey(s, b.0))
    }
}

pub(super) fn sources(o: &Options) -> Result<Vec<Source>, String> {
    let mut list = Vec::new();
    for file in &o.overlay {
        list.push(Source::File(file.clone()));
    }
    for key in &o.survey {
        list.push(Source::parse(key)?);
    }
    if list.len() > 8 {
        return Err("Use at most eight comparison layers".into());
    }
    Ok(list)
}

pub(super) fn label(name: &str, im: &Image) -> String {
    let h = &im.header;
    let wise =
        ["TELESCOP", "INSTRUME", "ORIGIN"].iter().filter_map(|k| h.text(k)).any(|x| x.to_uppercase().contains("WISE"));
    let band = h
        .text("FILTER")
        .or_else(|| h.text("BAND"))
        .or_else(|| h.text(&format!("BAND{}", im.plane - 1)))
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "band unknown".into());
    let band = if wise && matches!(band.trim(), "1" | "2" | "3" | "4") { format!("W{band}") } else { band };
    // WISE L1b DATE_OBS already describes the midpoint. Never add half an exposure twice.
    let date = im
        .date
        .map(|v| v.format("%Y-%m-%d %H:%M:%S").to_string())
        .or_else(|| h.text("DATE-OBS").or_else(|| h.text("DATE_OBS")).map(|d| clean(&d).replace('T', " ")))
        .unwrap_or_else(|| "date unknown".into());
    format!("{} · {date} · {name}", clean(&band))
}

pub(super) struct Plane {
    label: String,
    credit: String,
    pub(super) sky: Sky,
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) pixels: Vec<f32>,
}

pub(super) struct Layer {
    pub review: Arc<Review>,
    pub snapshot: Snapshot,
    pub label: String,
    pub credit: String,
    pub coverage: f64,
    pub pixels: Vec<f32>,
    pub stats: Stats,
}

// Reject unsupported corrections instead of drawing convincing but misplaced stars.
fn check(im: &Image) -> Result<(), String> {
    let h = &im.header;
    if ["CPDIS1", "CPDIS2", "D2IMDIS1", "D2IMDIS2", "DET2IM1", "DET2IM2", "DP1", "DP2"].iter().any(|k| h.has(k))
        || h.text("RADESYS").zip(h.text("RADECSYS")).is_some_and(|(a, b)| a != b)
        || h.has("A_ORDER") != h.has("B_ORDER")
        || h.text("CTYPE1").is_some_and(|v| v.ends_with("-SIP") != h.has("A_ORDER"))
    {
        return Err("Unsupported WCS distortion or conflicting sky frames".into());
    }
    if im.width * im.height > 64_000_000. {
        return Err("Use a cutout for comparison above 64 million pixels per plane".into());
    }
    Ok(())
}

fn remote(
    target: &Image,
    s: &'static survey::Survey,
    b: &'static str,
    saved: Option<&Snapshot>,
) -> Result<(Plane, Snapshot, Calibration), String> {
    let (w, h) = (target.width, target.height);
    let at = |x, y| {
        let (ra, dec) = target.sky().to_sky(x, y);
        Position { ra, dec }
    };
    let centre = at((w + 1.) / 2., (h + 1.) / 2.);
    let side = [(0.5, 0.5), (0.5, h + 0.5), (w + 0.5, 0.5), (w + 0.5, h + 0.5)]
        .into_iter()
        .map(|(x, y)| 2. * centre.separation(&at(x, y)))
        .fold(0., f64::max)
        .min(survey::largest_side(s));
    let (shot, bytes) = if let Some(saved) = saved {
        let bytes = saved.survey.clone().ok_or("Missing saved cutout")?;
        let shot = survey::retained(&bytes, s, b, centre, side).map_err(|e| e.to_string())?;
        (shot, bytes)
    } else {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let net = crate::net::Net::new()?;
        let raw = std::cell::RefCell::new(Vec::new());
        let ask = async |url| {
            let answer = net.get(url, crate::engine::MAX_BYTES, 40, true).await?;
            if answer.status.is_success() {
                raw.replace(answer.body.clone());
            }
            Ok(answer)
        };
        let answer = rt.block_on(survey::reference(&ask, s, b, centre, side)).map_err(|e| e.to_string())?;
        let survey::Reference::Shot(shot) = answer else { return Err(format!("No coverage from {} {b}", s.name)) };
        (*shot, Arc::new(raw.into_inner()))
    };
    let calibration = Calibration::from_header(&shot.header, Some((s.name, b)));
    let snapshot = Snapshot { sha: digest(&bytes), survey: Some(bytes) };
    Ok((
        Plane {
            label: format!("{b} · {} · {}", s.years, s.name),
            credit: s.credit.into(),
            sky: shot.sky,
            w: shot.side,
            h: shot.side,
            pixels: shot.pixels,
        },
        snapshot,
        calibration,
    ))
}

pub(super) fn sample(p: &Plane, x: f64, y: f64) -> f32 {
    // A masked nearest pixel stays masked. At the boundary of a bad pixel
    // use only finite neighbours, so a single gap does not blank four pixels.
    let snap = |v: f64| if (v - v.round()).abs() < 1e-7 { v.round() } else { v };
    let (x, y) = (snap(x) - 1., snap(y) - 1.);
    if !(0. ..=(p.w - 1) as f64).contains(&x) || !(0. ..=(p.h - 1) as f64).contains(&y) {
        return f32::NAN;
    }
    let (i, j) = (x as usize, y as usize);
    let a = j * p.w + i;
    let b = if x.fract() == 0. { a } else { a + 1 };
    let d = if y.fract() == 0. { 0 } else { p.w };
    let v = |index: usize| f64::from(p.pixels[index]);
    if !p.pixels[y.round() as usize * p.w + x.round() as usize].is_finite() {
        return f32::NAN;
    }
    let (u, t) = (x.fract(), y.fract());
    let mut total = 0.;
    let mut weight = 0.;
    for (index, k) in [(a, (1. - u) * (1. - t)), (b, u * (1. - t)), (a + d, (1. - u) * t), (b + d, u * t)] {
        let value = v(index);
        if value.is_finite() {
            total += value * k;
            weight += k;
        }
    }
    (total / weight) as f32
}

fn align(
    target: &Image,
    p: Plane,
    threads: usize,
    mut review: Review,
    targets: &Targets,
    snapshot: Snapshot,
) -> Result<Layer, String> {
    let (w, h) = (target.width as usize, target.height as usize);
    let mut pixels = vec![f32::NAN; w * h];
    let rows = h.div_ceil(threads.clamp(1, 32));
    let sky = target.sky();
    let fill = |start: usize, block: &mut [f32]| {
        for (dy, line) in block.chunks_mut(w).enumerate() {
            let y = (start + dy + 1) as f64;
            for (i, pixel) in line.iter_mut().enumerate() {
                let x = (i + 1) as f64;
                let (ra, dec) = sky.to_sky(x, y);
                let Some((u, v)) = p.sky.to_pixel(ra, dec) else { continue };
                let value = sample(&p, u, v);
                if !value.is_finite() {
                    continue;
                }
                let (r, d) = p.sky.to_sky(u, v);
                if sky.to_pixel(r, d).is_some_and(|(a, b)| (a - x).hypot(b - y) <= 0.01) {
                    *pixel = value;
                }
            }
        }
    };
    if rows == h || pixels.len() < 65536 {
        fill(0, &mut pixels)
    } else {
        std::thread::scope(|scope| {
            for (ix, block) in pixels.chunks_mut(rows * w).enumerate() {
                let fill = &fill;
                scope.spawn(move || fill(ix * rows, block));
            }
        });
    }
    let count = pixels.iter().filter(|v| v.is_finite()).count();
    if count == 0 {
        return Err("No usable WCS overlap. Check the sky position, WCS and masks.".into());
    }
    let stats = Stats::new(&pixels, w);
    review.charts(targets, &pixels, w, &stats);
    Ok(Layer {
        review: Arc::new(review),
        snapshot,
        label: p.label,
        credit: p.credit,
        coverage: count as f64 / pixels.len() as f64,
        stats,
        pixels,
    })
}

pub(super) fn load(
    src: &Source,
    target: &Image,
    threads: usize,
    targets: &Targets,
    saved: Option<&Snapshot>,
) -> Result<Layer, String> {
    check(target)?;
    let (mut plane, meta, snapshot) = match src {
        Source::File(path) => {
            let name = path.to_str().ok_or("Invalid UTF-8 path")?;
            let sha = crate::identify::sha256(name)?;
            let (f, im) = crate::fits::open_with_pixels(name)?;
            check(&im)?;
            let raw = detect::read_plane(f, Some(im.part), 1, threads, Vec::new())?;
            if crate::identify::sha256(name)? != sha {
                return Err("Comparison FITS changed while reading".into());
            }
            let calibration = Calibration::from_header(&im.header, None);
            let epoch = Epoch::new(&im, calibration.raster(&raw.pixels, raw.width, raw.height), "");
            let meta = Metadata {
                epoch: Some(epoch),
                calibration,
                date: counterparts::date(&im),
                gain: raw.units.gain,
                saturation: raw.units.saturation,
                skip: crate::fits::display_notice(im.header.text("ACPROD").as_deref()).map(str::to_owned),
            };
            (
                Plane {
                    label: label(&src.name(), &im),
                    credit: format!("HDU {} · Plane 1", im.part),
                    w: im.width as usize,
                    h: im.height as usize,
                    sky: im.sky().clone(),
                    pixels: raw.pixels,
                },
                meta,
                Snapshot { sha, survey: None },
            )
        }
        Source::Survey(s, b) => {
            let (plane, snap, calibration) = remote(target, s, b, saved)?;
            (
                plane,
                Metadata {
                    date: None,
                    gain: calibration.gain,
                    saturation: calibration.saturation,
                    skip: None,
                    calibration,
                    epoch: None,
                },
                snap,
            )
        }
    };
    if saved.is_some_and(|s| s.sha != snapshot.sha) {
        return Err("Comparison layer checksum changed".into());
    }
    let review = counterparts::measure(target, targets, &mut plane, meta, threads);
    align(target, plane, threads, review, targets, snapshot)
}

pub(super) fn embed(
    data: &mut Value,
    im: Option<&Image>,
    o: &Options,
    threads: usize,
    pixels: &[f32],
) -> Result<(), String> {
    let sources = sources(o)?;
    if sources.is_empty() {
        return Ok(());
    }
    let im = im.ok_or("Comparison requires sky coordinates. Solve the primary FITS first.")?;
    let (w, h) = (im.width as usize, im.height as usize);
    let bin = usize::from(o.bin.unwrap_or(1));
    if w.div_ceil(bin).saturating_mul(h.div_ceil(bin)).saturating_mul(sources.len()) > 64_000_000 {
        return Err("More than 64 million overlay display samples. Use --bin or fewer layers.".into());
    }
    let targets = Targets::new(data, pixels, im);
    let mut summaries: Vec<_> = targets.primary.readings.iter().map(|_| super::evidence::Summary::default()).collect();
    let mut previous = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for src in sources {
        let mut b = load(&src, im, threads, &targets, None).map_err(|e| format!("{}: {e}", src.name()))?;
        let map = b.stats.mapping(o.display(), None, o.contrast.unwrap_or(super::scale::CONTRAST));
        let mut row = json!({"label":b.label,"credit":b.credit,"coverage":b.coverage});
        if !seen.insert(b.review.fingerprint.clone()) {
            Arc::get_mut(&mut b.review).unwrap().relation = "Duplicate layer";
        } else if b
            .review
            .epoch
            .as_ref()
            .is_some_and(|ep| previous.iter().any(|old: &Arc<super::photometry::Epoch>| ep.related(old)))
        {
            Arc::get_mut(&mut b.review).unwrap().relation = "Related layer";
        }
        if let Some(ep) = &b.review.epoch {
            previous.push(ep.clone());
        }
        for (sum, grade) in summaries.iter_mut().zip(&b.review.grades) {
            if let Some(g) = grade {
                sum.add(g.effective(b.review.relation))
            }
        }
        row["checks"] = b.review.page();
        row["sha256"] = json!(b.snapshot.sha);
        row["picture"] = Raster { pixels: &b.pixels, w, h, bin, map }.page()?;
        entries.push(row);
    }
    data["evidence"] = Value::Array(summaries.iter().map(|s| json!({"label":s.label(),"counts":s})).collect());
    data["primary_photometry"] = json!({"calibration":targets.primary.calibration,"rows":targets.primary.readings});
    data["primary_label"] = json!(label(&basename(&o.image), im));
    data["overlays"] = Value::Array(entries);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tiny() -> Plane {
        Plane {
            label: "tiny".into(),
            credit: String::new(),
            w: 2,
            h: 2,
            sky: crate::fits::open("site/sky.fits").unwrap().sky().clone(),
            pixels: vec![0., 10., 20., 30.],
        }
    }
    #[test]
    fn bilinear_centres_bounds_and_mask() {
        let mut p = tiny();
        assert_eq!(sample(&p, 1.25, 1.75), 17.5);
        assert_eq!(sample(&p, 2., 2.), 30.);
        for x in [0.99, 2.1, f64::NAN] {
            assert!(sample(&p, x, 1.).is_nan());
        }
        p.pixels[1] = f32::NAN;
        assert!(sample(&p, 1.75, 1.25).is_nan());
        assert_eq!(sample(&p, 1.25, 1.), 0.);
        assert_eq!(sample(&p, 1., 2.), 20.);
    }
    #[test]
    fn same_grid_is_an_exact_replay_even_across_thread_counts() {
        let a = crate::fits::open("site/sky.fits").unwrap();
        let data = detect::read_file("site/sky.fits", None, 1).unwrap();
        for n in [1, 4] {
            let b =
                load(&Source::File("site/sky.fits".into()), &a, n, &Targets::new(&Value::Null, &data.pixels, &a), None)
                    .unwrap();
            assert!(b.label.starts_with("r · date unknown"));
            assert_eq!(b.pixels, data.pixels);
        }
    }
    #[test]
    fn named_survey_bands_are_explicit() {
        assert_eq!(Source::parse("ps1:Y").unwrap().name(), "Pan-STARRS DR1 · y");
        assert!(Source::parse("legacy:y").is_err());
        assert!(Source::parse("decaps").is_err());
    }
}
