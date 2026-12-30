//! Side-by-side finder charts from the input pixels. The comparison's
//! quantitative registration and PSF model are separate from this display.
use super::{Input, Survey, analysis::check_size, list, number, task::Control};
use crate::{
    detect, fits,
    geo::Position,
    observations,
    view::{self, scale},
};
use eframe::egui;
use serde_json::{Value, json};

const SIDE: usize = 65;
const HALF: f64 = 32.;

pub(super) struct Stamp {
    grey: Vec<u8>,
    valid: Vec<bool>,
}

impl Stamp {
    pub fn png(&self) -> Result<String, String> {
        let png = view::png::grey_alpha(SIDE, SIDE, &self.grey, &self.valid).map_err(|e| e.to_string())?;
        Ok(crate::annotate::draw::base64(&png))
    }

    pub fn texture(&self, ctx: &egui::Context) -> egui::TextureHandle {
        let mut pixels = egui::ColorImage::from_gray([SIDE, SIDE], &self.grey);
        for (c, &valid) in pixels.pixels_mut().iter_mut().zip(&self.valid) {
            if !valid {
                *c = super::STRIP;
            }
        }
        ctx.load_texture("reference", pixels, egui::TextureOptions::NEAREST)
    }
}

pub(super) fn stamp(
    file: &Input,
    part: usize,
    plane: usize,
    threads: usize,
    target: Position,
    scale: f64,
) -> Result<Stamp, String> {
    let (container, img) = fits::open_at(&file.path, Some(part), plane)?;
    fits::require_science(&img.header, &file.path)?;
    let pixels = detect::read_plane(container, Some(part), plane, threads, Vec::new())?;
    let mut values = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        for x in 0..SIDE {
            // Tangent-plane offsets, north up and east left, in arcseconds.
            let sky = target.moved((HALF - x as f64) * scale * 1000., (HALF - y as f64) * scale * 1000., 1.);
            let value = img.sky().to_pixel(sky.ra, sky.dec).and_then(|(u, v)| {
                let (i, j) = super::pixel_of(u, v, pixels.width, pixels.height)?;
                let p = img.at(u, v).ok()?;
                (p.separation(&sky) < 0.01).then(|| pixels.pixels[(j - 1) * pixels.width + i - 1])
            });
            values.push(value.unwrap_or(f32::NAN));
        }
    }
    if !values[SIDE * SIDE / 2].is_finite() {
        return Err(format!("The target has no usable central pixel in {}.", view::basename(&file.path)));
    }
    let tone = scale::Stats::new(&values, SIDE);
    let map = tone.mapping(scale::Stretch::Auto, None, scale::CONTRAST);
    Ok(Stamp {
        grey: values.iter().map(|&v| map.grey(v).unwrap_or_default()).collect(),
        valid: values.iter().map(|v| v.is_finite()).collect(),
    })
}

pub(super) struct Pair {
    pub reference: Input,
    pub science: usize,
    pub scale: f64,
    pub radius: f64,
    pub doc: Value,
    pub images: [Stamp; 2],
}

impl Pair {
    pub fn compare(
        worker: &Control,
        survey: &Survey,
        index: usize,
        frame: usize,
        path: String,
        part: Option<usize>,
        plane: usize,
    ) -> Result<Self, String> {
        let slice = survey.slice;
        let target = survey.target(index)?;
        let science = &survey.files[survey.indices[frame - 1]];
        survey.check(worker)?;
        let reference = Input::read(path)?;
        if science.hash == reference.hash {
            return Err("Choose a different exposure for the reference.".into());
        }
        check_size(&reference.path, part, plane)?;
        let mut args = vec![
            format!("--science-part={}", slice.part),
            format!("--science-plane={}", slice.plane),
            format!("--reference-plane={plane}"),
        ];
        if let Some(hdu) = part {
            args.push(format!("--reference-part={hdu}"));
        }
        let doc = worker.run("compare", slice.threads, &args, &[&science.path, &reference.path])?;
        let sci = &doc["science"];
        let prior = &doc["reference"]["image"];
        if doc["reference"]["source"]["kind"] != "file"
            || doc["simulated_injection"] != false
            || sci["sha256"] != science.hash
            || sci["part"] != slice.part
            || sci["plane"] != slice.plane
            || prior["sha256"] != reference.hash
            || part.is_some_and(|p| prior["part"] != p)
            || prior["plane"] != plane
        {
            return Err("Comparison files or slices changed. Scan again.".into());
        }
        let scale = sci["pixel_scale_arcsec"].as_f64().filter(|s| *s > 0.).ok_or("Unknown pixel scale")?;
        let radius = survey.doc["controls"]["radius_arcsec"].as_f64().ok_or("Unknown matching radius")?;
        worker.check()?;
        let images = [
            stamp(science, slice.part, slice.plane, slice.threads, target, scale)?,
            stamp(&reference, number(&prior["part"]), plane, slice.threads, target, scale)?,
        ];
        survey.check(worker)?;
        reference.check()?;
        Ok(Self { reference, science: frame, scale, radius, doc, images })
    }

    pub fn nearby(&self, target: Position) -> Vec<Value> {
        let residuals = &self.doc["residuals"];
        ["candidates", "negative_candidates"]
            .into_iter()
            .flat_map(|key| list(&residuals[key]))
            .filter_map(|row| {
                let distance = target.separation(&observations::field_pos(row).ok()?);
                if distance > self.radius {
                    return None;
                }
                let mut hit = row.clone();
                hit["separation_arcsec"] = json!(distance);
                Some(hit)
            })
            .collect()
    }

    pub fn timing(&self) -> &'static str {
        let time = |v: &Value| chrono::DateTime::parse_from_rfc3339(v["date_utc"].as_str()?).ok();
        match (time(&self.doc["science"]), time(&self.doc["reference"]["image"])) {
            (Some(a), Some(b)) if a > b => "Earlier reference",
            (Some(_), Some(_)) => "Reference is not earlier",
            _ => "Chronology unknown",
        }
    }
}
