//! Windowed FITS access. Keep the same open file for the preview, the
//! rendering worker, aperture photometry and single-pixel inspection.
mod origin;
mod render;
mod storage;
mod upgrade;
pub(super) use upgrade::FullPlane;
mod worker;

use super::{App, Built, Options, Stretch, View, basename, egui, scale};
use crate::{detect, fits, view};
use crabfits::{Fits, ReadAt};
use origin::Origin;
use serde_json::json;
use std::io::Read;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;
use storage::{Storage, centre};

const AUTO: usize = 32_000_000;
const SIDE: usize = 512;
const CHUNK: usize = 1 << 19;

// An external gzip stream does not support random access. Limit expansion
// before reading its HDUs. A small stream still opens like any other FITS.
pub(in crate::view) fn open(o: &Options) -> Result<(fits::Opened, Origin), String> {
    let origin = Origin::open(&o.image)?;
    let file = from_origin(o, &origin)?;
    Ok((file, origin))
}

fn from_origin(o: &Options, origin: &Origin) -> Result<fits::Opened, String> {
    let path = &o.image;
    let err = |e: std::io::Error| format!("{path}: {e}");
    let mut f = origin.file.try_clone().map_err(err)?;
    let mut magic = [0; 2];
    f.read_at(&mut magic, 0).map_err(err)?;
    let source: Box<dyn ReadAt + Send> = if magic == [0x1f, 0x8b] {
        let why = "decompress this gzip stream to a FITS file for region reads, or use --full with enough memory";
        if o.tiles {
            return Err(why.into());
        }
        std::io::Seek::rewind(&mut f).map_err(err)?;
        const LIMIT: u64 = 128 << 20;
        let mut bytes = vec![];
        flate2::read::MultiGzDecoder::new(f).take(LIMIT + 1).read_to_end(&mut bytes).map_err(err)?;
        if bytes.len() as u64 > LIMIT {
            return Err(format!("{path}: expanded size exceeds 128 MiB. {why}"));
        }
        Box::new(bytes)
    } else {
        Box::new(f)
    };
    let file = Fits::new(source).map_err(|e| format!("{path}: {e}"))?;
    origin.check()?;
    Ok(file)
}

// Follow the ordinary reader's WCS-first choice, including the fallback
// to the first image with at least two axes when there is no usable WCS.
pub(in crate::view) fn select(o: &Options, file: &fits::Opened, image: Option<&fits::Image>) -> Option<usize> {
    let part = image
        .map(|im| im.part)
        .or(o.part)
        .or_else(|| (0..file.parts().len()).find(|&p| file.image(p).is_ok_and(|im| im.shape().len() >= 2)))?;
    let im = file.image(part).ok()?;
    let [w, h, ..] = im.shape() else { return None };
    (o.tiles || w.saturating_mul(*h) >= AUTO).then_some(part)
}

pub(in crate::view) fn build(
    o: &Options,
    (file, origin): (fits::Opened, Origin),
    image: Result<fits::Image, String>,
    parts: Vec<(usize, usize, usize, usize)>,
    part: usize,
    started: Instant,
    threads: usize,
) -> Result<Built, String> {
    if o.online
        || !o.overlay.is_empty()
        || !o.survey.is_empty()
        || !o.catalogue.is_empty()
        || o.start_field()
        || o.field_report.is_some()
        || !o.identify.is_empty()
        || o.deep.is_some()
        || o.threshold.is_some()
        || o.min_size.is_some()
        || o.match_radius.is_some()
        || o.wcs_error.is_some()
        || o.bin.is_some_and(|n| n != 1)
    {
        return Err("Region reads skip whole-field analysis, overlays and --bin. Use --full instead of --tiles with enough memory for the complete plane.".into());
    }
    let source = Arc::new(Source::new(file, part, o.plane, origin)?);
    let [w, h] = source.size;
    if let Some([x, y]) = o.center
        && (!(1.0..=w as f64).contains(&x) || !(1.0..=h as f64).contains(&y))
    {
        return Err(format!("--center lies outside the {w} x {h} image"));
    }
    let name = basename(&o.image);
    let product = source.file.parts()[part].header.text("ACPROD");
    let spp = image
        .as_ref()
        .ok()
        .map(|im| crate::identify::scale(im.sky(), (w as f64 + 1.) / 2., (h as f64 + 1.) / 2.))
        .filter(|s| s.is_finite() && *s > 0.);
    let command = (spp.is_some() && fits::display_notice(product.as_deref()).is_none())
        .then(|| view::command(o, &name, part))
        .flatten();
    let data = json!({
        "width":w, "height":h, "part":part, "plane":o.plane, "product":product,
        "projection":image.as_ref().ok().and_then(|im| im.header.text("CTYPE1")),
        "no_sky":image.as_ref().err(), "arcsec_per_pixel":spp, "command":command,
        "catalogue":{"mode":"offline"}, "detection_status":"Region reads",
        "notes":["Open Field for full-plane analysis up to 64 Mpx. Automatic display levels use a sample. Min / max reads the whole plane in strips."]
    });
    // Validate a restored session on the opening thread, never hash a
    // newly visited plane just because the folder started with a session.
    if o.session.is_some() {
        source.checksum()?;
    }
    let overview = source.overview()?;
    let (pixels, width) = overview.sample();
    let stats = scale::Stats::new(pixels, width);
    let large = Large { source, overview, renderer: render::Renderer::default() };
    Ok(Built {
        data,
        large: Some(Box::new(large)),
        pointing: None,
        diffuse: None,
        sha256: None,
        pixels: vec![],
        stats,
        threads,
        grid: None,
        part,
        plane: o.plane,
        image: image.ok(),
        parts,
        steps: vec![("FITS headers and sample", started.elapsed())],
        started,
        bin: 1,
    })
}

