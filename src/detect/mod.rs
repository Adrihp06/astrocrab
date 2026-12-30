//! Finds the sources of an image and measures them. The method is in docs/detect.md.
mod border;
mod command;
mod filter;
mod measure;
mod mesh;
mod noise;
mod pair;
mod segment;

pub use border::Margins;
pub(crate) use command::{Image, from_arcsine, read_file, read_plane, units};
pub use command::{Options, run};
use measure::{Bench, Raw, Shape, Stamp, Tools, axes};
use mesh::Mesh;
use noise::Noise;
use segment::{Blob, Limits, Peak, Strip};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Rows that a thread takes at a time. The result does not depend on it.
const STRIP: usize = 128;
/// Pixels belong to a source down to this many times the noise, once filtered.
const FLOOR: f32 = 2.5;
/// Width of the stars (sigma, in pixels) when the image does not show it.
const USUAL_WIDTH: f64 = 1.3;
/// Least width (sigma, in pixels) of the window that measures a star.
const NARROWEST: f64 = 1.1;

/// Pixels in memory, NaN where there is no data.
pub struct Frame<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a mut [f32],
    /// Electrons for each count
    pub gain: Option<f64>,
    /// Pixels from this value on are not to be trusted
    pub saturation: Option<f32>,
}

/// A read-only view just after decoding, before the detector can mask pixels.
pub(crate) type OnPixels<'a> = Option<&'a dyn Fn(&Frame<'_>)>;

impl Frame<'_> {
    fn row(&self, y: usize) -> &[f32] {
        &self.pixels[y * self.width..][..self.width]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Least signal to noise of a source
    pub threshold: f32,
    /// Fewest connected pixels
    pub pixels: usize,
    /// Width of the stars at half height, if it is not to be measured
    pub fwhm: Option<f64>,
    pub threads: usize,
}

/// What may be wrong with a source. Nothing is removed for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub edge: bool,
    pub saturated: bool,
    pub bad: bool,
    pub cosmic: bool,
    pub trail: bool,
    pub blended: bool,
    pub extended: bool,
}

