//! Add a display product and a separate unfiltered plane on the same grid.
use super::{
    check_output,
    filter::{self, Method, Settings},
    input_history, metadata, read, threads,
};
use crate::compare::fitsout::{self, Data, Hdu, float, history, int, text};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

fn region(s: &str) -> Result<Rect, String> {
    let parts: Vec<_> = s
        .split(',')
        .map(|x| x.trim().parse::<usize>())
        .collect::<Result<_, _>>()
        .map_err(|_| "expected four positive integers")?;
    let [x, y, w, h]: [usize; 4] = parts.try_into().map_err(|_| "expected X,Y,WIDTH,HEIGHT")?;
    if x == 0 || y == 0 || w == 0 || h == 0 {
        return Err("region coordinates and dimensions start at one".into());
    }
    Ok(Rect { x: x - 1, y: y - 1, w, h })
}

impl Rect {
    pub(crate) fn padded(self, w: usize, h: usize, halo: usize) -> Result<Self, String> {
        if self.x >= w || self.y >= h || self.w > w - self.x || self.h > h - self.y {
            return Err(format!("region outside the {w} by {h} image"));
        }
        let x = self.x.saturating_sub(halo);
        let y = self.y.saturating_sub(halo);
        Ok(Self { x, y, w: (self.x + self.w + halo).min(w) - x, h: (self.y + self.h + halo).min(h) - y })
    }

    pub(crate) fn extract(self, p: &[f32], width: usize) -> Vec<f32> {
        let mut pixels = Vec::with_capacity(self.w * self.h);
        for j in self.y..self.y + self.h {
            pixels.extend_from_slice(&p[j * width + self.x..j * width + self.x + self.w]);
        }
        pixels
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Width {
    Auto,
    Pixels(f64),
}
impl std::str::FromStr for Width {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        if text.eq_ignore_ascii_case("auto") {
            return Ok(Self::Auto);
        }
        text.parse().map(Self::Pixels).map_err(|_| "use --fwhm auto or a width in pixels".into())
    }
}

#[derive(clap::Args)]
pub struct Options {
    /// Input FITS, or the primary image of an Astrocrab stack
    pub(crate) file: String,
    /// New FITS with display pixels in HDU 0 and unfiltered pixels in HDU 1
    #[arg(short, long, value_name = "FITS")]
    pub(crate) output: PathBuf,
    /// Unsharp mask or damped Richardson-Lucy. Neither output is a measurement
    #[arg(long, value_enum, default_value = "unsharp")]
    pub(crate) method: Method,
    /// Gaussian full width at half maximum in pixels, 0.5 to 64, or auto for a robust measurement from at least three stars
    #[arg(long)]
    pub(crate) fwhm: Width,
    /// Strength of the mask (0 to 3, default 0.75) or fraction of RL correction (0 to 1, default 1)
    #[arg(long)]
    pub(crate) amount: Option<f64>,
    /// Maximum iterations for Richardson-Lucy, 1 to 50 [default: 6]
    #[arg(long)]
    pub(crate) iterations: Option<u16>,
    /// Noise sigma in image units. Defaults to a robust estimate from neighbouring pixels
    #[arg(long)]
    pub(crate) noise: Option<f64>,
    /// Soft threshold in noise sigmas, 0 to 10. Zero disables damping
    #[arg(long, default_value_t = 2.)]
    pub(crate) damping: f64,
    /// Sky pedestal for Richardson-Lucy. Defaults to a sampled median. Set it for objects filling the frame
    #[arg(long, allow_negative_numbers = true)]
    pub(crate) background: Option<f64>,
    /// Output region from the one-based lower left, in original FITS pixels. Includes a processing margin internally
    #[arg(long,value_name="X,Y,WIDTH,HEIGHT",value_parser=region)]
    pub(crate) region: Option<Rect>,
    /// Zero-based FITS HDU. Defaults to the first image
    #[arg(long)]
    pub(crate) part: Option<usize>,
    /// One-based plane, axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    pub(crate) plane: usize,
    /// Number of CPU threads
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=256))]
    pub(crate) threads: Option<u16>,
    /// Print the method, parameters, output grid and warnings as JSON
    #[arg(long)]
    pub(crate) json: bool,
}