struct Overview {
    width: usize,
    pixels: Vec<f32>,
    distribution: Vec<f32>,
}

impl Overview {
    fn sample(&self) -> (&[f32], usize) {
        if self.distribution.is_empty() { (&self.pixels, self.width) } else { (&self.distribution, 1) }
    }
}

struct Source {
    file: fits::Opened,
    part: usize,
    axes: Vec<Range<usize>>,
    size: [usize; 2],
    arcsine: Option<(f64, f64)>,
    gain: Option<f64>,
    saturation: Option<f32>,
    origin: Origin,
    storage: Option<Storage>,
}

impl Source {
    fn new(file: fits::Opened, part: usize, plane: usize, origin: Origin) -> Result<Self, String> {
        let im = file.image(part).map_err(|e| e.to_string())?;
        let [w, h, axes @ ..] = im.shape() else { return Err("Expected an image plane".into()) };
        let size = [*w, *h];
        if size.contains(&0) || *w.max(h) > 1 << 24 {
            return Err("Region reads require axes of 1 to 16777216 pixels".into());
        }
        let header = &file.parts()[part].header;
        let storage = im.is_compressed().then(|| Storage::new(header, im.shape())).transpose()?;
        let header = header.with_primary(&file.parts()[0].header);
        let units = detect::units(&header).map_err(|e| e.to_string())?;
        let axes = fits::plane_ranges(axes, plane)?;
        Ok(Self {
            file: file.threads(1),
            part,
            size,
            axes,
            arcsine: units.arcsine,
            gain: units.gain,
            saturation: units.saturation,
            origin,
            storage,
        })
    }

    fn check(&self) -> Result<(), String> {
        self.origin.check()
    }

    fn checksum(&self) -> Result<&str, String> {
        self.origin.checksum()
    }

    fn ranges(&self, x: Range<usize>, y: Range<usize>) -> Vec<Range<usize>> {
        let mut axes = vec![x, y];
        axes.extend_from_slice(&self.axes);
        axes
    }

    // Zero-based half-open ranges, y growing towards the top.
    fn read(&self, x: Range<usize>, y: Range<usize>, pixels: &mut Vec<f32>) -> Result<(), String> {
        if x.len().saturating_mul(y.len()) > CHUNK.max(self.storage.map_or(0, |t| t.cells)) {
            return Err("FITS strip exceeds the reading buffer".into());
        }
        pixels.resize(x.len() * y.len(), 0.);
        self.file
            .image(self.part)
            .and_then(|im| im.region_into(&self.ranges(x, y), pixels))
            .map_err(|e| e.to_string())?;
        if let Some((offset, soft)) = self.arcsine {
            for v in pixels {
                *v = detect::from_arcsine(*v, offset, soft);
            }
        }
        Ok(())
    }

    fn pixel(&self, i: usize, j: usize) -> Result<f64, String> {
        self.check()?;
        let mut v = [0f64];
        self.file
            .image(self.part)
            .and_then(|im| im.region_into(&self.ranges(i - 1..i, j - 1..j), &mut v))
            .map_err(|e| e.to_string())?;
        self.check()?;
        Ok(self.arcsine.map_or(v[0], |(offset, soft)| f64::from(detect::from_arcsine(v[0] as f32, offset, soft))))
    }