impl Flags {
    pub fn words(&self) -> impl Iterator<Item = &'static str> {
        let all = [
            (self.edge, "edge"),
            (self.saturated, "saturated"),
            (self.bad, "bad_pixels"),
            (self.cosmic, "cosmic_ray"),
            (self.trail, "trail"),
            (self.blended, "blended"),
            (self.extended, "extended"),
        ];
        all.into_iter().filter(|f| f.0).map(|f| f.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    /// As in FITS: the centre of the first pixel is (1, 1)
    pub x: f64,
    pub y: f64,
    /// 1 sigma along each axis, in pixels
    pub error: f64,
    pub flux: f64,
    pub flux_error: f64,
    /// Of the detection, against the noise of the sky
    pub snr: f64,
    /// Width at half height, in pixels, the mean of both axes
    pub fwhm: f64,
    /// 1 - short axis / long axis
    pub ellipticity: f64,
    /// Of the long axis, in degrees from the x axis towards the y axis
    pub angle: f64,
    pub flags: Flags,
}

#[derive(Debug)]
pub struct Found {
    /// By rows of the image
    pub sources: Vec<Source>,
    /// Typical level and noise of the sky
    pub sky: f32,
    pub noise: f32,
    /// Width of the stars at half height, in pixels, and how many said it. With none, it is a guess
    pub fwhm: f64,
    pub stars: usize,
    /// Value of the pixels that only fill the place of others that are missing
    pub padding: Option<f32>,
    /// Rows and columns left out at the borders, because they have a level of their own
    pub left_out: Margins,
    pub steps: Vec<(&'static str, Duration)>,
}

/// Does all the jobs with some threads, each with its own `state`, and gives the results in the order of the jobs.
fn each<J: Send, R: Send, S: Default>(
    threads: usize,
    jobs: Vec<J>,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, J) -> R + Sync,
) -> Vec<R> {
    let threads = threads.min(jobs.len());
    if threads <= 1 {
        let mut s = state();
        return jobs.into_iter().map(|j| work(&mut s, j)).collect();
    }
    let mut results: Vec<Option<R>> = jobs.iter().map(|_| None).collect();
    let queue = Mutex::new(jobs.into_iter().zip(results.iter_mut()));
    let turn = || {
        let mut s = state();
        loop {
            let Some((job, out)) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
            *out = Some(work(&mut s, job));
        }
    };
    std::thread::scope(|scope| {
        (1..threads).for_each(|_| drop(scope.spawn(turn)));
        turn();
    });
    drop(queue);
    results.into_iter().flatten().collect()
}

/// Finds and measures. It fails if the image has nothing to measure the noise with.
pub fn detect(f: &mut Frame, s: &Settings) -> Result<Found, String> {
    run_detector(f, s, false, false)
}

/// Retain the original values and layout for display, masks or a second fit.
/// Most fields can be measured in place without ever writing to the pixels.
pub(crate) fn detect_preserving(f: &mut Frame, s: &Settings) -> Result<Found, String> {
    run_detector(f, s, true, false)
}

/// An otherwise valid image may contain too little noise for detection.
/// Only a viewer can proceed with no detections in that case. Catalogue
/// lookup, CLI measurement and detector callers retain strict errors.
pub(crate) fn display_sources(
    f: &mut Frame,
    settings: &Settings,
    product: Option<&str>,
    viewer: bool,
    notes: &mut Vec<String>,
) -> Result<Option<Found>, String> {
    if let Some(why) = crate::fits::display_notice(product) {
        if !viewer {
            return Err(why.to_owned());
        }
        return Ok(None);
    }
    match detect_preserving(f, settings) {
        Ok(found) => Ok(Some(found)),
        Err(why) if viewer && f.pixels.iter().any(|v| v.is_finite()) => {
            notes.push(format!("Detection unavailable: {why}."));
            Ok(None)
        }
        Err(why) => Err(why),
    }
}

fn run_detector(input: &mut Frame, s: &Settings, preserve: bool, sensitive: bool) -> Result<Found, String> {
    let mut steps = vec![];
    let mut clock = Instant::now();
    let mut step = |name| {
        steps.push((name, clock.elapsed()));
        clock = Instant::now();
    };
    let (mut mesh, padding) = Mesh::new(input, s.threads);
    let mask = padding.filter(|_| mesh.is_some());
    let margins = |frame: &Frame, m: &Option<Mesh>| {
        m.as_ref().map_or_else(Margins::default, |m| border::bad_lines(frame, m.middle.1))
    };
    let mut left_out = if mask.is_some() { Margins::default() } else { margins(input, &mesh) };
    // Only masking and removing faulty lines modify the frame. Copy just
    // before either edit, and only for a caller that needs the originals.
    let mut copy;
    let pixels = if preserve && (mask.is_some() || left_out != Margins::default()) {
        copy = input.pixels.to_vec();
        copy.as_mut_slice()
    } else {
        &mut *input.pixels
    };
    let f = &mut Frame { pixels, ..*input };
    if let Some((value, flat)) = mask {
        // Whole zones of one value are not sky: those pixels have no data.
        let rows: Vec<&mut [f32]> = f.pixels.chunks_mut(STRIP * f.width).collect();
        let taken = each(
            s.threads,
            rows,
            || (),
            |(), row| row.iter_mut().filter(|v| **v == value).map(|v| *v = f32::NAN).count(),
        );
        let (taken, all) = (taken.iter().sum::<usize>() as f64, f.pixels.len() as f64);
        // But if that value is everywhere, it is the sky of an image with very few photons.
        if taken - flat * all > 0.5 * (1.0 - flat) * all {
            return Err(format!("most pixels are {value}: with so few counts this method does not work"));
        }
        mesh = Mesh::new(f, s.threads).0;
        left_out = margins(f, &mesh);
    }
    let smaller;
    let f = if left_out == Margins::default() {
        &*f
    } else {
        let (width, height) = border::cut(f, &left_out);
        smaller = Frame { width, height, pixels: &mut f.pixels[..width * height], ..*f };
        mesh = Mesh::new(&smaller, s.threads).0;
        &smaller
    };
    let mesh = mesh.ok_or_else(|| {
        if f.pixels.iter().any(|p| p.is_finite()) {
            "almost all the pixels are equal or have no data: without noise there is nothing to compare a source with"
        } else {
            "no pixel of the image has data"
        }
    })?;
    step("background");
    let (stars_width, stars) = s.fwhm.map_or_else(|| width_of_stars(f, &mesh, s.threads), |w| (w / FWHM, 0));
    // With a narrower window, a position would depend on where in the pixel the star falls.
    let sigma = stars_width.max(NARROWEST);
    let noise = noise::measure(f, &mesh, sigma, s.threads);
    let filtered = if sigma > stars_width { noise::measure(f, &mesh, stars_width, s.threads) } else { noise };
    step("stars and noise");
    let raw = find(f, &mesh, (stars_width, sigma), filtered.flux, s, sensitive);
    step("detection and measures");
    let mut sources = finish(f, raw, sigma, stars_width, &noise);
    for s in &mut sources {
        s.x += left_out.first_columns as f64;
        s.y += left_out.first_rows as f64;
    }
    step("calibration");
    let (sky, rms) = mesh.middle;
    Ok(Found {
        sources,
        padding: padding.map(|p| p.0),
        left_out,
        sky,
        noise: rms,
        fwhm: stars_width * FWHM,
        stars,
        steps,
    })
}

const FWHM: f64 = 2.354_820_045;

fn middle(v: &mut [f64]) -> f64 {
    let n = v.len() / 2;
    *v.select_nth_unstable_by(n, f64::total_cmp).1
}

/// Width (sigma) of the stars: the most repeated one among the bright sources of some zones, and how many have it.
fn width_of_stars(f: &Frame, mesh: &Mesh, threads: usize) -> (f64, usize) {
    let mut best = (0, USUAL_WIDTH);
    // A few zones are enough if they have many stars.
    let zones = noise::some_zones(mesh, usize::MAX);
    let parts = [16, 4, 1].map(|n| (zones.len() / 150).clamp(1, n));
    let mut all: Vec<f64> = vec![];
    for (k, part) in parts.into_iter().enumerate() {
        // Each time, only the zones that were not looked at before.
        let seen = |i: usize| parts[..k].iter().any(|p| i.is_multiple_of(*p));
        let zones = (0..zones.len()).step_by(part).filter(|i| !seen(*i)).map(|i| zones[i]).collect();
        let widths = each(threads, zones, Default::default, |(flat, stamp): &mut (Vec<f32>, Stamp), zone| {
            let (xs, ys) = mesh.zone(zone);
            let (w, _) = noise::flat_zone(f, mesh, zone, flat);
            let mut out = vec![];
            for i in w + 1..flat.len().saturating_sub(w + 1) {
                let v = flat[i];
                let around = [i - w - 1, i - w, i - w + 1, i - 1, i + 1, i + w - 1, i + w, i + w + 1];
                if v < 15.0 || i % w == 0 || i % w == w - 1 || around.iter().any(|o| flat[*o] > v) {
                    continue;
                }
                let (x, y) = (xs.start + i % w, ys.start + i / w);
                if f.saturation.is_some_and(|m| f.row(y)[x] >= m) {
                    continue;
                }
                stamp.cut(f, mesh, x as f64, y as f64, 14);
                let mut s = Shape::round(x as f64, y as f64, USUAL_WIDTH);
                if s.adapt(stamp, 0.45) {
                    let (a, b, _) = axes(&s.m);
                    if b > 0.5 * a {
                        out.push((a * b).powf(0.25));
                    }
                }
            }
            out
        });
        all.extend(widths.into_iter().flatten());
        all.sort_unstable_by(f64::total_cmp);
        best = most_repeated(&all);
        if best.0 >= 40 {
            break;
        }
    }
    if best.0 >= 5 { (best.1, best.0) } else { (USUAL_WIDTH, 0) }
}

/// The group of sorted widths within 12% that has the most, and its middle.
fn most_repeated(all: &[f64]) -> (usize, f64) {
    let mut best = (0, USUAL_WIDTH);
    let mut to = 0;
    for from in 0..all.len() {
        while to < all.len() && all[to] <= all[from] * 1.12 {
            to += 1;
        }
        if to - from > best.0 {
            best = (to - from, all[(from + to) / 2]);
        }
    }
    best
}

/// Filters, joins pixels, separates sources and measures them, strip by strip.
fn find(f: &Frame, mesh: &Mesh, (stars, sigma): (f64, f64), noise: f64, s: &Settings, sensitive: bool) -> Vec<Raw> {
    #[derive(Default)]
    struct Desk {
        rows: filter::Rows,
        strip: Strip,
        split: segment::Desk,
        peaks: Vec<Peak>,
        tools: Tools,
    }
    let filter = filter::Filter::new(stars as f32, noise as f32);
    let limits = Limits { peak: s.threshold, pixels: s.pixels, floor: FLOOR.min(s.threshold) };
    let bench = Bench { frame: f, mesh, sigma, stars };
    // Between two peaks there must be a dip that is neither noise nor the roughness of a bright source.
    let stands = |peak: f32, saddle: f32| peak - saddle > 3.0 + 0.05 * saddle;
    // The filter that finds faint sources also melts close ones, so they are separated in an image less smoothed.
    let fine = (0.35 * stars).max(0.4);
    let unit = 2.0 * std::f64::consts::PI.sqrt() * fine / noise;
    let blob = |b: &Blob, split: &mut segment::Desk, peaks: &mut Vec<Peak>, tools: &mut Tools, out: &mut Vec<Raw>| {
        // A blob no larger than a star of that brightness is one star.
        let peak = b.values.iter().copied().fold(0.0, f32::max);
        let area = 4.0 * std::f64::consts::PI * stars * stars * ((peak / limits.floor) as f64).ln();
        split.heights.clear();
        if b.values.len() as f64 > 1.1 * area {
            sharpen(f, mesh, b, fine, unit, &mut split.heights);
        }
        segment::split(b, &limits, split, stands, peaks);
        if sensitive
            && peaks.len() == 1
            && !split.heights.is_empty()
            && let Some(two) = pair::resolve(b, &split.heights, stars, &limits, peak)
        {
            peaks.clear();
            peaks.extend(two);
        }
        if !peaks.is_empty() {
            bench.measure(b, peaks, tools, out);
        }
    };
    let starts: Vec<usize> = (0..f.height).step_by(STRIP).collect();
    let strips = each(s.threads, starts, Desk::default, |d, from| {
        let to = (from + STRIP).min(f.height);
        d.strip.clear();
        filter.run(f, mesh, from..to, &mut d.rows, |y, row| d.strip.row(y, row, limits.floor));
        let ends = [(from > 0).then_some(from), (to < f.height).then_some(to - 1)];
        let (mut out, mut open) = (vec![], vec![]);
        d.strip.finish(&limits, ends, |b, is_open| {
            if is_open {
                open.push(b.clone());
            } else {
                blob(b, &mut d.split, &mut d.peaks, &mut d.tools, &mut out);
            }
        });
        (out, open)
    });
    let (mut all, mut pieces) = (vec![], vec![]);
    for (out, open) in strips {
        all.extend(out);
        pieces.extend(open);
    }
    let rest = each(s.threads, segment::join(pieces, &limits), Desk::default, |d, b| {
        let mut out = vec![];
        blob(&b, &mut d.split, &mut d.peaks, &mut d.tools, &mut out);
        out
    });
    all.extend(rest.into_iter().flatten());
    all.sort_unstable_by_key(|r| (r.peak.y, r.peak.x));
    all
}

/// Pixels of a blob smoothed with a Gaussian of width `sigma`, in units of the noise times `unit`.
fn sharpen(f: &Frame, mesh: &Mesh, b: &Blob, sigma: f64, unit: f64, out: &mut Vec<f32>) {
    let reach = (2.0 * sigma).ceil() as i64;
    let side = -reach..=reach;
    let kernel: Vec<f32> = side.clone().map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp() as f32).collect();
    out.clear();
    for r in &b.runs {
        let (sky, noise) = mesh.at((r.from + r.to) as f64 / 2.0, r.y as f64);
        for x in r.from..r.to {
            let (mut sum, mut weight) = (0.0, 0.0);
            for (dy, ky) in side.clone().zip(&kernel) {
                let y = r.y as i64 + dy;
                if y < 0 || y >= f.height as i64 {
                    continue;
                }
                let row = f.row(y as usize);
                for (dx, kx) in side.clone().zip(&kernel) {
                    let v = usize::try_from(x as i64 + dx).ok().and_then(|x| row.get(x)).copied().unwrap_or(f32::NAN);
                    if v.is_finite() {
                        sum += kx * ky * (v - sky);
                        weight += kx * ky;
                    }
                }
            }
            // A hole in the middle of a star is its top.
            out.push(if weight > 0.0 { sum / weight / noise * unit as f32 } else { f32::MAX });
        }
    }
}