pub(crate) fn process(o: &Options, verbose: bool, cancel: &AtomicBool) -> Result<serde_json::Value, String> {
    super::check_cancel(cancel)?;
    check_output(&o.output)?;
    if o.method == Method::Unsharp && (o.iterations.is_some() || o.background.is_some()) {
        return Err("--iterations and --background require --method rl".into());
    }
    let n = threads(o.threads);
    let frame = read(&o.file, o.part, o.plane, n, vec![])?;
    if crate::fits::display_notice(frame.header.text("ACPROD").as_deref()).is_some() {
        return Err("select the unfiltered data, not a display product or coverage map".into());
    }
    let (w, h) = (frame.width, frame.height);
    let (sky, noise) = filter::estimate(&frame.pixels, w).ok_or("no finite samples")?;
    let (fwhm, psf) = match o.fwhm {
        Width::Pixels(f) => (f, None),
        Width::Auto => {
            let psf = super::quality::psf(&frame.pixels, w, (sky, noise), frame.units.saturation)?;
            (psf.fwhm_px, Some(psf))
        }
    };
    let settings = Settings {
        method: o.method,
        fwhm,
        amount: o.amount.unwrap_or(if o.method == Method::Rl { 1. } else { 0.75 }),
        iterations: o.iterations.unwrap_or(6),
        background: o.background.unwrap_or(sky),
        noise: o.noise.unwrap_or(noise),
        damping: o.damping,
    };
    settings.check()?;
    let rect = o.region.unwrap_or(Rect { x: 0, y: 0, w, h });
    let padded = rect.padded(w, h, settings.halo())?;
    let patch;
    let input = if (padded.w, padded.h) == (w, h) {
        &frame.pixels
    } else {
        patch = padded.extract(&frame.pixels, w);
        &patch
    };
    let product = filter::apply(input, padded.w, settings, n, cancel)?;
    let local = Rect { x: rect.x - padded.x, y: rect.y - padded.y, ..rect };
    let result = if rect == padded { product.pixels } else { local.extract(&product.pixels, padded.w) };
    let original = if (rect.w, rect.h) == (w, h) { frame.pixels } else { rect.extract(&frame.pixels, w) };
    if !original.iter().any(|v| v.is_finite()) {
        return Err("no finite samples in the selected region".into());
    }
    let mut warnings = vec!["Display only. Use HDU 1 or the input FITS for measurements."];
    if frame.sky.is_err() && frame.header.has("CTYPE1") {
        warnings.push("Unsupported spatial WCS omitted. Use pixel coordinates.");
    }
    if o.method == Method::Rl {
        warnings.push("An assumed Gaussian PSF can create rings and false detail.");
        if !original.iter().any(|v| f64::from(*v) > settings.background) {
            warnings.push("No signal above the sky pedestal in this region.");
        }
    }
    if settings.noise == 0. || settings.damping == 0. {
        warnings.push("Noise damping is inactive.");
    }
    if frame.units.saturation.is_some_and(|level| original.iter().any(|&v| v >= level)) {
        warnings.push("The input includes saturated samples. Saturation cannot be reversed.");
    }
    let hdu = |kind| metadata(&frame.header, [rect.x, rect.y], kind);
    let mut keys = hdu("DISPLAY");
    let mut source = hdu("SOURCE");
    let provenance = input_history(&o.file, frame.part, o.plane)?;
    for list in [&mut keys, &mut source] {
        list.push(int("ACX0", rect.x as i64 + 1, "origin in input pixels"));
        list.push(int("ACY0", rect.y as i64 + 1, "origin in input pixels"));
        if frame.header.text("ACPROD").is_none() {
            if let Some(t) = frame.header.text("DATE-OBS") {
                list.push(text("DATE-OBS", &t, "input header"));
            }
            if let Ok(Some(t)) = frame.header.float("EXPTIME") {
                list.push(float("EXPTIME", t, "input exposure"));
            }
        }
        list.extend(provenance.iter().cloned());
    }
    keys.push(text("ACMETH", settings.method.label(), "display filter"));
    keys.push(float("ACFWHM", settings.fwhm, "Gaussian FWHM in pixels"));
    if let Some(psf) = psf {
        keys.push(int("ACPSFN", psf.stars as i64, "unsaturated point sources for FWHM"));
        keys.push(float("ACPSFMAD", psf.scatter_px, "robust FWHM scatter in pixels"));
    }
    keys.push(float("ACAMOUNT", settings.amount, "correction strength"));
    keys.push(float("ACNOISE", settings.noise, "noise in pixel units"));
    keys.push(float("ACDAMP", settings.damping, "soft threshold in sigma"));
    if settings.method == Method::Rl {
        keys.push(int("ACITER", product.iterations as i64, "RL iterations completed"));
        keys.push(float("ACSKY", settings.background, "sky pedestal"));
    }
    for msg in &warnings {
        keys.extend(history(msg));
        if !o.json || verbose {
            eprintln!("Warning: {msg}");
        }
    }
    source.extend(history("Input values in float32 physical units, before the display filter."));
    let hdus = [
        Hdu { name: "DISPLAY", w: rect.w, h: rect.h, cards: keys, data: Data::F32(&result) },
        Hdu { name: "ORIGINAL", w: rect.w, h: rect.h, cards: source, data: Data::F32(&original) },
    ];
    super::check_cancel(cancel)?;
    fitsout::create(&o.output, &hdus)?;
    Ok(serde_json::json!({"schema":"astrocrab.restore","version":1,"output":o.output,
            "display_only":true,"unfiltered_hdu":1,"input_part":frame.part,"input_plane":o.plane,
            "region":[rect.x+1,rect.y+1,rect.w,rect.h],"method":settings.method.label(),"fwhm_px":settings.fwhm,"estimated_psf":psf,
            "amount":settings.amount,"iterations":product.iterations,"noise":settings.noise,"damping":settings.damping,
            "background":(o.method==Method::Rl).then_some(settings.background),"warnings":warnings}))
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let summary = process(o, verbose, &AtomicBool::new(false))?;
    if o.json {
        println!("{summary}");
    } else {
        println!(
            "{}  {}  FWHM {:.2} px  sigma {:.5}  damping {:.1}  {} x {}",
            o.output.display(),
            o.method.label(),
            summary["fwhm_px"].as_f64().unwrap(),
            summary["noise"].as_f64().unwrap(),
            o.damping,
            summary["region"][2],
            summary["region"][3]
        );
    }
    Ok(ExitCode::SUCCESS)
}