    fn overview(&self) -> Result<Overview, String> {
        if let Some(storage) = self.storage {
            return storage.overview(self);
        }
        let [w, h] = self.size;
        // Cap initial decoding at eight million samples even for very
        // wide panoramas. Keep the centre of every preview cell aligned.
        let (nx, ny) = (w.min(SIDE), h.min(SIDE).min(((8 << 20) / w).max(16)));
        let mut row = vec![];
        let mut pixels = Vec::with_capacity(nx * ny);
        for j in 0..ny {
            let y = centre(j, ny, h);
            if w <= CHUNK {
                self.read(0..w, y..y + 1, &mut row)?;
                pixels.extend((0..nx).map(|i| row[centre(i, nx, w)]));
            } else {
                // Even very wide strips must respect the same startup budget.
                for i in 0..nx {
                    let x = centre(i, nx, w);
                    self.read(x..x + 1, y..y + 1, &mut row)?;
                    pixels.push(row[0]);
                }
            }
        }
        self.check()?;
        Ok(Overview { width: nx, pixels, distribution: vec![] })
    }
}

pub(in crate::view) struct Large {
    source: Arc<Source>,
    overview: Overview,
    renderer: render::Renderer,
}

impl Large {
    pub(super) fn patch(&self, x: Range<usize>, y: Range<usize>) -> Result<Vec<f32>, String> {
        self.source.check()?;
        let mut pixels = vec![];
        self.source.read(x, y, &mut pixels)?;
        self.source.check()?;
        Ok(pixels)
    }

    pub(super) fn calibration(&self) -> (Option<f64>, Option<f32>) {
        (self.source.gain, self.source.saturation)
    }

    pub(super) fn sample(&self) -> &[f32] {
        self.overview.sample().0
    }
}

impl Built {
    pub(super) fn checked_checksum(&self) -> Result<&str, String> {
        match self.large.as_ref() {
            Some(large) => large.source.checksum(),
            None => self.sha256.as_deref().ok_or_else(|| "no image checksum".into()),
        }
    }
}

impl App {
    pub(super) fn checksum(&self) -> Result<&str, String> {
        if self.built.large.is_none() {
            self.check_origin()?;
        }
        self.built.checked_checksum()
    }

    pub(super) fn pixel_value(&self, i: usize, j: usize) -> Result<f64, String> {
        if let Some(large) = &self.built.large {
            return large.source.pixel(i, j);
        }
        Ok(f64::from(self.built.pixels[(j - 1) * self.size().0 + i - 1]))
    }
}

impl App {
    pub(super) fn paint_regions(&mut self, painter: &egui::Painter, centre: (f64, f64), view: View) -> bool {
        let Some(large) = &mut self.built.large else { return false };
        let display = worker::Display {
            how: self.stretch,
            range: self.inspect.range,
            contrast: self.contrast,
            invert: self.invert,
        };
        large.paint(painter, view, centre, &mut self.built.stats, display, self.series.verbose);
        true
    }
}

// Query runs identify on a bounded cutout. Verify the response on the
// query thread against the same open FITS, including any locally numbered
// detection. Field-wide numbering would be wrong on a 513 x 513 cutout.
pub(super) struct Query {
    source: Arc<Source>,
    image: fits::Image,
}

impl Large {
    pub(super) fn unchanged(&self) -> Result<(), String> {
        self.source.check()
    }

    pub(super) fn query(&self, image: &fits::Image) -> Query {
        Query { source: self.source.clone(), image: image.clone() }
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.renderer.error.as_deref()
    }
}

