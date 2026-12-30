//! All masters are already combined. Dark frames contain dark current only,
//! and flats have already had their bias and dark subtracted.
use super::{Masters, detect, filter_name, fits, fitsout, history, read};
use crabfits::Header;
use serde_json::{Value, json};

// Exact order statistics in two passes and bounded space. Positive finite
// IEEE 754 values have the same ordering as their unsigned representation.
fn positive_median(pixels: &[f32]) -> Result<f64, String> {
    let mut coarse = vec![0usize; 65536];
    let mut count = 0usize;
    for &v in pixels {
        if v > 0. && v.is_finite() {
            coarse[(v.to_bits() >> 16) as usize] += 1;
            count += 1;
        }
    }
    if count <= pixels.len() / 2 {
        return Err("flat has too few valid positive samples".into());
    }
    let bucket = |bins: &[usize], mut rank: usize| {
        for (i, &n) in bins.iter().enumerate() {
            if rank < n {
                return (i as u32, rank);
            }
            rank -= n;
        }
        unreachable!("rank is less than the number of samples")
    };
    let (a, ia) = bucket(&coarse, (count - 1) / 2);
    let (b, ib) = bucket(&coarse, count / 2);
    coarse.fill(0);
    let mut right = if a == b { vec![] } else { vec![0usize; 65536] };
    for &v in pixels {
        // Bucket zero may also contain +0, which is not a flat measurement.
        if v > 0. && v.is_finite() {
            let code = v.to_bits();
            let slot = (code & 65535) as usize;
            if code >> 16 == a {
                coarse[slot] += 1;
            } else if code >> 16 == b {
                right[slot] += 1;
            }
        }
    }
    let left = f32::from_bits(a << 16 | bucket(&coarse, ia).0);
    let right = f32::from_bits(b << 16 | bucket(if a == b { &coarse } else { &right }, ib).0);
    Ok((f64::from(left) + f64::from(right)) / 2.)
}

struct Master {
    header: Header,
    pixels: Vec<f32>,
}

pub(super) struct Calibration {
    bias: Option<Master>,
    dark: Option<Master>,
    dark_seconds: Option<f64>,
    flat: Option<Master>,
    flat_level: Option<f64>,
    pub(super) log: Vec<Value>,
}

fn duration(h: &Header) -> Result<Option<f64>, String> {
    h.float("EXPTIME").map_err(|e| e.to_string()).and_then(|value| match value {
        Some(t) if !t.is_finite() || t <= 0. => Err("expected positive EXPTIME".into()),
        _ => Ok(value),
    })
}

fn check_pair(a: &Header, b: &Header, keys: &[&str]) -> Result<(), String> {
    for &k in keys {
        if let (Some(left), Some(right)) = (a.text(k), b.text(k))
            && !left.trim().eq_ignore_ascii_case(right.trim())
        {
            return Err(format!("{k} differs in the master and the science image"));
        }
    }
    for k in ["XBINNING", "YBINNING", "XORGSUBF", "YORGSUBF"] {
        if let (Ok(Some(left)), Ok(Some(right))) = (a.float(k), b.float(k))
            && left != right
        {
            return Err(format!("detector geometry differs in {k}"));
        }
    }
    Ok(())
}

