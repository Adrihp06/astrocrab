//! Selection, detector calibration and positive-outlier rejection.
//! Combine inside an exposure before rejecting or counting across epochs.
use super::{
    Align, Combine, Extra, Headers, Options, Transform, Weight,
    calibration::Calibration,
    check_output, coverage_keys, detect,
    drizzle::{self, Grid},
    fitsout::{self, Data, Hdu, float, history, int, text},
    input_history, metadata, par, read, registration,
};
use crate::aperture::median;
use crate::imaging::{align, check_cancel, filter, quality};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

struct Frame {
    pixels: Vec<f32>,
    transform: Transform,
    shift: [f64; 2],
    weight: f64,
    sigma: f64,
}

fn options(o: &Options, count: usize) -> Result<(usize, Option<Grid>), String> {
    let x = &o.extra;
    let keep = x.retained(count, o.min_count, o.combine, o.align, o.integer)?;
    let grid = if let Some(s) = x.drizzle {
        let side = x.pixfrac.unwrap_or(0.8);
        if !(0.1..=1.).contains(&side) {
            return Err("--pixfrac must be from 0.1 to 1".into());
        }
        Some(Grid { scale: s as usize, side })
    } else {
        if x.pixfrac.is_some() {
            return Err("--pixfrac requires --drizzle".into());
        }
        None
    };
    Ok((keep, grid))
}

#[derive(Clone, Copy, Default)]
struct Sample {
    value: f32,
    count: u32,
    relative: f32,
    rejected: u32,
}

struct Reducer<'a> {
    frames: &'a [Frame],
    w: usize,
    grid: Option<Grid>,
    flux_factor: f64,
    mode: Combine,
    sigma: f64,
    cosmic: bool,
    min_count: usize,
}

#[derive(Default)]
struct Buffer {
    samples: Vec<(f64, f64, f64)>,
    scratch: Vec<f64>,
}

impl Reducer<'_> {
    fn pixel(&self, x: usize, y: usize, b: &mut Buffer) -> Sample {
        b.samples.clear();
        let mut total = 0.;
        let mut weight = 0.;
        let mut count = 0;
        let robust = self.mode != Combine::Mean || self.cosmic;
        for f in self.frames {
            let (v, area) = if let Some(g) = self.grid {
                g.sample(&f.pixels, self.w, [x, y], f.shift)
            } else {
                (f64::from(f.transform.sample(&f.pixels, self.w, f.pixels.len() / self.w, x, y)), 1.)
            };
            if !v.is_finite() || area <= 0. {
                continue;
            }
            let gain = f.weight * area;
            if robust {
                b.samples.push((v, gain, f.sigma));
            }
            weight += gain;
            total += gain * v;
            count += 1;
        }
        let initial = count;
        if count > 0 && robust {
            b.scratch.clear();
            // Do not round the median of fractional drops. When the MAD
            // vanishes a rounding error could reject all identical samples.
            b.scratch.extend(b.samples.iter().map(|r| r.0));
            let centre = median(&mut b.scratch);
            if self.mode == Combine::Median {
                total = centre * weight;
            } else if count >= 3 {
                for v in &mut b.scratch {
                    *v = (*v - centre).abs();
                }
                let dispersion = 1.4826 * median(&mut b.scratch);
                (total, weight, count) = (0., 0., 0);
                for &(v, w, sigma) in &b.samples {
                    let reject = if self.cosmic {
                        let floor = 6. * dispersion.max(sigma).max(centre.abs() * f32::EPSILON as f64);
                        v - centre > floor
                    } else {
                        (v - centre).abs() > self.sigma * dispersion
                    };
                    if !reject {
                        total += v * w;
                        weight += w;
                        count += 1;
                    }
                }
            }
        }
        let value = if count as usize >= self.min_count && weight > 0. {
            (total / weight * self.flux_factor) as f32
        } else {
            f32::NAN
        };
        Sample { value, count, rejected: initial - count, relative: weight as f32 }
    }
}