impl Query {
    pub(super) fn verify(&self, doc: &serde_json::Value, x: f64, y: f64) -> Result<serde_json::Value, String> {
        use crate::{identify, view::merge};
        let fits = &doc["request"]["fits"];
        let (Some(rx), Some(ry)) = (fits["x"].as_f64(), fits["y"].as_f64()) else {
            return Err("Missing query position".into());
        };
        let im = &self.image;
        if (x - rx).abs() > 0.001
            || (y - ry).abs() > 0.001
            || super::pixel_of(rx, ry, im.width as usize, im.height as usize).is_none()
        {
            return Err("The answer is about another pixel".into());
        }
        let sha256 = self.source.checksum()?;
        let mut detections = vec![];
        if doc["measurement"]["status"] == "single" {
            let measured =
                identify::measure::measure(&self.source.file, im, rx, ry, identify::scale(im.sky(), rx, ry), 3., 1)?;
            let chosen = measured.source.ok_or("Could not verify the local source")?;
            let row = &measured.json["source"];
            detections.push(merge::Det {
                mark: 0,
                name: row["name"].as_str().ok_or("Missing source name")?.into(),
                x: row["x"].as_f64().ok_or("Missing source x")?,
                y: row["y"].as_f64().ok_or("Missing source y")?,
                position: Some(chosen.position),
            });
        }
        self.source.check()?;
        let field = merge::Field {
            sha256,
            part: im.part,
            plane: im.plane,
            width: im.width,
            height: im.height,
            grid: None,
            detections: &detections,
        };
        merge::merge_at(doc, "this query", &field, Some(im.at(rx, ry)?)).map(|(_, report)| report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Parser)]
    struct Args {
        #[command(flatten)]
        options: Options,
    }

    pub(super) fn args(flags: &[&str]) -> Options {
        Args::parse_from(["view", "site/sky.fits", "--offline", "--threads", "1"].iter().chain(flags)).options
    }

    // Serve a virtual i16 cube without allocating the planes. Count every
    // requested byte, including the gaps crabfits may read between rows.
    struct Cube {
        header: Vec<u8>,
        size: usize,
        read: Arc<AtomicUsize>,
    }

    impl ReadAt for Cube {
        fn size(&self) -> std::io::Result<u64> {
            Ok(self.size as u64)
        }
        fn read_at(&self, buf: &mut [u8], at: u64) -> std::io::Result<()> {
            let at = at as usize;
            if at + buf.len() > self.size {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            self.read.fetch_add(buf.len(), Ordering::Relaxed);
            let n = self.header.len().saturating_sub(at).min(buf.len());
            if n > 0 {
                buf[..n].copy_from_slice(&self.header[at..at + n]);
            }
            for (i, pair) in buf[n..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let k = (at + n - 2880) / 2 + i;
                pair.copy_from_slice(&((k % 251) as i16).to_be_bytes());
            }
            Ok(())
        }
    }

    pub(super) fn cube(w: usize, h: usize) -> (fits::Opened, Arc<AtomicUsize>) {
        let read = Arc::new(AtomicUsize::new(0));
        let mut header = String::new();
        for (k, v) in [
            ("SIMPLE", "T"),
            ("BITPIX", "16"),
            ("NAXIS", "4"),
            ("NAXIS1", &w.to_string()),
            ("NAXIS2", &h.to_string()),
            ("NAXIS3", "3"),
            ("NAXIS4", "2"),
            ("BLANK", "0"),
            ("BZERO", "5"),
            ("GAIN", "1.8"),
            ("SATURATE", "90"),
            ("BSCALE", "0.5"),
        ] {
            header.push_str(&format!("{:<80}", format!("{k:<8}= {v:>20}")));
        }
        header.push_str("END");
        let mut header = header.into_bytes();
        header.resize(2880, b' ');
        let cube = Cube { header, size: 2880 + (w * h * 6 * 2).next_multiple_of(2880), read: read.clone() };
        let file: fits::Opened = Fits::new(Box::new(cube) as Box<dyn ReadAt + Send>).unwrap();
        (file, read)
    }

    #[test]
    fn a_hundred_megapixels_opens_without_a_whole_plane_or_checksum() {
        let (file, read) = cube(10000, 10000);
        let o = args(&["--plane", "5"]);
        assert_eq!(select(&o, &file, None), Some(0));
        let built = build(
            &o,
            (file, Origin::open("site/sky.fits").unwrap()),
            Err("no WCS".into()),
            vec![(0, 10000, 10000, 6)],
            0,
            Instant::now(),
            1,
        )
        .unwrap();
        assert!(built.pixels.is_empty() && built.sha256.is_none());
        let large = built.large.unwrap();
        assert_eq!(large.sample().len(), SIDE * SIDE);
        assert_eq!(large.calibration(), (Some(1.8), Some(90.)));
        assert!(read.load(Ordering::Relaxed) < 11_000_000);
        let before = read.load(Ordering::Relaxed);
        assert_eq!(large.source.pixel(1, 1).unwrap(), 5. + 0.5 * ((400_000_000 % 251) as f64));
        assert_eq!(large.source.pixel(10000, 10000).unwrap(), 5. + 0.5 * ((499_999_999 % 251) as f64));
        assert_eq!(read.load(Ordering::Relaxed) - before, 4);
        assert!(large.patch(0..10000, 0..10000).is_err());
    }

