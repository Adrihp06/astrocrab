//! Read a single science plane and hash the same open FITS bytes. Resolve the
//! sky from full precision centroids, never the rounded annotation labels.
use super::{Cone, Options, matching::Detection};
use crate::{
    detect::{self, Frame, Settings},
    fits,
    geo::Position,
    identify,
};
use crabfits::{Fits, ReadAt};
use serde_json::{Value, json};
use std::io::{Read, Seek};

pub(super) struct Measured {
    pub image: fits::Image,
    pub summary: Value,
    pub field: Cone,
    pub radius: f64,
    pub detections: Vec<Detection>,
}

fn open(path: &str) -> Result<(fits::Opened, String), String> {
    let error = |e: std::io::Error| format!("{path}: {e}");
    let mut file = std::fs::File::open(path).map_err(error)?;
    let start = file.metadata().map_err(error)?;
    if !start.is_file() {
        return Err(format!("{path}: expected a regular FITS file"));
    }
    let mut magic = [0; 2];
    file.read_at(&mut magic, 0).map_err(error)?;
    file.rewind().map_err(error)?;
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(error)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    file.rewind().map_err(error)?;
    let source: Box<dyn ReadAt + Send> = if magic == [0x1f, 0x8b] {
        let mut bytes = vec![];
        flate2::read::MultiGzDecoder::new(file).read_to_end(&mut bytes).map_err(error)?;
        Box::new(bytes)
    } else {
        Box::new(file)
    };
    let sha = ctx.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    Ok((Fits::new(source).map_err(|e| format!("{path}: {e}"))?, sha))
}

/// Sample each edge and include all measured centroids before adding the
/// matching margin. The same envelope is checked on replay.
pub(super) fn border(image: &fits::Image, centre: Position) -> Result<f64, String> {
    let mut extent = 0f64;
    for i in 0..=128 {
        let t = i as f64 / 128.;
        for (x, y) in [(0., t), (1., t), (t, 0.), (t, 1.)] {
            extent = extent.max(centre.separation(&image.at(0.5 + x * image.width, 0.5 + y * image.height)?));
        }
    }
    Ok(extent)
}

pub(super) fn measurement(image: &fits::Image, s: &detect::Source, scale: f64, zero: Option<f64>) -> (Value, f64) {
    let local = identify::scale(image.sky(), s.x, s.y);
    let sigma = s.error * if local.is_finite() && local > 0. { local } else { scale };
    let magnitude = zero.filter(|_| s.flux > 0.).map(|z| z - 2.5 * s.flux.log10());
    let measured = json!({"flux":s.flux,"flux_error":s.flux_error,"snr":s.snr,"fwhm_pixels":s.fwhm,"ellipticity":s.ellipticity,
        "angle_deg":s.angle,"error_arcsec":sigma,"error_pixels":s.error,"magnitude":magnitude,
        "mag_error":magnitude.map(|_|1.085736*s.flux_error/s.flux)});
    (measured, sigma)
}

pub(super) fn measure(o: &Options, path: &str, notes: &mut Vec<String>) -> Result<Measured, String> {
    let before = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    let (file, sha) = open(path)?;
    let image = fits::image_at(&file, o.part, o.plane).map_err(|e| format!("{path}: {e}"))?;
    fits::require_science(&image.header, path)?;
    let (w, h) = (image.width, image.height);
    let (cx, cy) = ((w + 1.) / 2., (h + 1.) / 2.);
    let sky = image.sky();
    let at = |x, y| {
        let (a, d) = sky.to_sky(x, y);
        Position::new(a, d).map_err(|_| format!("invalid WCS at FITS {x},{y}"))
    };
    let centre = at(cx, cy)?;
    let scale = identify::scale(sky, cx, cy);
    if !scale.is_finite()
        || scale <= 0.
        || !sky.to_pixel(centre.ra, centre.dec).is_some_and(|(x, y)| (x - cx).hypot(y - cy) < 1e-3)
    {
        return Err("the WCS is singular or does not invert at the image centre".into());
    }
    let radius = o.match_radius.unwrap_or((scale * 3.).max(2. * o.wcs_error));
    let mut extent = border(&image, centre)?;
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, usize::from), usize::from);
    let mut data = detect::read_plane(file, Some(image.part), image.plane, threads, vec![])?;
    let after = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    #[cfg(unix)]
    let replaced = {
        use std::os::unix::fs::MetadataExt;
        (before.dev(), before.ino(), before.ctime(), before.ctime_nsec())
            != (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
    };
    #[cfg(not(unix))]
    let replaced = before.created().ok() != after.created().ok();
    if replaced || before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("the FITS file changed during measurement".into());
    }
    notes.append(&mut data.notes);
    let mut frame = Frame {
        width: data.width,
        height: data.height,
        pixels: &mut data.pixels,
        gain: data.units.gain,
        saturation: data.units.saturation,
    };
    let found = detect::detect(
        &mut frame,
        &Settings { threshold: o.threshold, pixels: o.min_size as usize, fwhm: None, threads },
    )?;
    let mut detections = Vec::with_capacity(found.sources.len());
    for (i, s) in found.sources.iter().enumerate() {
        let pos = at(s.x, s.y)?;
        extent = extent.max(centre.separation(&pos));
        let (measured, sigma) = measurement(&image, s, scale, data.units.zero.map(|(v, _)| v));
        detections.push(Detection::new(i + 1, s, pos, sigma, measured));
    }
    let name = std::path::Path::new(path).file_name().map(|f| crate::model::clean(&f.to_string_lossy()));
    let summary = json!({"file":name,"sha256":sha,"part":image.part,"plane":image.plane,"width":data.width,"height":data.height,
        "arcsec_per_pixel":scale,"date":image.date,"epoch_year":crate::observations::epoch(&image.header),
        "zero_point":data.units.zero.map(|(z,source)|json!({"value":z,"source":source})),
        "detection":{"threads":threads,"sky":found.sky,"noise":found.noise,"fwhm_pixels":found.fwhm,"width_stars":found.stars}});
    let field = Cone::new(centre, (extent + radius).min(648000.));
    Ok(Measured { image, summary, field, radius, detections })
}