// Includes output planes and the small row reduction buffer. Older versions
// only did a mean without selection or interpolation of square drops.
fn memory_check(area: usize, keep: usize, scale: usize, extra: &Extra) -> Result<(), String> {
    let masters =
        [&extra.masters.flat, &extra.masters.bias, &extra.masters.dark].iter().filter(|v| v.is_some()).count();
    let bytes = area.saturating_mul(4).saturating_mul((keep + 1 + masters).max(3 * scale * scale + keep));
    if bytes > 1_300_000_000 {
        return Err(
            "advanced stack would need over 1.3 GB of image planes. Select a smaller area or fewer exposures".into()
        );
    }
    Ok(())
}

pub(super) fn process(
    o: &Options,
    paths: &[String],
    mut first: detect::Image,
    n: usize,
    verbose: bool,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    check_output(&o.output)?;
    let extra = &o.extra;
    let (keep, grid) = options(o, paths.len())?;
    let (w, h) = (first.width, first.height);
    let scale = grid.map_or(1, |g| g.scale);
    memory_check(w * h, keep, scale, extra)?;
    let (width, height) = (w * scale, h * scale);
    let masters = Calibration::load(&extra.masters, paths, (w, h), n)?;
    let mut keys = metadata(&first.header, [0, 0], "STACK");
    keys.extend(masters.cards());
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut headers = Headers::default();
    let mut weights = Vec::with_capacity(paths.len());
    let mut scores = Vec::with_capacity(paths.len());
    let mut noises = Vec::with_capacity(paths.len());
    let mut spare = vec![];
    // Keep the first detector grid even if its sharpness rank is low.
    for (i, path) in paths.iter().enumerate() {
        check_cancel(cancel)?;
        let mut next;
        let im = if i == 0 {
            &mut first
        } else {
            next = read(path, o.part, o.plane, n, std::mem::take(&mut spare))?;
            &mut next
        };
        if (im.width, im.height) != (w, h) {
            return Err(format!("{path}: different dimensions"));
        }
        headers.check(&im.header).map_err(|why| format!("{path}: {why}"))?;
        let calibration = masters.apply(im).map_err(|why| format!("{path}: {why}"))?;
        let level = filter::estimate(&im.pixels, w).ok_or("no calibration samples")?;
        let score = if extra.keep_fraction.is_some() || extra.weight == Weight::Sharpness {
            quality::edge_score(&im.pixels, w, level).unwrap_or(0.)
        } else {
            1.
        };
        let weight = match extra.weight {
            Weight::Equal => 1.,
            Weight::Sharpness => score,
            Weight::InverseVariance => {
                if level.1 <= 0. {
                    return Err(format!("{path}: no positive measured noise for inverse-variance weighting"));
                }
                1. / level.1.powi(2)
            }
        };
        weights.push(weight);
        scores.push(score);
        noises.push(level.1);
        let hash = crate::identify::sha256(path)?;
        entries.push(json!({"file":path,"part":im.part,"plane":o.plane,"sha256":hash,
            "method":if i==0{"reference"}else{"discarded"},"retained":false,
            "calibration":calibration,"noise":level.1,"edge_power":(extra.keep_fraction.is_some() || extra.weight==Weight::Sharpness).then_some(score)}));
        if i != 0 {
            spare = std::mem::take(&mut im.pixels);
        }
    }
    let mut order: Vec<usize> = (0..paths.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let mut chosen = vec![false; paths.len()];
    let mut normal = 0f64;
    for (rank, &idx) in order.iter().enumerate() {
        if extra.keep_fraction.is_some() || extra.weight == Weight::Sharpness {
            entries[idx]["sharpness_rank"] = json!(rank + 1);
        }
        if rank < keep {
            if scores[idx] <= 0. || !weights[idx].is_finite() || weights[idx] <= 0. {
                return Err("too few frames with a measurable sharpness or noise. Check the exposures".into());
            }
            normal = normal.max(weights[idx]);
            chosen[idx] = true;
        }
    }
    let pixel_align =
        o.target.is_some() || o.align == Align::Stars || (o.align == Align::Auto && (first.sky.is_err() || o.integer));
    let anchors = pixel_align.then(|| align::measure(&first.pixels, w, h));
    let mut frames = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        check_cancel(cancel)?;
        if !chosen[i] {
            if i == 0 {
                first.pixels = Vec::new();
            }
            continue;
        }
        let (transform, info, pixels) = if i == 0 {
            (Transform::Shift([0.; 2]), json!({"applied_px":[0,0]}), std::mem::take(&mut first.pixels))
        } else {
            let mut frame = read(path, o.part, o.plane, n, std::mem::take(&mut spare))?;
            if (frame.width, frame.height) != (w, h) || entries[i]["sha256"] != crate::identify::sha256(path)? {
                return Err(format!("{path}: image changed after selection"));
            }
            masters.apply(&mut frame)?;
            let (t, info) = registration(o, anchors.as_ref(), first.sky.as_ref().ok(), &frame, n)
                .map_err(|e| format!("{path}: {e}"))?;
            (t, info, frame.pixels)
        };
        let shift = match (&transform, grid) {
            (Transform::Shift(delta), Some(_)) => *delta,
            (Transform::Sky(_), Some(_)) => return Err("drizzle requires a translation".into()),
            (_, None) => [0.; 2],
        };
        let weight = weights[i] / normal;
        if !(1e-12..=1.).contains(&weight) {
            return Err("weight dynamic range exceeds 1e12".into());
        }
        let entry = &mut entries[i];
        entry.as_object_mut().unwrap().extend(info.as_object().unwrap().clone());
        if grid.is_some() {
            entry["applied_px"] = json!(shift);
        }
        entry["retained"] = true.into();
        entry["weight"] = json!(weight);
        let note = format!("Input {} weight {weight:.8} applied px {}", i + 1, entry["applied_px"]);
        keys.extend(input_history(path, entry["part"].as_u64().unwrap() as usize, o.plane)?);
        keys.extend(history(&note));
        if verbose || !o.json {
            eprintln!("{path}  {note}");
        }
        frames.push(Frame { pixels, transform, weight, sigma: noises[i], shift });
    }
    let calibration = masters.log.clone();
    drop(masters);
    for (absent, label) in headers.missing.into_iter().zip(["filter", "pixel unit", "exposure time"]) {
        if absent {
            warnings.push(format!("Missing {label} in at least one header. Check comparable inputs."));
        }
    }
    if extra.cosmic_rays {
        warnings.push("A positive outlier could be real variability. Check individual frames.".into());
    }
    if o.align == Align::None {
        warnings.push("Alignment was assumed, not measured.".into());
    }
    if entries.iter().any(|e| e["method"] == "target") {
        warnings.push("A single target does not verify rotation or the rest of the field.".into());
    }
    if entries.iter().any(|e| e["method"] == "wcs") {
        warnings.push("Registration trusts the header WCS.".into());
    }
    if first.sky.is_err() && first.header.has("CTYPE1") {
        warnings.push("Unsupported spatial WCS omitted.".into());
    }
    let shifts: Vec<_> = frames.iter().map(|f| f.shift).collect();
    let (phases, diverse) = drizzle::phases(&shifts);
    let surface = grid.is_some() && super::units::surface(headers.unit.as_deref().unwrap_or(""))?;
    if surface && headers.missing[1] {
        return Err("surface brightness drizzle requires the same BUNIT in every input".into());
    }
    let factor = if surface { 1. } else { 1. / (scale * scale) as f64 };
    if let Some(g) = grid {
        if !diverse {
            return Err("drizzle needs fractional offsets along both axes. Inspect the measured shifts".into());
        }
        if phases < scale * scale {
            warnings.push(format!("{phases} distinct offset phases for {scale}x sampling. Check NEXP for gaps."));
        }
        warnings.push(
            "A finer grid alone does not demonstrate increased resolution. Neighbouring errors can be correlated."
                .into(),
        );
        keys.push(int("ACDRIZ", scale as i64, "output samples per input side"));
        keys.push(float("ACFACTOR", factor, "output unit factor after overlap weighting"));
        if surface {
            keys.extend(history("Input values per solid angle retained on the finer grid."));
        } else {
            keys.extend(history("Assumed input flux per pixel. Output flux per finer pixel."));
        }
        keys.push(float("PIXFRAC", g.side, "square drop side in detector pixels"));
    }
    let engine = Reducer {
        frames: &frames,
        w,
        grid,
        flux_factor: factor,
        mode: o.combine,
        sigma: o.sigma.unwrap_or(3.5),
        cosmic: extra.cosmic_rays,
        min_count: o.min_count,
    };
    let mut image = Vec::with_capacity(width * height);
    let mut count = Vec::with_capacity(width * height);
    let mut relative = Vec::with_capacity(width * height);
    let mut rejected = 0u64;
    let rows = (262144 / width).max(1);
    for start in (0..height).step_by(rows) {
        check_cancel(cancel)?;
        let mut tile = vec![Sample::default(); width * rows.min(height - start)];
        par::rows(n, width, &mut tile, |y, row| {
            let mut buffer = Buffer::default();
            for (x, v) in row.iter_mut().enumerate() {
                *v = engine.pixel(x, start + y, &mut buffer);
            }
        });
        for v in tile {
            image.push(v.value);
            count.push(v.count as f32);
            relative.push(v.relative);
            rejected += u64::from(v.rejected);
        }
    }
    drop(frames);
    let finite = image.iter().filter(|v| v.is_finite()).count();
    let full = count.iter().filter(|&&c| c as usize == keep).count();
    let overlap = count.iter().filter(|&&c| c >= 2.).count();
    if finite == 0 || overlap == 0 {
        return Err("no usable overlap at the requested support".into());
    }
    keys.push(int("NCOMBINE", keep as i64, "retained exposures"));
    keys.push(int("MINCOUNT", o.min_count as i64, "minimum required support"));
    keys.push(text("COMBINE", &format!("{:?}", o.combine), ""));
    keys.push(text("ACWEIGHT", &format!("{:?}", extra.weight), "relative weight"));
    keys.push(int("ACREJECT", rejected as i64, "rejected output sample contributions"));
    for note in &warnings {
        keys.extend(history(note));
        if !o.json || verbose {
            eprintln!("Warning: {note}");
        }
    }
    let mut counts = coverage_keys(&first.header, keep);
    let mut weight = crate::imaging::spatial_keys(&first.header, [0, 0]);
    weight.push(text("ACPROD", "WEIGHT", "sum of relative weights times overlap"));
    weight.push(text("BUNIT", "relative", ""));
    if let Some(grid) = grid {
        for c in [&mut keys, &mut counts, &mut weight] {
            grid.rescale(c);
        }
    }
    let hdus = [
        Hdu { name: "STACK", w: width, h: height, cards: keys, data: Data::F32(&image) },
        Hdu { name: "NEXP", w: width, h: height, cards: counts, data: Data::F32(&count) },
        Hdu { name: "WEIGHT", w: width, h: height, cards: weight, data: Data::F32(&relative) },
    ];
    check_cancel(cancel)?;
    fitsout::create(&o.output, &hdus)?;
    Ok(json!({"schema":"astrocrab.stack","version":1,"width":width,"height":height,"output":o.output,
        "combine":format!("{:?}",o.combine).to_lowercase(),"min_count":o.min_count,"inputs":entries,
        "finite_pixels":finite,"full_support":full,"overlap":overlap,"warnings":warnings,
        "masters":calibration,"retained":keep,"weight":extra.weight,"weight_hdu":2,"rejected_samples":rejected,
        "positive_only":extra.cosmic_rays,"drizzle":grid.map(|g|json!({"scale":scale,"pixfrac":g.side,
            "phases":phases,"flux_factor":factor,"quantity":if surface {"surface_brightness"} else {"flux_per_pixel"}}))}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_drizzle_retains_every_identical_fractional_contribution() {
        let frames: Vec<_> = (0..3)
            .map(|_| Frame {
                pixels: vec![0., 1., 0., 1.],
                transform: Transform::Shift([0.; 2]),
                shift: [-1. / 6., 0.],
                weight: 1.,
                sigma: 0.,
            })
            .collect();
        let engine = Reducer {
            frames: &frames,
            w: 2,
            grid: Some(Grid { scale: 2, side: 1. }),
            flux_factor: 0.25,
            mode: Combine::Clipped,
            sigma: 3.5,
            cosmic: false,
            min_count: 3,
        };
        let pixel = engine.pixel(1, 0, &mut Buffer::default());
        assert_eq!((pixel.count, pixel.rejected), (3, 0));
        assert!((pixel.value - 1. / 12.).abs() < 1e-7);
    }
}