    #[test]
    fn a_forced_small_field_retains_the_original_transform_and_values() {
        let full = view::build(&args(&["--full"]), false, false, None).unwrap();
        let tile = view::build(&args(&["--tiles"]), false, false, None).unwrap();
        let large = tile.large.as_ref().unwrap();
        assert_eq!(tile.checked_checksum().unwrap(), full.checked_checksum().unwrap());
        for (x, y) in [(1., 1.), (50.263, 34.66), (256., 256.)] {
            let p = full.image.as_ref().unwrap().at(x, y).unwrap();
            let q = tile.image.as_ref().unwrap().at(x, y).unwrap();
            assert!(p.separation(&q) < 1e-8);
            let (i, j) = (x.round() as usize, y.round() as usize);
            assert_eq!(large.source.pixel(i, j).unwrap() as f32, full.pixels[(j - 1) * 256 + i - 1]);
        }
        assert!(view::build(&args(&["--tiles", "--bin", "2"]), false, false, None).is_err());
    }
    #[test]
    fn point_queries_check_the_exact_wcs_and_locally_numbered_source() {
        let b = view::build(&args(&["--tiles"]), false, false, None).unwrap();
        let im = b.image.as_ref().unwrap();
        let q = b.large.as_ref().unwrap().query(im);
        let pos = im.at(50., 35.).unwrap();
        let mut doc = json!({
            "schema":"astrocrab.report","command":"identify",
            "image":{"sha256":b.checked_checksum().unwrap(),"part":0,"plane":1},
            "request":{"fits":{"x":50.,"y":35.},"sky":pos},
            "measurement":{"status":"none"},"query":{"position":pos}
        });
        assert!(q.verify(&doc, 50., 35.).is_ok());
        assert!(q.verify(&doc, 51., 35.).is_err());
        doc["request"]["sky"]["ra"] = json!(pos.ra + 1.);
        assert!(q.verify(&doc, 50., 35.).is_err());
        doc["request"]["sky"] = json!(pos);
        let m = crate::identify::measure::measure(&q.source.file, im, 50., 35., 1., 3., 1).unwrap();
        assert_eq!(m.json["status"], "single");
        doc["measurement"] = m.json;
        assert!(q.verify(&doc, 50., 35.).is_ok());
        doc["measurement"]["source"]["x"] = json!(51.);
        assert!(q.verify(&doc, 50., 35.).is_err());
    }
    #[test]
    fn replacing_an_open_path_even_with_same_length_and_date_invalidates_reads_and_exports() {
        let root = std::env::temp_dir().join(format!("astrocrab-regions-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("image.fits");
        let replacement = root.join("other.fits");
        let bytes = std::fs::read("site/sky.fits").unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let date = path.metadata().unwrap().modified().unwrap();
        let mut o = args(&["--tiles"]);
        o.image = path.to_string_lossy().into_owned();
        let b = view::build(&o, false, false, None).unwrap();
        let l = b.large.as_ref().unwrap();
        let pending = view::build(&o, false, false, None).unwrap();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let mut app = super::super::interactive(&o, pending, false, &egui::Context::default(), viewport);
        app.select_at(50., 35., 0.01);
        assert!(app.command_text().is_some());
        let hash = b.checked_checksum().unwrap();
        assert_eq!(hash, crate::identify::sha256(&o.image).unwrap());
        let mut altered = bytes;
        altered[2880] ^= 1;
        std::fs::write(&replacement, altered).unwrap();
        std::fs::File::options().write(true).open(&replacement).unwrap().set_modified(date).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert_eq!(date, path.metadata().unwrap().modified().unwrap());
        assert!(l.unchanged().is_err());
        assert!(l.source.pixel(1, 1).is_err());
        assert!(l.patch(0..2, 0..2).is_err());
        assert!(b.checked_checksum().is_err());
        assert!(app.checksum().is_err());
        assert!(app.command_text().is_none());
        for kind in ["DS9 region", "Siril CSV", "PNG cutout", "JSON"] {
            let err = app.selection_export(kind).unwrap_err();
            assert!(err.contains("FITS file changed"), "{kind}: {err}");
        }
        drop(app);
        drop(b);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
