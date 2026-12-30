//! Explicit star positions only. Never infer that a round source is a star.
use super::{
    regions::Region,
    survey::{Field, Map, Plane},
};
use crate::{aperture::median, compare::fitsout::history};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Star {
    x: f64,
    y: f64,
    core: f64,
    radius: f64,
}
impl Star {
    fn r(self, i: usize, j: usize) -> f64 {
        ((i + 1) as f64 - self.x).hypot((j + 1) as f64 - self.y)
    }
    fn bounds(self, w: usize, h: usize) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let range = |c: f64, m: usize| {
            (c - 1. - self.radius).floor().max(0.) as usize..((c + self.radius).ceil() as usize).min(m)
        };
        (range(self.x, w), range(self.y, h))
    }
}
pub(super) struct Model {
    pub document: Value,
    pixels: Vec<f32>,
}
impl Model {
    pub fn fit(path: &str, f: &Field, p: &mut [f32]) -> Result<Self, String> {
        let (w, h) = (f.w, f.h);
        let mut reader =
            csv::ReaderBuilder::new().trim(csv::Trim::All).from_path(path).map_err(|e| format!("{path}: {e}"))?;
        let stars: Vec<Star> = reader
            .deserialize()
            .take(4097)
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{path}: expected x,y,core,radius. {e}"))?;
        if stars.is_empty() || stars.len() > 4096 {
            return Err("give 1 to 4096 halo stars".into());
        }
        let mut influence = vec![0u16; w * h];
        for s in &stars {
            if !(1.0..=w as f64).contains(&s.x)
                || !(1.0..=h as f64).contains(&s.y)
                || !(1.0..=2040.).contains(&s.core)
                || !((s.core + 8.)..=2048.).contains(&s.radius)
            {
                return Err(
                    "halo stars need FITS centres inside the image, core >= 1, radius >= core+8 and radius <= 2048"
                        .into(),
                );
            }
            let (cols, rows) = s.bounds(w, h);
            for j in rows {
                for i in cols.clone() {
                    if s.r(i, j) < s.radius {
                        influence[j * w + i] += 1;
                    }
                }
            }
        }
        let mut model = vec![0f32; w * h];
        let mut profiles = vec![];
        let mut incomplete = 0;
        for s in &stars {
            let (cols, rows) = s.bounds(w, h);
            let rings = (s.radius - s.core).ceil() as usize;
            let mut bins = vec![vec![]; rings];
            let mut sectors = vec![0u8; rings];
            let mut outer = vec![];
            let mut outer_angles = 0u8;
            let edge = s.radius - ((s.radius - s.core) * 0.15).max(2.);
            for j in rows.clone() {
                for i in cols.clone() {
                    let k = j * w + i;
                    let r = s.r(i, j);
                    if r < s.core {
                        model[k] = f32::NAN;
                    } else if r < s.radius && influence[k] == 1 && p[k].is_finite() {
                        let bin = ((r - s.core) as usize).min(rings - 1);
                        let a = ((j + 1) as f64 - s.y).atan2((i + 1) as f64 - s.x).to_degrees().rem_euclid(360.);
                        let bit = 1u8 << ((a / 45.) as u8).min(7);
                        bins[bin].push(f64::from(p[k]));
                        sectors[bin] |= bit;
                        if r >= edge {
                            outer.push(f64::from(p[k]));
                            outer_angles |= bit;
                        }
                    }
                }
            }
            // Require five octants even near a detector edge. Retain the
            // original signal and flag a profile when it cannot be measured.
            let reference = (outer.len() >= 24 && outer_angles.count_ones() >= 5).then(|| median(&mut outer));
            let values: Vec<_> = bins
                .iter_mut()
                .zip(sectors)
                .map(|(v, angular)| {
                    reference.filter(|_| angular.count_ones() >= 5 && v.len() >= 12).map(|bg| median(v) - bg)
                })
                .collect();
            let missing = values.iter().filter(|v| v.is_none()).count();
            if missing > 0 {
                incomplete += 1;
            }
            let mut removed = 0f64;
            for j in rows {
                for i in cols.clone() {
                    let at = j * w + i;
                    let r = s.r(i, j);
                    if r < s.core || r >= s.radius || !p[at].is_finite() || !model[at].is_finite() {
                        continue;
                    }
                    // Do not fill unmeasured rings by extrapolating in radius.
                    let b = ((r - s.core) as usize).min(rings - 1);
                    if values[b].is_none() {
                        continue;
                    }
                    let mut neighbours: Vec<_> =
                        values[b.saturating_sub(1)..(b + 2).min(rings)].iter().flatten().copied().collect();
                    let taper = ((s.radius - r) / (s.radius - edge)).min(1.);
                    let v = median(&mut neighbours).max(0.) * taper;
                    removed += v;
                    model[at] += v as f32;
                }
            }
            profiles.push(json!({"x":s.x,"y":s.y,"core_px":s.core,"radius_px":s.radius,
                "reference":reference,"rings":rings,"unmeasured_rings":missing,"removed_sum":removed}));
        }
        for (v, &m) in p.iter_mut().zip(&model) {
            *v -= m;
        }
        let document = json!({"sha256":crate::identify::sha256(path)?,"stars":profiles,
            "incomplete_profiles":incomplete,"core_pixels":model.iter().filter(|v|v.is_nan()).count(),
            "limit":"Positive radial excess over an outer annulus. True extended emission can be removed with scattered light."});
        Ok(Self { pixels: model, document })
    }

    pub fn flag(&self, regions: &mut [Region], w: usize) {
        for r in regions {
            if r.runs.iter().any(|&[y, a, b]| self.pixels[(y - 1) * w + a - 1..(y - 1) * w + b].iter().any(|&v| v > 0.))
            {
                r.flags.push("halo_subtracted");
            }
        }
    }

    pub fn save(&self, path: &Path, map: &Map) -> Result<(), String> {
        map.write(path,&[Plane{name:"HALO",product:"HALO",unit:"",data:&self.pixels}],
                &history("Fitted star halo in input units. NaN marks excluded cores. Compare detections with and without this subtraction."))
    }
}