/// Learns from the good stars of the image what a window loses, and gives each source its final numbers.
fn finish(f: &Frame, raw: Vec<Raw>, sigma: f64, mut width: f64, noise: &Noise) -> Vec<Source> {
    let size = |s: &Shape| (s.m[0] * s.m[2] - s.m[1] * s.m[1]).powf(0.25);
    let mut good: Vec<(f64, &Raw)> =
        raw.iter().filter(|r| r.total.is_some()).filter_map(|r| Some((size(&r.own?), r))).collect();
    good.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (n, own) = most_repeated(&good.iter().map(|g| g.0).collect::<Vec<_>>());
    let (mut whole, mut scatter, mut sharpest) = (1.0, 0.0, 1.0 / (2.0 * std::f64::consts::PI * width * width));
    if n >= 5 {
        width = own;
        let stars = || good.iter().filter(|g| (g.0 / own - 1.0).abs() < 0.12).map(|g| g.1);
        let part = |r: &Raw| r.total.unwrap_or(0.0) / r.star.flux;
        // The brightest half, where the noise of the sky counts less.
        let mut lights: Vec<f64> = stars().map(|r| r.star.flux / r.noise as f64).collect();
        let half = middle(&mut lights);
        let bright = || stars().filter(|r| r.star.flux / r.noise as f64 >= half);
        whole = middle(&mut bright().map(part).collect::<Vec<_>>());
        // What the sky does not explain changes from star to star.
        let area = std::f64::consts::PI * (measure::WHOLE * sigma).powi(2);
        let sky = |r: &Raw| r.noise as f64 * area.sqrt() * noise.sum(area) / r.star.flux;
        let spread = 1.4826 * middle(&mut bright().map(|r| (part(r) - whole).abs()).collect::<Vec<_>>());
        let expected = middle(&mut bright().map(sky).collect::<Vec<_>>());
        scatter = (spread * spread - expected * expected).max(0.0).sqrt() / whole;
        let mut tops: Vec<f64> = stars().map(|r| r.top as f64 / r.star.flux).collect();
        tops.sort_unstable_by(f64::total_cmp);
        sharpest = tops[(tops.len() - 1) * 95 / 100];
    }
    raw.iter().map(|r| source(f, r, noise, sigma, &Stars { whole, scatter, sharpest, width })).collect()
}