impl Calibration {
    pub(super) fn load(
        e: &Masters,
        paths: &[String],
        dimensions: (usize, usize),
        threads: usize,
    ) -> Result<Self, String> {
        let mut log = vec![];
        let mut seen: Vec<String> = vec![];
        let mut master = |name: &Option<String>, role: &str| -> Result<Option<Master>, String> {
            let Some(name) = name else { return Ok(None) };
            if paths.iter().chain(&seen).any(|p| fits::same_file(p, name)) {
                return Err(format!(
                    "{role} must be distinct from science exposures and other masters. Keep masters outside an input folder"
                ));
            }
            seen.push(name.clone());
            let frame = read(name, None, 1, threads, vec![])?;
            if (frame.width, frame.height) != dimensions {
                return Err(format!("wrong dimensions for {role} master"));
            }
            if frame.header.has("ACPROD") || frame.header.float("NAXIS").ok().flatten() != Some(2.) {
                return Err(format!("use a two-dimensional calibration master for {role}"));
            }
            log.push(json!({"role":role,"path":name,"hdu":frame.part,"sha256":crate::identify::sha256(name)?}));
            Ok(Some(Master { header: frame.header, pixels: frame.pixels }))
        };
        let bias = master(&e.bias, "bias")?;
        let dark = master(&e.dark, "dark")?;
        let flat = master(&e.flat, "flat")?;
        if e.dark_seconds.is_some() && dark.is_none() {
            return Err("--dark-seconds requires --dark".into());
        }
        let dark_seconds = if let Some(frame) = &dark {
            let header = duration(&frame.header)?;
            if let (Some(a), Some(b)) = (e.dark_seconds, header)
                && (a - b).abs() > 1e-6 * b
            {
                return Err("--dark-seconds conflicts with dark EXPTIME".into());
            }
            Some(
                e.dark_seconds
                    .or(header)
                    .filter(|v| v.is_finite() && *v > 0.)
                    .ok_or("dark exposure unknown. Supply positive --dark-seconds")?,
            )
        } else {
            None
        };
        let flat_level = flat.as_ref().map(|f| positive_median(&f.pixels)).transpose()?;
        Ok(Self { bias, dark, dark_seconds, flat, flat_level, log })
    }

    pub(super) fn cards(&self) -> Vec<fitsout::Card> {
        let mut cards = Vec::new();
        for entry in &self.log {
            cards.extend(history(&format!("Master {} (HDU {}). SHA-256 follows", entry["role"], entry["hdu"])));
            cards.extend(history(entry["sha256"].as_str().unwrap()));
        }
        if let Some(t) = self.dark_seconds {
            cards.push(fitsout::float("ACDARK", t, "bias-free dark exposure in seconds"));
        }
        if let Some(v) = self.flat_level {
            cards.push(fitsout::float("ACFLAT", v, "normalizing median of positive flat samples"));
        }
        cards
    }
    pub(super) fn apply(&self, image: &mut detect::Image) -> Result<Value, String> {
        if image.header.has("ACPROD") && !self.log.is_empty() {
            return Err("calibration already applied or image is a derived product".into());
        }
        if !self.log.is_empty() && crate::observations::combined(&image.header) {
            return Err(
                "calibrate the individual exposures before stacking. This science image is already combined".into()
            );
        }
        for m in [&self.bias, &self.dark].into_iter().flatten() {
            super::units::integrated(&image.header)?;
            super::units::integrated(&m.header)?;
            check_pair(&image.header, &m.header, &["BUNIT", "INSTRUME", "READMODE"])?;
        }
        if let Some(f) = &self.flat {
            check_pair(&image.header, &f.header, &["INSTRUME", "READMODE"])?;
            if let (Some(science), Some(filter)) = (filter_name(&image.header), filter_name(&f.header))
                && science.trim() != filter.trim()
            {
                return Err("flat and science filters differ".into());
            }
        }
        let ratio = if let Some(t) = self.dark_seconds {
            let s = duration(&image.header)?.ok_or("dark scaling requires science EXPTIME")?;
            if !(s / t).is_finite() {
                return Err("invalid dark scaling".into());
            }
            s / t
        } else {
            0.
        };
        let mut masked = 0;
        if !self.log.is_empty() {
            for (i, p) in image.pixels.iter_mut().enumerate() {
                let mut v = f64::from(*p);
                if image.units.saturation.is_some_and(|s| *p >= s) {
                    v = f64::NAN;
                }
                if let Some(m) = &self.bias {
                    v -= f64::from(m.pixels[i]);
                }
                if let Some(m) = &self.dark {
                    v -= ratio * f64::from(m.pixels[i]);
                }
                if let Some(m) = &self.flat {
                    let f = f64::from(m.pixels[i]);
                    v = if f.is_finite() && f > 0. { v * self.flat_level.unwrap() / f } else { f64::NAN };
                }
                *p = v as f32;
                if !p.is_finite() {
                    *p = f32::NAN;
                    masked += 1;
                }
            }
            image.units.saturation = None;
            if masked == image.pixels.len() {
                return Err("calibration masked all pixels".into());
            }
        }
        Ok(json!({"masked":masked,"dark_factor":self.dark.as_ref().map(|_|ratio),"flat_median":self.flat_level}))
    }
}

