//! The checks that read the pixels: saturation, empty zones and stars.
use super::report::{Check, Status, n};
use crate::detect::{Found, Source};
use crabfits::Header;
use serde_json::json;

/// Fraction of the valid pixels at saturation from which the frame itself, and not a few stars, is the problem.
const FRAME_SATURATED: f64 = 0.01;
/// Fraction of pixels without data from which the check warns, and from which it fails.
const EMPTY_WARNING: f64 = 0.01;
const EMPTY_FAIL: f64 = 0.5;
/// Detected stars needed to compare with a reference
pub const FEW_STARS: usize = 10;

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Connected groups of pixels for which `is` is true: how many, and the largest as (size, x0, y0, x1, y1) in FITS pixels.
/// How many groups there are, and the largest as (size, x0, y0, x1, y1)
type Groups = (usize, Option<(usize, usize, usize, usize, usize)>);

fn groups(width: usize, height: usize, diagonal: bool, is: impl Fn(usize) -> bool) -> Groups {
    let mut seen = vec![false; width * height];
    let (mut n, mut biggest) = (0, None::<(usize, usize, usize, usize, usize)>);
    let mut stack = vec![];
    for start in 0..width * height {
        if seen[start] || !is(start) {
            continue;
        }
        n += 1;
        seen[start] = true;
        stack.push(start);
        let (mut size, mut x0, mut y0, mut x1, mut y1) = (0, usize::MAX, usize::MAX, 0, 0);
        while let Some(i) = stack.pop() {
            size += 1;
            let (x, y) = (i % width, i / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    if (dx == 0 && dy == 0) || (!diagonal && dx != 0 && dy != 0) {
                        continue;
                    }
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                        continue;
                    }
                    let j = ny as usize * width + nx as usize;
                    if !seen[j] && is(j) {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if biggest.is_none_or(|b| size > b.0) {
            biggest = Some((size, x0 + 1, y0 + 1, x1 + 1, y1 + 1));
        }
    }
    (n, biggest)
}

pub struct Empty {
    pub width: usize,
    pub height: usize,
    pub count: usize,
    pub rows: usize,
    pub columns: usize,
    pub regions: usize,
    pub largest: Option<(usize, usize, usize, usize, usize)>,
}

/// Where the pixels have no number (NaN or infinite). Run it before the detection, which fills more of them.
pub fn empty(pixels: &[f32], width: usize, height: usize) -> Empty {
    let count = pixels.iter().filter(|v| !v.is_finite()).count();
    if count == 0 {
        return Empty { width, height, count, rows: 0, columns: 0, regions: 0, largest: None };
    }
    let rows = pixels.chunks(width).filter(|r| r.iter().all(|v| !v.is_finite())).count();
    let columns = (0..width).filter(|x| (0..height).all(|y| !pixels[y * width + x].is_finite())).count();
    let (regions, largest) = groups(width, height, false, |i| !pixels[i].is_finite());
    Empty { width, height, count, rows, columns, regions, largest }
}

pub fn empty_check(e: &Empty, padded: Option<(f32, usize)>) -> Check {
    let mut c = Check::new("nodata", "Pixels without data");
    let total = (e.width * e.height) as f64;
    let padding = padded.map_or(0, |p| p.1);
    let all = e.count + padding;
    let fraction = all as f64 / total;
    let m = json!({"non_finite_pixels": e.count, "padding_pixels": padding, "padding_value": padded.map(|p| p.0),
        "fraction": fraction, "empty_rows": e.rows, "empty_columns": e.columns, "regions": e.regions,
        "largest_region": e.largest.map(|(n, x0, y0, x1, y1)| json!({"pixels": n, "x0": x0, "y0": y0, "x1": x1, "y1": y1}))});
    if all == 0 {
        return c.measured(m).say(Status::Ok, "every pixel has a number");
    }
    c.saw(format!(
        "{} NaN or infinite ({:.3}% of the image), in {}",
        n(e.count, "pixel"),
        100.0 * e.count as f64 / total,
        n(e.regions, "separate zone")
    ));
    if let Some((size, x0, y0, x1, y1)) = e.largest {
        c.saw(format!(
            "the largest zone has {}, in x {x0}-{x1}, y {y0}-{y1} (FITS pixels, the first being 1,1)",
            n(size, "pixel")
        ));
    }
    if e.rows + e.columns > 0 {
        c.saw(format!("{} and {} have no data at all", n(e.rows, "row"), n(e.columns, "column")));
    }
    if let Some((v, count)) = padded {
        c.saw(format!("{} hold exactly {v} in whole zones, which is how some programs fill what they did not observe: they are treated as empty", n(count, "more pixel")));
    }
    c.limit("a mosaic, a dither or a crop leaves empty edges by design; that is not damage. Stars in these zones cannot be measured and are left out of the astrometry check");
    if fraction >= EMPTY_FAIL {
        c.fix("check that the file is the whole image and not an empty extension; if it is a mosaic, use the part with the data (--part)");
        return c.measured(m).say(Status::Fail, format!("{:.0}% of the pixels have no data", fraction * 100.0));
    }
    if fraction >= EMPTY_WARNING {
        c.fix("if the empty zones are not expected, find out where they come from (a failed stack, a bad download, a cut-out beyond the data)");
        return c.measured(m).say(Status::Warning, format!("{:.1}% of the pixels have no data", fraction * 100.0));
    }
    c.measured(m)
        .say(Status::Ok, format!("{:.3}% of the pixels have no data, in zones that are small", fraction * 100.0))
}

/// How the pixels are stored, to know the top of the scale: bits per pixel and the offset BZERO.
pub struct Storage {
    pub bitpix: i64,
    pub bzero: f64,
    pub bscale: f64,
}

pub fn storage(h: &Header) -> Storage {
    Storage {
        bitpix: h.int("ZBITPIX").ok().flatten().or(h.int("BITPIX").ok().flatten()).unwrap_or(0),
        bzero: h.float("BZERO").ok().flatten().unwrap_or(0.0),
        bscale: h.float("BSCALE").ok().flatten().unwrap_or(1.0),
    }
}

/// The highest number an integer pixel can hold, if the pixel is an integer.
fn full_scale(s: &Storage) -> Option<f64> {
    if s.bscale != 1.0 {
        return None;
    }
    if s.bitpix == 8 && s.bzero == 0.0 {
        Some(255.0)
    } else if s.bitpix == 16 && s.bzero == 32768.0 {
        Some(65535.0)
    } else if s.bitpix == 16 && s.bzero == 0.0 {
        Some(32767.0)
    } else {
        None
    }
}

pub struct Level {
    pub value: Option<f32>,
}

/// Saturation: where it begins (and from where that was learned) and how many pixels are at or above it.
pub fn saturation(
    pixels: &[f32],
    width: usize,
    height: usize,
    h: &Header,
    header_level: Option<f32>,
    arcsine: bool,
    s: &Storage,
) -> (Check, Level) {
    let mut c = Check::new("saturation", "Saturation");
    let finite = pixels.iter().filter(|v| v.is_finite()).count();
    if finite == 0 {
        return (Check::cannot("saturation", "Saturation", "no pixel has data"), Level { value: None });
    }
    let vmax = pixels.iter().copied().filter(|v| v.is_finite()).fold(f32::MIN, f32::max);
    // Typical level and noise of the picture, from a sample
    let step = (finite / 200_000).max(1);
    let mut sample: Vec<f32> = pixels.iter().copied().filter(|v| v.is_finite()).step_by(step).collect();
    let mid = median(&mut sample);
    let mut dev: Vec<f32> = sample.iter().map(|v| (v - mid).abs()).collect();
    let sigma = 1.4826 * median(&mut dev);
    // 1. A flat top: the highest value shared by several pixels that touch each other
    let equal = |i: usize| pixels[i] == vmax;
    let top = pixels.iter().filter(|v| **v == vmax).count();
    let mut touching = 0;
    if top >= 3 && (top as f64) < 0.5 * finite as f64 {
        for i in (0..pixels.len()).filter(|i| equal(*i)) {
            let (x, y) = (i % width, i / width);
            let next = (x + 1 < width && equal(i + 1)) || (y + 1 < height && equal(i + width));
            touching += usize::from(next);
        }
    }
    let flat_top =
        (top >= 3 && touching >= 2 && sigma > 0.0 && f64::from(vmax) > f64::from(mid) + 8.0 * f64::from(sigma))
            .then_some(vmax);
    // 2. The full scale of an integer pixel, if something reaches it
    let scale = full_scale(s).map(|v| v as f32);
    let reaches = scale.filter(|top| pixels.iter().any(|v| v >= top));
    // 3. The header
    let declared =
        header_level.or_else(|| h.float("SATURATE").ok().flatten().filter(|v| *v > 0.0 && !arcsine).map(|v| v as f32));
    if arcsine {
        c.limit("this image stores its pixels as hyperbolic arcsines (Pan-STARRS stacks): SATURATE does not apply to them, so only a flat top can be seen");
    }
    let mut sources: Vec<String> = vec![];
    if let Some(d) = declared {
        sources.push(format!("SATURATE in the header: {d} (given by the file, with no uncertainty)"));
    }
    if let Some(t) = flat_top {
        sources.push(format!(
            "a flat top at {t}: {top} pixels share the highest value, {touching} of them touching another (exact value)"
        ));
    }
    if let Some(t) = reaches {
        sources.push(format!(
            "the full scale of the pixel type ({} bits{}): {t}, which pixels reach",
            s.bitpix,
            if s.bzero != 0.0 { " with BZERO" } else { "" }
        ));
    }
    for t in &sources {
        c.saw(t.clone());
    }
    let level = [declared, flat_top, reaches].into_iter().flatten().min_by(f32::total_cmp);
    let kind = match (declared, flat_top, reaches, level) {
        (Some(d), _, _, Some(l)) if d == l => "header SATURATE",
        (_, Some(t), _, Some(l)) if t == l => "flat top of the pixel values",
        _ => "full scale of the pixel type",
    };
    let Some(level) = level else {
        let m = json!({"level": null, "highest_value": vmax, "pixels_sharing_highest_value": top});
        let int_scale = scale.is_some();
        c.saw(format!(
            "the highest value is {vmax} and only {} {} it",
            n(top, "pixel"),
            if top == 1 { "holds" } else { "hold" }
        ));
        c.limit("a calibrated or floating-point image has no full scale, and the header gives no SATURATE");
        if int_scale {
            c.limit(format!("no pixel reaches the full scale of the type ({}) and there is no flat top; a camera with fewer bits would clip lower, and that would show as a flat top", scale.unwrap_or(0.0)));
            return (
                c.measured(m).say(Status::Ok, "no sign of saturation: no pixel at the full scale and no flat top"),
                Level { value: None },
            );
        }
        return (
            c.measured(m).say(
                Status::NotEvaluable,
                "the saturation level is not known: no SATURATE, no flat top and no integer full scale",
            ),
            Level { value: None },
        );
    };
    let count_sat = pixels.iter().filter(|v| **v >= level).count();
    let near = pixels.iter().filter(|v| **v >= 0.95 * level).count();
    let fraction = count_sat as f64 / finite as f64;
    let (stars, biggest) = if count_sat > 0 && count_sat <= 2_000_000 {
        groups(width, height, true, |i| pixels[i] >= level)
    } else {
        (0, None)
    };
    let spread = if let (Some(d), Some(t)) = (declared, flat_top) { Some(((d - t) / d).abs()) } else { None };
    let m = json!({"level": level, "level_source": kind, "header_saturate": declared, "flat_top": flat_top,
        "pixels_at_or_above": count_sat, "pixels_at_or_above_95_percent_of_level": near, "valid_pixels": finite,
        "fraction": fraction, "saturated_groups": stars, "largest_group_pixels": biggest.map(|b| b.0),
        "disagreement_header_vs_flat_top": spread});
    c.limit("the level is where the pixels stop counting light. Stars flatten a little below it, so the count at 95% of the level is given as the sensitivity of the number to where the level really is");
    if let Some(s) = spread.filter(|s| *s > 0.02) {
        c.saw(format!("the header level and the flat top differ by {:.0}%: the lower one is used", s * 100.0));
    }
    c.saw(format!(
        "level {level} from {kind}: {} at or above it ({:.4}% of the valid pixels) in {}; {near} at 95% of it",
        n(count_sat, "pixel"),
        fraction * 100.0,
        n(stars, "group")
    ));
    if count_sat == 0 {
        return (
            c.measured(m).say(Status::Ok, format!("no pixel reaches the saturation level ({level})")),
            Level { value: Some(level) },
        );
    }
    c.fix("saturated stars have no usable centre or flux: a shorter exposure, or the same field with a short exposure for the bright stars, would measure them. They are left out of the astrometry check");
    if fraction >= FRAME_SATURATED {
        c.fix("if the whole frame is bright (twilight, a lamp, a wrong exposure time), the frame itself should be taken again");
        return (
            c.measured(m).say(
                Status::Fail,
                format!(
                    "saturated: {} ({:.2}% of the frame) at or above {level}",
                    n(count_sat, "pixel"),
                    fraction * 100.0
                ),
            ),
            Level { value: Some(level) },
        );
    }
    (
        c.measured(m).say(
            Status::Warning,
            format!("{} in {}: the stars there are not measured", n(count_sat, "saturated pixel"), n(stars, "group")),
        ),
        Level { value: Some(level) },
    )
}

pub fn usable(s: &Source) -> bool {
    let f = &s.flags;
    !(f.edge || f.saturated || f.bad || f.cosmic || f.trail || f.blended || f.extended)
}

/// Stars: how many were found and how many can be used to compare positions.
pub fn stars(
    found: Result<&Found, &str>,
    scale: Option<f64>,
    threshold: f32,
    width_from_sources: Option<(f64, usize)>,
) -> (Check, Vec<Source>) {
    let mut c = Check::new("stars", "Compact sources (star candidates)");
    let found = match found {
        Ok(f) => f,
        Err(e) => {
            c.fix("check that the image is not blank or constant; with a bad frame no star can be measured");
            return (c.say(Status::Fail, format!("compact sources cannot be measured: {e}")), vec![]);
        }
    };
    let good: Vec<Source> = found.sources.iter().copied().filter(usable).collect();
    let mut snr: Vec<f64> = good.iter().map(|s| s.snr).collect();
    snr.sort_by(f64::total_cmp);
    let mut ell: Vec<f64> = good.iter().map(|s| s.ellipticity).collect();
    ell.sort_by(f64::total_cmp);
    let at = |v: &[f64], q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    let excluded = found.sources.len() - good.len();
    let m = json!({"detected": found.sources.len(), "usable": good.len(), "excluded_by_flags": excluded,
        "threshold_sigma": threshold, "fwhm_pixels": found.fwhm, "fwhm_arcsec": scale.map(|s| found.fwhm * s),
        "stars_that_gave_the_width": found.stars, "sky_level": found.sky, "noise": found.noise,
        "median_snr": at(&snr, 0.5), "median_ellipticity": at(&ell, 0.5)});
    c.saw(format!(
        "{} at {threshold} sigma or more, {} usable (the others are flagged: edge, saturated, bad pixels, cosmic ray, trail, blended or extended)",
        n(found.sources.len(), "compact source"),
        good.len()
    ));
    c.saw(format!(
        "typical width of the sources {:.2} pixels at half height{} ({}); sky {:.4}, noise {:.4} in the units of the pixels",
        found.fwhm,
        scale.map_or(String::new(), |s| format!(" = {:.2}\"", found.fwhm * s)),
        if found.stars > 0 {
            format!("measured on {}", n(found.stars, "bright source"))
        } else {
            "a guess: no bright source could measure it".to_string()
        },
        found.sky,
        found.noise
    ));
    if let Some((w, count)) = width_from_sources {
        c.saw(format!("too few bright sources to measure their width: {w:.2} pixels, the median of the {} found, was used to tell compact from extended sources", n(count, "source")));
    }
    c.limit("these are the detections of `astrocrab detect`: a source is not shown to be a star, only to be compact and unflagged. Catalogued stars are a different thing, and only the astrometry check uses them");
    if good.is_empty() {
        c.fix("if the image should have stars, check the focus, the clouds and the exposure; `astrocrab detect --threshold 3` shows fainter sources");
        return (
            c.measured(m).say(
                Status::Fail,
                if found.sources.is_empty() {
                    "no compact source was detected".to_string()
                } else {
                    format!("no usable compact source ({} detected, all flagged)", found.sources.len())
                },
            ),
            good,
        );
    }
    if good.len() < FEW_STARS {
        c.fix("a longer exposure, a field with more stars, or a lower --threshold gives more stars; with so few, a position check has little weight");
        return (
            c.measured(m).say(
                Status::Warning,
                format!("few compact sources: only {} usable (fewer than {FEW_STARS})", good.len()),
            ),
            good,
        );
    }
    (
        c.measured(m).say(
            Status::Ok,
            format!(
                "{} (star candidates compared with catalogue positions in the astrometry check)",
                n(good.len(), "usable compact source")
            ),
        ),
        good,
    )
}
