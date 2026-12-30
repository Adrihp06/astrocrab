//! Look for straight sections of faint ridges. For each of 16 directions
//! compare a narrow strip to parallel control strips on both sides. A
//! candidate is a location to inspect, never a morphological classification.
use super::{
    scales::Field as Normalized,
    survey::{Field, Map, Plane},
};
use crate::{
    aperture::robust,
    compare::fitsout::{history, int},
};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, Default)]
struct Best {
    score: f32,
    angle: f32,
}

#[derive(Clone, Copy, Default)]
struct BoxSum {
    sum: f64,
    n: i32,
}
impl BoxSum {
    fn add(&mut self, v: Self, sign: i32) {
        self.n += v.n * sign;
        self.sum += v.sum * f64::from(sign);
    }
    fn mean(self) -> f64 {
        self.sum / f64::from(self.n)
    }
}

struct Bank<'a> {
    strip: usize,
    length: usize,
    f: &'a Normalized<'a>,
}
impl Bank<'_> {
    /// Integrate one cross section across the short dimension. Both
    /// flanks have the same width as the central strip. A one-strip gap
    /// limits contamination near a bright ridge.
    fn sections(&self, transpose: bool) -> Vec<f32> {
        let f = self.f;
        let (w, h) = if transpose { (f.h, f.w) } else { (f.w, f.h) };
        let side = self.strip;
        let mut data = vec![f32::NAN; w * h];
        crate::compare::par::rows(f.threads, h, &mut data, |x, col| {
            let mut prefix = vec![BoxSum::default(); h + 1];
            for i in 0..h {
                let k = if transpose { x * f.w + i } else { i * f.w + x };
                prefix[i + 1] = prefix[i];
                if f.good[k] > 0 {
                    prefix[i + 1].n += 1;
                    prefix[i + 1].sum += f64::from(f.z[k]);
                }
            }
            let at = |y: usize| {
                let mut s = prefix[y + side];
                s.add(prefix[y], -1);
                s
            };
            for start in 0..=h - 5 * side {
                let v = [at(start), at(start + 2 * side), at(start + 4 * side)];
                if v.iter().any(|b| b.n * 3 < (side * 2) as i32) {
                    continue;
                }
                let mu = v[1].mean() - (v[0].mean() + v[2].mean()) * 0.5;
                let variance = 1. / f64::from(v[1].n) + 0.25 * (1. / f64::from(v[0].n) + 1. / f64::from(v[2].n));
                col[start + 2 * side + side / 2] = (mu / variance.sqrt()) as f32;
            }
        });
        data
    }

    /// Traverse parallel sheared rows once for this slope. Use disjoint
    /// cross sections and count only the positions with both flanks.
    fn oriented(&self, transpose: bool, slope: f64, contrast: &[f32], scores: &mut [f32]) {
        let f = self.f;
        let (w, h) = if transpose { (f.h, f.w) } else { (f.w, f.h) };
        let len = self.length;
        let offsets: Vec<_> = (0..w).map(|x| (x as f64 * slope).round() as isize).collect();
        let delta = offsets[w - 1];
        scores.fill(f32::NAN);
        let mut sums = vec![BoxSum::default(); w + 1];
        for b in -delta.max(0)..h as isize - delta.min(0) {
            let at = |x: usize| {
                let y = (b + offsets[x]) as usize;
                (y < h).then_some(y)
            };
            for x in 0..w {
                sums[x + 1] = sums[x];
                if let Some(y) = at(x) {
                    let v = contrast[x * h + y];
                    if v.is_finite() {
                        sums[x + 1].sum += f64::from(v);
                        sums[x + 1].n += 1;
                    }
                }
            }
            for start in 0..=w - len {
                let x = start + len / 2;
                let Some(y) = at(x) else { continue };
                let i = if transpose { x * f.w + y } else { y * f.w + x };
                if f.good[i] == 0 {
                    continue;
                }
                let mut result = sums[start + len];
                result.add(sums[start], -1);
                if 4 * result.n >= 3 * len as i32 {
                    scores[i] = (result.sum / f64::from(result.n).sqrt()) as f32;
                }
            }
        }
    }

    fn search(&self) -> Result<(Vec<Best>, Vec<Value>), String> {
        let n = self.f.z.len();
        let mut best = vec![Best { score: f32::NAN, angle: 0. }; n];
        let mut scores = vec![f32::NAN; n];
        let mut filters = Vec::new();
        for transpose in [false, true] {
            let contrast = self.sections(transpose);
            for quarter in -4..=4 {
                if transpose && matches!(quarter, -4 | 4) {
                    continue;
                }
                let slope = f64::from(quarter) / 4.;
                self.oriented(transpose, slope, &contrast, &mut scores);
                let angle = slope.atan().to_degrees();
                let angle = if transpose { 90. - angle } else { angle }.rem_euclid(180.);
                let mut sample: Vec<_> = scores
                    .iter()
                    .step_by(n.div_ceil(65_536))
                    .filter(|v| v.is_finite())
                    .map(|v| f64::from(*v))
                    .collect();
                if sample.len() < 64 {
                    continue;
                }
                let (centre, spread) = robust(&mut sample);
                if !spread.is_finite() || spread <= 0. {
                    continue;
                }
                let scale = spread.max(1.);
                filters.push(json!({"angle_deg":angle,"sigma":spread,"applied_scale":scale,"centre":centre,"samples":sample.len()}));
                for (b, &z) in best.iter_mut().zip(&scores) {
                    let score = ((f64::from(z) - centre) / scale) as f32;
                    if score.is_finite() && (b.score.abs() < score.abs() || !b.score.is_finite()) {
                        *b = Best { score, angle: angle as f32 };
                    }
                }
            }
        }
        if filters.is_empty() {
            return Err("no stream direction has enough valid strips. Try a narrower --stream-width".into());
        }
        Ok((best, filters))
    }
}
pub(super) struct ResultMap {
    pub document: Value,
    pub scores: Vec<f32>,
    width: usize,
}

