//! `astrocrab detect`: from the file to the table.
use super::{Found, Frame, Settings, Source, detect, each};
use crabfits::{Content, Header, Sky};
use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Duration, Instant};

#[derive(clap::Args)]
pub struct Options {
    /// FITS image (.fits, .fits.fz or .fits.gz)
    file: String,
    /// Least signal to noise of a source
    #[arg(long, default_value_t = 5.0, value_parser = sigmas)]
    threshold: f32,
    /// Fewest connected pixels of a source, once filtered
    #[arg(long, default_value_t = 3, value_name = "PIXELS", value_parser = clap::value_parser!(u32).range(1..))]
    min_size: u32,
    /// Width of the stars at half height, in pixels. By default it is measured; give it if the image has few stars
    #[arg(long, value_name = "PIXELS", value_parser = width)]
    fwhm: Option<f64>,
    /// Threads to use. By default, all there are. The result is the same
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Part (HDU) of the file to read, the first one being 0. By default, the first that is an image
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane in a cube, axis 3 varying fastest. A two-dimensional image has plane 1
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// One JSON object per line instead of a table
    #[arg(long)]
    json: bool,
}

fn sigmas(s: &str) -> Result<f32, String> {
    s.parse().ok().filter(|x| (2.0..=1000.0).contains(x)).ok_or("expected a number from 2 to 1000".into())
}

fn width(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (1.0..=30.0).contains(x)).ok_or("expected a number from 1 to 30".into())
}