#[derive(clap::Args)]
pub struct Single {
    /// Science exposure. Master files must be separate, two-dimensional images
    file: String,
    #[command(flatten)]
    masters: Masters,
    /// New uncompressed output FITS
    #[arg(long, short)]
    output: std::path::PathBuf,
    /// Input image HDU (zero-based)
    #[arg(long)]
    part: Option<usize>,
    /// One-based plane
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Number of CPU threads
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=256))]
    threads: Option<u16>,
    #[arg(long)]
    json: bool,
}

pub fn run(o: &Single) -> Result<std::process::ExitCode, String> {
    super::check_output(&o.output)?;
    if !o.masters.any() {
        return Err("select at least one of --bias, --dark and --flat".into());
    }
    let n = super::threads(o.threads);
    let mut image = read(&o.file, o.part, o.plane, n, vec![])?;
    let (w, h) = (image.width, image.height);
    let masters = Calibration::load(&o.masters, std::slice::from_ref(&o.file), (w, h), n)?;
    let stats = masters.apply(&mut image)?;
    let mut cards = super::metadata(&image.header, [0, 0], "CALIB");
    // The science exposure keeps its identity after detector calibration.
    // These are also the keys used to exclude repeated observations.
    for c in image.header.cards().filter(|c| c.valued && crate::observations::exposure_key(c.key)) {
        if let Some(value) = image.header.text(c.key) {
            cards.push(fitsout::text(c.key, &value, "input exposure identifier"));
        }
    }
    for key in ["DATE-OBS", "DATE_OBS", "TIMESYS", "READMODE", "TIME-OBS"] {
        if let Some(value) = image.header.text(key) {
            cards.push(fitsout::text(key, &value, "input header"));
        }
    }
    for key in ["EXPTIME", "MJD-OBS", "MJD_OBS", "JD", "XBINNING", "YBINNING", "XORGSUBF", "YORGSUBF"] {
        if let Ok(Some(value)) = image.header.float(key) {
            cards.push(fitsout::float(key, value, "input header"));
        }
    }
    cards.extend(super::input_history(&o.file, image.part, o.plane)?);
    cards.extend(masters.cards());
    cards.extend(history("Non-finite, saturated and invalid flat samples are NaN."));
    fitsout::create(
        &o.output,
        &[fitsout::Hdu { name: "CALIB", w, h, cards, data: fitsout::Data::F32(&image.pixels) }],
    )?;
    if o.json {
        println!(
            "{}",
            json!({"schema":"astrocrab.calibrate","version":1,"width":w,"height":h,"part":image.part,
            "plane":o.plane,"file":o.file,"output":o.output,"masters":masters.log,"calibration":stats})
        );
    } else {
        println!("{}  {w} x {h}  {} masked samples", o.output.display(), stats["masked"]);
    }
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_positive_flat_median_with_bounded_scratch() {
        for n in [2, 3, 7, 328, 995, 12050] {
            let mut good: Vec<_> = (0..n).map(|i| (1 + (i * 137) % 535) as f32 * 0.07).collect();
            let mut raw = good.clone();
            if n > 7 {
                raw.extend([f32::NAN, 0., -2., f32::INFINITY]);
            }
            assert_eq!(positive_median(&raw).unwrap(), super::super::middle(&mut good));
        }
        assert_eq!(positive_median(&[0., f32::from_bits(1), f32::from_bits(3)]).unwrap(), f64::from(f32::from_bits(2)));
        assert!(positive_median(&[0., -1., 1., 2.]).is_err());
    }
}