impl ResultMap {
    pub fn measure(f: &Field, z: &[f32], good: &[u8], sky: Option<&crabfits::Sky>) -> Result<Self, String> {
        let side = f.options.extra.stream_width.unwrap_or(5);
        let length = side * 7;
        let (w, h) = (f.w, f.h);
        if w.min(h) < length + 2 {
            return Err("stream strip is too long for this field. Reduce --stream-width".into());
        }
        let field = Normalized { w, h, z, good, threads: f.threads };
        let bank = Bank { strip: side, length, f: &field };
        let (best, filters) = bank.search()?;
        let threshold = f.options.threshold.max(5.25);
        let mut peaks = vec![];
        for (i, p) in best.iter().enumerate() {
            if !p.score.is_finite() || p.score.abs() < threshold {
                continue;
            }
            let (x, y) = (i % w, i / w);
            if (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|j| {
                (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|k| {
                    let idx = j * w + k;
                    let s = best[idx].score.abs();
                    s > p.score.abs() || (s == p.score.abs() && idx < i)
                })
            }) {
                continue;
            }
            peaks.push(i);
        }
        peaks.sort_unstable_by(|&a, &b| best[b].score.abs().total_cmp(&best[a].score.abs()).then(a.cmp(&b)));
        let mut used = vec![false; w * h];
        let mut rows = Vec::new();
        let mut pos = 0;
        let mut neg = 0;
        let mut truncated = false;
        for i in peaks {
            if used[i] {
                continue;
            }
            if rows.len() >= 10000 {
                truncated = true;
                break;
            }
            let (x, y) = (i % w, i / w);
            let p = best[i];
            let angle = f64::from(p.angle).to_radians();
            let (s, c) = angle.sin_cos();
            let step = c.abs().max(s.abs());
            let half = 0.5 * length as f64 / step;
            for j in y.saturating_sub(length)..=(y + length).min(h - 1) {
                for k in x.saturating_sub(length)..=(x + length).min(w - 1) {
                    let dx = k as f64 - x as f64;
                    let dy = j as f64 - y as f64;
                    if (dx * c + dy * s).abs() <= half && (dy * c - dx * s).abs() <= side as f64 {
                        used[j * w + k] = true;
                    }
                }
            }
            let (u, v) = ((x + 1) as f64, (y + 1) as f64);
            let sign = if p.score > 0. {
                pos += 1;
                "positive"
            } else {
                neg += 1;
                "negative"
            };
            let world = sky.and_then(|m| {
                let (a, b) = m.to_sky(u, v);
                crate::geo::Position::new(a, b).ok()
            });
            rows.push(json!({"id":rows.len()+1,"sign":sign,"x":x+1,"y":y+1,"sky":world,"score":p.score,
                "angle_ccw_from_x_deg":p.angle,"endpoints":[[u-half*c,v-half*s],[u+half*c,v+half*s]]}));
        }
        let document = json!({"width_px":side,"length_px":length,"filters":filters,
            "threshold":threshold,"positive":pos,"negative":neg,"segments":rows,"truncated":truncated,
            "limit":"Oriented contrasts, not identified stellar streams. Check the original frames. Dust, trails, ghosts, detector features and adjacent bright flanks can create either sign."});
        Ok(Self { document, width: side, scores: best.into_iter().map(|b| b.score).collect() })
    }
    pub fn save(&self, path: &Path, map: &Map) -> Result<(), String> {
        let mut cards = vec![int("STRIPW", self.width as i64, "strip width in pixels")];
        cards.extend(history("Largest absolute oriented contrast, retaining its sign. NaN outside the tested footprint. Not a probability."));
        map.write(path, &[Plane { name: "STREAM", product: "RIDGE", unit: "score", data: &self.scores }], &cards)
    }
}