/// What the header says about the numbers of the pixels.
pub(crate) struct Units {
    pub(crate) gain: Option<f64>,
    pub(crate) saturation: Option<f32>,
    /// Magnitude of a flux of 1, and where it comes from
    pub(crate) zero: Option<(f64, &'static str)>,
    /// Pan-STARRS keeps the pixels of its stacks as hyperbolic arcsines: offset and softening
    pub(crate) arcsine: Option<(f64, f64)>,
}

pub(crate) struct Image {
    pub(crate) header: Header,
    pub(crate) part: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<f32>,
    pub(crate) units: Units,
    pub(crate) sky: Result<Sky, String>,
    pub(crate) notes: Vec<String>,
}

pub(crate) fn units(h: &Header) -> crabfits::Result<Units> {
    let positive = |k: &str| Ok::<_, crabfits::Error>(h.float(k)?.filter(|v| *v > 0.0));
    let unit = h.text("BUNIT").unwrap_or_default().to_lowercase();
    let counts = !unit.contains("/s") && !unit.contains("s-1") && !unit.contains("s^-1") && !unit.contains("nanomagg");
    let gain = match positive("EGAIN")? {
        Some(g) => Some(g),
        None => positive("GAIN")?.or(positive("CELL.GAIN")?),
    };
    let zero = if unit.contains("nanomagg") {
        Some((22.5, "nanomaggies"))
    } else if let Some(z) = positive("MAGZP")? {
        Some((z, "MAGZP"))
    } else if let Some(z) = positive("MAGZERO")? {
        Some((z, "MAGZERO"))
    } else {
        // The one of Pan-STARRS is for one second.
        positive("FPA.ZP")?.zip(positive("EXPTIME")?).map(|(z, t)| (z + 2.5 * t.log10(), "FPA.ZP and EXPTIME"))
    };
    let arcsine = h.float("BOFFSET")?.zip(positive("BSOFTEN")?);
    let saturation = positive("SATURATE")?.filter(|_| arcsine.is_none()).map(|v| v as f32);
    Ok(Units { gain: gain.filter(|_| counts), saturation, zero, arcsine })
}

/// Counts from a pixel kept as a hyperbolic arcsine.
pub(crate) fn from_arcsine(v: f32, offset: f64, soft: f64) -> f32 {
    let e = (v as f64 * 0.4 * std::f64::consts::LN_10).exp();
    (offset + soft * (e - 1.0 / e)) as f32
}

fn read(o: &Options, threads: usize) -> Result<Image, String> {
    let file = crabfits::open(&o.file).map_err(|e| e.to_string())?;
    read_plane(file, o.part, o.plane, threads, Vec::new())
}

/// The pixels of one part of a file, as `detect` reads them.
pub(crate) fn read_file(file: &str, part_wanted: Option<usize>, threads: usize) -> Result<Image, String> {
    let f = crabfits::open(file).map_err(|e| e.to_string())?;
    read_open(f, part_wanted, threads, Vec::new())
}

/// Consume the open source so the inflated bytes are released before detection.
/// A spare of the right size is filled completely and reused across exposures.
pub(crate) fn read_open(
    file: crate::fits::Opened,
    part_wanted: Option<usize>,
    threads: usize,
    spare: Vec<f32>,
) -> Result<Image, String> {
    read_plane(file, part_wanted, 1, threads, spare)
}

pub(crate) fn read_plane(
    file: crate::fits::Opened,
    part_wanted: Option<usize>,
    plane: usize,
    threads: usize,
    mut spare: Vec<f32>,
) -> Result<Image, String> {
    let text = |e: crabfits::Error| e.to_string();
    let f = file.threads(threads);
    let images: Vec<usize> = (0..f.parts().len()).filter(|i| f.parts()[*i].content() == Content::Image).collect();
    let part = match part_wanted {
        Some(p) => p,
        // Some files begin with a list of numbers.
        None => {
            let flat = |i: &usize| f.image(*i).is_ok_and(|m| m.shape().len() > 1);
            *images.iter().find(|i| flat(i)).or(images.first()).ok_or("the file has no images")?
        }
    };
    let image = f.image(part).map_err(text)?;
    let [width, height, planes @ ..] = image.shape() else {
        return Err(format!("part {part} has a single axis: it is a list of numbers, not an image"));
    };
    let (width, height) = (*width, *height);
    if width == 0 || height == 0 || planes.contains(&0) {
        return Err(format!("part {part} has no pixels"));
    }
    if width.max(height) > 1 << 24 {
        return Err("the image is too large".into());
    }
    let mut notes = vec![];
    if part_wanted.is_none() && images.len() > 1 {
        notes.push(format!("the file has {} images: this is part {part}. For another, use --part", images.len()));
    }
    let count = crate::fits::plane_count(planes)?;
    if count > 1 {
        notes.push(format!("the image has {count} planes: reading plane {plane}"));
    }
    let mut ranges = vec![0..width, 0..height];
    ranges.extend(crate::fits::plane_ranges(planes, plane)?);
    let mut pixels: Vec<f32> = if !spare.is_empty() && spare.len() == width * height {
        image.region_into(&ranges, &mut spare).map_err(text)?;
        spare
    } else {
        drop(spare);
        image.region(&ranges).map_err(text)?
    };
    let parts = f.parts();
    let header = if part == 0 { parts[0].header.clone() } else { parts[part].header.with_primary(&parts[0].header) };
    let units = units(&header).map_err(text)?;
    if let Some((offset, soft)) = units.arcsine {
        let share = (1 << 16) / width + 1;
        each(
            threads,
            pixels.chunks_mut(share * width).collect(),
            || (),
            |(), row: &mut [f32]| {
                for v in row {
                    *v = from_arcsine(*v, offset, soft);
                }
            },
        );
    }
    let sky = crabfits::Sky::new(&header).map_err(text);
    Ok(Image { header, part, width, height, pixels, units, sky, notes })
}

pub fn run(o: &Options, verbose: bool) -> Result<(), String> {
    let start = Instant::now();
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);
    let place = |e: String| format!("{}: {e}", o.file);
    let mut image = read(o, threads).map_err(place)?;
    crate::fits::require_science(&image.header, &o.file)?;
    let reading = start.elapsed();
    let mut frame = Frame {
        width: image.width,
        height: image.height,
        pixels: &mut image.pixels,
        gain: image.units.gain,
        saturation: image.units.saturation,
    };
    let settings = Settings { threshold: o.threshold, pixels: o.min_size as usize, fwhm: o.fwhm, threads };
    let found = detect(&mut frame, &settings).map_err(place)?;
    let before = Instant::now();
    write(&image, &found, o.json, threads).map_err(|e| format!("could not write the table: {e}"))?;
    tell(&image, &found, o.fwhm.is_some());
    if verbose {
        let steps = std::iter::once(("reading", reading)).chain(found.steps.iter().copied());
        for (name, time) in steps.chain([("writing", before.elapsed())]) {
            eprintln!("{name:<24} {:>9.1} ms", ms(time));
        }
    }
    Ok(())
}

fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1000.0
}

fn tell(i: &Image, f: &Found, given: bool) {
    eprintln!(
        "{} sources in part {} ({} x {}); sky {}, noise {}",
        f.sources.len(),
        i.part,
        i.width,
        i.height,
        digits(f.sky as f64, 5),
        digits(f.noise as f64, 4)
    );
    if f.stars > 0 {
        eprintln!("stars are {:.2} pixels wide at half height", f.fwhm);
    } else if !given {
        eprintln!("note: too few bright stars to know their width: {:.1} pixels was taken. See --fwhm", f.fwhm);
    }
    match &i.units.zero {
        Some((z, from)) => eprintln!("magnitudes with a zero point of {z:.3} ({from})"),
        None => eprintln!("note: no zero point in the header, so no magnitudes"),
    }
    if i.units.gain.is_none() {
        eprintln!("note: no gain for these units, so errors leave out the noise of the light of each source");
    }
    if i.units.arcsine.is_some() {
        eprintln!("note: pixels kept as hyperbolic arcsines (BSOFTEN) were turned into counts");
    }
    if let Some(v) = f.padding {
        eprintln!("note: some areas are filled with {v}: those pixels were taken as without data");
    }
    let out = &f.left_out;
    let sides = [
        (out.first_rows, "first", "row"),
        (out.last_rows, "last", "row"),
        (out.first_columns, "first", "column"),
        (out.last_columns, "last", "column"),
    ];
    for (n, side, line) in sides.into_iter().filter(|s| s.0 > 0) {
        let lines = if n == 1 { format!("{side} {line} was") } else { format!("{side} {n} {line}s were") };
        eprintln!("note: the {lines} left out: the level there is not that of the sky next to it");
    }
    if let Err(e) = &i.sky {
        eprintln!("note: no positions in the sky, only pixels: {e}");
    }
    i.notes.iter().for_each(|n| eprintln!("note: {n}"));
}