/// How the stars of the image are.
struct Stars {
    /// All the light over what the window sees, and how much it changes from star to star
    whole: f64,
    scatter: f64,
    /// Largest part of the light that falls in one pixel
    sharpest: f64,
    width: f64,
}

fn source(f: &Frame, r: &Raw, noise: &Noise, sigma: f64, stars: &Stars) -> Source {
    use std::f64::consts::PI;
    let sky = r.noise as f64;
    let snr = r.peak.value as f64;
    let mut flags = r.flags;
    let shape = r.own.unwrap_or(r.star);
    let (large, small, angle) = axes(&shape.m);
    let width = (large * small).powf(0.25);
    let light = r.star.flux.max(sky);
    let extended = r.own.filter(|_| width > stars.width * (1.1 + 2.0 / snr)).zip(r.kron);
    flags.cosmic = snr > 8.0
        && (r.top as f64 - 3.0 * sky > 1.4 * stars.sharpest * light || (r.own.is_some() && width < 0.75 * stars.width));
    flags.trail |= r.own.is_some() && large > 16.0 * small && large.sqrt() > 3.0 * stars.width;
    let level = if extended.is_some() { width } else { sigma };
    flags.saturated |= snr > 50.0 && r.flat as f64 > 1.7 * level * level + 3.0;
    flags.extended = extended.is_some();
    // Photons of the source, in counts squared.
    let photons = |flux: f64| f.gain.map_or(0.0, |g| flux.max(0.0) / g);
    let (place, flux, flux_error, spread, shift) = match extended {
        Some((own, (sum, n))) => {
            let factor = noise.sum(4.0 * PI * width * width).max(noise.shift);
            ((own.x, own.y), sum, (sky * noise.sum(n)).powi(2) * n + photons(sum), width, factor)
        }
        None => {
            let flux = r.star.flux * stars.whole;
            let error = (2.0 * PI.sqrt() * sigma * noise.flux * sky * stars.whole).powi(2)
                + 4.0 / 3.0 * stars.whole * photons(flux)
                + (stars.scatter * flux).powi(2);
            ((r.star.x, r.star.y), flux, error, sigma, noise.shift)
        }
    };
    let light = shape.flux.max(light);
    let error = (4.0 * sky * shift * spread * spread * (PI / 2.0).sqrt() / light).powi(2)
        + 16.0 / 9.0 * spread * spread * photons(light) / (light * light);
    Source {
        x: place.0 + 1.0,
        y: place.1 + 1.0,
        error: error.sqrt(),
        flux,
        flux_error: flux_error.sqrt(),
        snr,
        fwhm: width * FWHM,
        ellipticity: 1.0 - (small / large).sqrt(),
        angle: if angle.to_degrees() >= 90.0 { -90.0 } else { angle.to_degrees() },
        flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retaining_a_frame_preserves_pixels_even_with_padding_and_bad_lines() {
        const W: usize = 384;
        let settings = Settings { threshold: 5.0, pixels: 3, fwhm: Some(3.0), threads: 2 };
        let mut seed = 127u32;
        let mut plain: Vec<f32> = (0..W * W)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let d = (i % W) as f32 - 200.0;
                let e = (i / W) as f32 - 170.0;
                100.0 + (seed >> 16) as f32 / 32768.0 + 100.0 * (-(d * d + e * e) / 5.0).exp()
            })
            .collect();
        plain[70 * W + 90] = f32::from_bits(0x7fc00042);
        for padded in [false, true] {
            for border in [false, true] {
                let mut pixels = plain.clone();
                if padded {
                    pixels[256 * W..320 * W].fill(-99.0);
                }
                if border {
                    for row in pixels.as_chunks_mut::<W>().0 {
                        row[0] += 1000.0;
                    }
                }
                let bits = |v: &[f32]| v.iter().map(|p| p.to_bits()).collect::<Vec<_>>();
                let before = bits(&pixels);
                let mut frame = Frame { width: W, height: W, pixels: &mut pixels, gain: None, saturation: None };
                let kept = detect_preserving(&mut frame, &settings).unwrap();
                assert!(bits(frame.pixels) == before);
                let direct = detect(&mut frame, &settings).unwrap();
                assert_eq!(direct.padding.is_some(), padded);
                assert_eq!(direct.left_out.first_columns > 0, border);
                assert_eq!(direct.sources, kept.sources);
                assert_eq!(direct.padding, kept.padding);
                assert_eq!(direct.left_out, kept.left_out);
                assert!(!kept.sources.is_empty());
            }
        }
    }
}