const COLUMNS: &str =
    "ra,dec,name,error_arcsec,x,y,error_pixels,flux,flux_error,mag,mag_error,snr,fwhm_pixels,ellipticity,angle,flags";

/// A number with some significant digits.
fn digits(v: f64, n: i32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    if !(1e-6..1e15).contains(&v.abs()) {
        return format!("{v:.*e}", n as usize - 1);
    }
    let decimals = (n - 1 - v.abs().log10().floor() as i32).clamp(0, 20) as usize;
    format!("{v:.decimals$}")
}

/// Arcseconds that a pixel takes, in the middle of the image.
fn scale(i: &Image) -> Option<f64> {
    let sky = i.sky.as_ref().ok()?;
    let (x, y) = (i.width as f64 / 2.0, i.height as f64 / 2.0);
    let ((ra, dec), a, b) = (sky.to_sky(x, y), sky.to_sky(x + 1.0, y), sky.to_sky(x, y + 1.0));
    let from = |p: (f64, f64)| (((p.0 - ra + 540.0) % 360.0 - 180.0) * dec.to_radians().cos(), p.1 - dec);
    let ((ax, ay), (bx, by)) = (from(a), from(b));
    Some((ax * by - ay * bx).abs().sqrt() * 3600.0)
}

fn write(i: &Image, f: &Found, json: bool, threads: usize) -> std::io::Result<()> {
    let scale = scale(i);
    let chunks: Vec<(usize, &[Source])> = f.sources.chunks(2000).enumerate().collect();
    let texts = each(
        threads,
        chunks,
        || (),
        |(), (k, sources)| {
            let mut out = String::with_capacity(sources.len() * if json { 330 } else { 150 });
            for (n, s) in sources.iter().enumerate() {
                row(&mut out, k * 2000 + n + 1, s, i, scale, json);
            }
            out
        },
    );
    let mut to = std::io::stdout().lock();
    if !json {
        writeln!(to, "{COLUMNS}")?;
    }
    texts.iter().try_for_each(|t| to.write_all(t.as_bytes()))?;
    to.flush()
}

fn row(out: &mut String, n: usize, s: &Source, i: &Image, scale: Option<f64>, json: bool) {
    let place = i.sky.as_ref().ok().map(|k| k.to_sky(s.x, s.y));
    let mag = i.units.zero.filter(|_| s.flux > 0.0).map(|(z, _)| z - 2.5 * s.flux.log10());
    let mag_error = mag.map(|_| 1.085_736 * s.flux_error / s.flux);
    let cells = [
        ("ra", place.map(|p| format!("{:.7}", p.0))),
        ("dec", place.map(|p| format!("{:.7}", p.1))),
        ("name", Some(format!("d{n}"))),
        ("error_arcsec", scale.map(|k| digits(s.error * k, 3))),
        ("x", Some(format!("{:.3}", s.x))),
        ("y", Some(format!("{:.3}", s.y))),
        ("error_pixels", Some(digits(s.error, 3))),
        ("flux", Some(digits(s.flux, 7))),
        ("flux_error", Some(digits(s.flux_error, 4))),
        ("mag", mag.map(|m| format!("{m:.4}"))),
        ("mag_error", mag_error.map(|m| format!("{m:.4}"))),
        ("snr", Some(digits(s.snr, 4))),
        ("fwhm_pixels", Some(format!("{:.2}", s.fwhm))),
        ("ellipticity", Some(format!("{:.3}", s.ellipticity))),
        ("angle", Some(format!("{:.1}", s.angle))),
    ];
    if json {
        out.push('{');
        for (key, value) in cells {
            let _ = match value {
                Some(v) if key == "name" => write!(out, "\"{key}\":\"{v}\","),
                Some(v) => write!(out, "\"{key}\":{v},"),
                None => write!(out, "\"{key}\":null,"),
            };
        }
        let words: Vec<String> = s.flags.words().map(|w| format!("\"{w}\"")).collect();
        let _ = writeln!(out, "\"flags\":[{}]}}", words.join(","));
    } else {
        for (_, value) in cells {
            out.push_str(value.as_deref().unwrap_or(""));
            out.push(',');
        }
        let words: Vec<&str> = s.flags.words().collect();
        out.push_str(&words.join(" "));
        out.push('\n');
    }
}
