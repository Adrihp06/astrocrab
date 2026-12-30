//! Compact-source checks on each original exposure. Resampling and stretch
//! are for the finder charts only. A nearby peak is not an identification.
use super::evidence::{Geometry, Grade};
use super::{Stats, Stretch, layers::Plane};
use super::{
    depth::{self, Reading},
    photometry::{Calibration, Epoch, Primary},
};
use crate::{detect, fits::Image, geo::Position};
use serde::Serialize;
use serde_json::Value;

pub(super) const SIDE: usize = 27;
const RADIUS: f64 = 2.;
const MAX_STAMPS: usize = 2048;

pub(super) struct Targets {
    pub primary: Primary,
    positions: Vec<Option<(f64, f64)>>,
    stamps: Vec<usize>,
    fingerprint: String,
    date: Option<String>,
}

pub(super) fn fingerprint(pixels: &[f32]) -> String {
    use aws_lc_rs::digest::{Context, SHA256};
    let mut sha = Context::new(&SHA256);
    let mut buf = [0u8; 16384];
    for block in pixels.chunks(buf.len() / 4) {
        for (p, dst) in block.iter().zip(buf.as_chunks_mut::<4>().0.iter_mut()) {
            let v = if p.is_nan() {
                f32::NAN
            } else if *p == 0. {
                0.
            } else {
                *p
            };
            dst.copy_from_slice(&v.to_le_bytes());
        }
        sha.update(&buf[..4 * block.len()]);
    }
    crate::annotate::draw::base64(sha.finish().as_ref())
}

pub(super) fn date(im: &Image) -> Option<String> {
    im.date.map(|v| v.to_rfc3339()).or_else(|| im.header.text("DATE_OBS"))
}

impl Targets {
    pub fn new(data: &Value, pixels: &[f32], im: &Image) -> Self {
        let marks = data["marks"].as_array().map_or(&[][..], Vec::as_slice);
        let positions: Vec<_> = marks
            .iter()
            .map(|m| {
                if !m["measured"].is_object() {
                    return None;
                }
                let p = &m["position"];
                Some((p["x"].as_f64()?, p["y"].as_f64()?))
            })
            .collect();
        let mut stamps: Vec<_> = positions.iter().enumerate().filter_map(|(i, p)| p.map(|_| i)).collect();
        stamps.sort_by_key(|&i| marks[i]["field_status"] != "unmatched");
        stamps.truncate(MAX_STAMPS);
        let fingerprint = fingerprint(pixels);
        let primary = Primary::new(data, im, pixels, &positions, &fingerprint);
        Self { primary, positions, stamps, fingerprint, date: date(im) }
    }
}

#[derive(Serialize, Clone, Debug)]
pub(super) struct Check {
    pub photometry: Option<Reading>,
    pub state: &'static str,
    pub snr: Option<f64>,
    pub offset_px: Option<f64>,
    pub offset_arcsec: Option<f64>,
    pub candidates: usize,
    pub flags: Vec<&'static str>,
}

impl Check {
    fn status(state: &'static str) -> Self {
        Self {
            photometry: None,
            state,
            snr: None,
            offset_px: None,
            offset_arcsec: None,
            candidates: 0,
            flags: Vec::new(),
        }
    }
    #[cfg(feature = "desktop")]
    pub fn line(&self) -> String {
        let mut text = self.state.to_owned();
        if let (Some(sn), Some(d)) = (self.snr, self.offset_arcsec) {
            text += &format!(" · S/N {sn:.1} · {d:.2}″");
        }
        if self.candidates > 1 {
            text += &format!(" ({})", self.candidates);
        }
        if !self.flags.is_empty() {
            text += &format!(" · {}", self.flags.join(", "))
        }
        text
    }
}

pub(super) struct Review {
    pub geometry: Geometry,
    pub grades: Vec<Option<Grade>>,
    pub calibration: Calibration,
    pub epoch: Option<std::sync::Arc<Epoch>>,
    pub epoch_warning: Option<&'static str>,
    pub rows: Vec<Option<Check>>,
    pub fingerprint: String,
    pub relation: &'static str,
    pub stamps: std::collections::BTreeMap<usize, Vec<u8>>,
    pub why: Option<String>,
}

impl Review {
    pub fn charts(&mut self, targets: &Targets, pixels: &[f32], w: usize, stats: &Stats) {
        let map = stats.mapping(Stretch::Auto, None, super::scale::CONTRAST);
        for &i in &targets.stamps {
            let Some((x, y)) = targets.positions[i] else { continue };
            let mut stamp = Vec::with_capacity(SIDE * SIDE);
            for row in (0..SIDE).rev() {
                let j = y.round() as isize - 1 + row as isize - (SIDE / 2) as isize;
                for col in 0..SIDE {
                    let k = x.round() as isize - 1 + col as isize - (SIDE / 2) as isize;
                    let level = if j >= 0 && k >= 0 && k < w as isize {
                        pixels.get(j as usize * w + k as usize).and_then(|v| map.grey(*v))
                    } else {
                        None
                    };
                    // Zero denotes a gap. Valid levels occupy 1..255.
                    stamp.push(level.map_or(0, |v| v.max(1)));
                }
            }
            self.stamps.insert(i, stamp);
        }
    }

    pub fn page(&self) -> Value {
        let grades: Vec<_> = self.grades.iter().map(|g| g.map(|g| g.effective(self.relation))).collect();
        let mut charts = serde_json::Map::new();
        for (i, p) in &self.stamps {
            charts.insert(i.to_string(), Value::String(crate::annotate::draw::base64(p)));
        }
        serde_json::json!({"grades":grades,"geometry":self.geometry,"calibration":self.calibration,"epoch_warning":self.epoch_warning,"rows":self.rows,"charts":charts,"side":SIDE,"relation":self.relation,
            "reason":self.why,"radius_px":RADIUS})
    }
}

pub(super) struct Metadata {
    pub calibration: Calibration,
    pub epoch: Option<Epoch>,
    pub gain: Option<f64>,
    pub saturation: Option<f32>,
    pub date: Option<String>,
    pub skip: Option<String>,
}

pub(super) fn measure(a: &Image, targets: &Targets, p: &mut Plane, meta: Metadata, threads: usize) -> Review {
    let fingerprint = fingerprint(&p.pixels);
    let same = targets.fingerprint == fingerprint;
    let relation = if same {
        "Same pixels as A"
    } else if meta.date.is_some() && meta.date == targets.date {
        "Same time as A"
    } else if meta.date.is_none() || targets.date.is_none() {
        "Epoch not verified"
    } else {
        "Different timestamps"
    };
    let epoch_warning = match &meta.epoch {
        None => Some("Survey epoch unverified"),
        Some(other) => targets.primary.epoch.problem(other),
    };
    let found = match meta.skip {
        Some(why) => Err(why),
        None => detect::detect_preserving(
            &mut detect::Frame {
                width: p.w,
                height: p.h,
                pixels: &mut p.pixels,
                gain: meta.gain,
                saturation: meta.saturation,
            },
            &detect::Settings { threshold: 5., pixels: 3, fwhm: None, threads: threads.clamp(1, 32) },
        ),
    };
    let mut ys: Vec<_> = found.as_ref().map(|f| f.sources.iter().enumerate().collect()).unwrap_or_default();
    ys.sort_unstable_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let mut assigned = vec![0usize; ys.len()];
    let mut unique = Vec::new();
    let mut rows: Vec<_> = targets
        .positions
        .iter()
        .enumerate()
        .map(|(i, pos)| {
            let (x, y) = (*pos)?;
            let (ra, dec) = a.sky().to_sky(x, y);
            let Some((u, v)) = p.sky.to_pixel(ra, dec) else { return Some(Check::status("No coverage")) };
            if !super::layers::sample(p, u, v).is_finite() {
                return Some(Check::status("No coverage"));
            }
            let (r, d) = p.sky.to_sky(u, v);
            if !a.sky().to_pixel(r, d).is_some_and(|(bx, by)| (bx - x).hypot(by - y) <= 0.01) {
                return Some(Check::status("Uncertain WCS"));
            }
            let Ok(f) = &found else { return Some(Check::status("Not assessed")) };
            let m = &f.left_out;
            let (col, row) = (u.round() as usize, v.round() as usize);
            if col <= m.first_columns + 2
                || row <= m.first_rows + 2
                || col + m.last_columns + 2 > p.w
                || row + m.last_rows + 2 > p.h
            {
                return Some(Check::status("Edge"));
            }
            for j in row - 2..=row + 2 {
                for k in col - 2..=col + 2 {
                    let v = p.pixels[(j - 1) * p.w + k - 1];
                    if !v.is_finite() || Some(v) == f.padding {
                        return Some(Check::status("Incomplete pixels"));
                    }
                    if meta.saturation.is_some_and(|s| v >= s) {
                        return Some(Check::status("Saturated"));
                    }
                }
            }
            let lo = ys.partition_point(|(_, s)| s.y < v - RADIUS);
            let mut n = 0;
            let mut hit = None;
            for &(k, s) in &ys[lo..] {
                if s.y > v + RADIUS {
                    break;
                }
                if (s.x - u).hypot(s.y - v) <= RADIUS {
                    assigned[k] += 1;
                    hit = Some((k, s));
                    n += 1;
                }
            }
            let Some((k, s)) = hit else { return Some(Check::status("No detection")) };
            if n > 1 {
                return Some(Check { candidates: n, ..Check::status("Ambiguous") });
            }
            unique.push((i, k));
            let (ra2, dec2) = p.sky.to_sky(s.x, s.y);
            let sep = Position { ra, dec }.separation(&Position { ra: ra2, dec: dec2 });
            let flags: Vec<_> = s.flags.words().collect();
            Some(Check {
                photometry: None,
                state: if flags.is_empty() { "Nearby detection" } else { "Flagged" },
                snr: Some(s.snr),
                offset_px: Some((s.x - u).hypot(s.y - v)),
                offset_arcsec: Some(sep),
                candidates: n,
                flags,
            })
        })
        .collect();
    for (i, k) in unique {
        if assigned[k] > 1
            && let Some(row) = &mut rows[i]
        {
            row.state = "Shared detection";
        }
    }
    let calibration = meta.calibration;
    if let Ok(f) = &found {
        let raster = calibration.raster(&p.pixels, p.w, p.h);
        for (i, row) in rows.iter_mut().enumerate() {
            let Some(row) = row else { continue };
            if !matches!(row.state, "Nearby detection" | "No detection" | "Flagged" | "Shared detection" | "Ambiguous")
            {
                continue;
            }
            let Some((x, y)) = targets.positions[i] else { continue };
            let (ra, dec) = a.sky().to_sky(x, y);
            let Some((u, v)) = p.sky.to_pixel(ra, dec) else { continue };
            let arcsec = 3. * a.sky().arcsec_per_pixel(x, y);
            let scale = p.sky.arcsec_per_pixel(u, v);
            let r = arcsec / scale;
            if !(1.0..=12.0).contains(&r) {
                row.flags.push("aperture_scale_unsupported");
                continue;
            }
            let m = &f.left_out;
            let edge = (u - m.first_columns as f64)
                .min(v - m.first_rows as f64)
                .min((p.w - m.last_columns) as f64 + 1. - u)
                .min((p.h - m.last_rows) as f64 + 1. - v)
                - 0.5;
            if edge < crate::aperture::annulus(r).1 {
                row.flags.push("sky_clipped");
                continue;
            }
            let mut value = depth::measure(raster, (u, v), scale, arcsec, (f.padding, *m), calibration.zero_point);
            // Reject a possible offset or neighbouring peak inside the
            // measurement/sky area, even if it missed the two-pixel match.
            let outer = crate::aperture::annulus(r).1;
            let lo = ys.partition_point(|(_, s)| s.y < v - outer);
            if let Some(reading) = &mut value
                && ys[lo..].iter().take_while(|(_, s)| s.y <= v + outer).any(|(_, s)| {
                    let d = (s.x - u).hypot(s.y - v);
                    d > RADIUS && d <= outer
                })
            {
                reading.invalidate("nearby_source");
            }
            if let Some(reading) = &mut value
                && !matches!(row.state, "Nearby detection" | "No detection")
            {
                reading.invalidate("uncertain_peak");
            }
            row.photometry = value;
        }
    }
    // Central matches alone cannot establish registration near a missing source.
    let mut support: Vec<_> = rows
        .iter()
        .zip(&targets.positions)
        .filter_map(|(r, p)| {
            let r = r.as_ref()?;
            (r.state == "Nearby detection" && r.offset_px.is_some_and(|v| v <= 1.) && r.flags.is_empty())
                .then_some((*p)?)
        })
        .collect();
    support.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let radius = a.width.min(a.height) * 0.2;
    for (row, pos) in rows.iter_mut().zip(&targets.positions) {
        if let (Some(row), Some((x, y))) = (row, pos)
            && row.state == "No detection"
        {
            let lo = support.partition_point(|p| p.1 < y - radius);
            let n = support[lo..]
                .iter()
                .take_while(|p| p.1 <= y + radius)
                .filter(|p| (p.0 - x).hypot(p.1 - y) <= radius)
                .take(3)
                .count();
            if n < 3 {
                row.flags.push("local_alignment_unverified");
            }
        }
    }
    let geometry = Geometry::new(&rows, found.as_ref().ok().filter(|f| f.stars >= 3).map(|f| f.fwhm));
    let grades = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.as_ref().map(|row| geometry.grade(&targets.primary, i, &calibration, epoch_warning, row)))
        .collect();
    Review {
        geometry,
        grades,
        calibration,
        epoch_warning,
        epoch: meta.epoch.map(std::sync::Arc::new),
        rows,
        fingerprint,
        relation,
        stamps: Default::default(),
        why: found.err(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copied_pixels_and_shared_peaks_cannot_be_independent_hits() {
        let path = "site/sky.fits";
        let im = crate::fits::open(path).unwrap();
        let data = detect::read_file(path, None, 1).unwrap();
        let mark = json!({"measured":{},"position":{"x":50.263,"y":34.660}});
        let targets = Targets::new(&json!({"marks":[mark,mark,{"position":{"x":1,"y":1}}]}), &data.pixels, &im);
        let b =
            crate::view::layers::load(&crate::view::layers::Source::File(path.into()), &im, 1, &targets, None).unwrap();
        assert_eq!(b.review.relation, "Same pixels as A");
        for row in &b.review.rows[..2] {
            assert_eq!(row.as_ref().unwrap().state, "Shared detection");
        }
        assert!(b.review.rows[2].is_none());
        assert_eq!(b.review.stamps.len(), 2);
    }
    #[test]
    fn missing_values_and_signed_zero_compare_by_physical_content() {
        assert_eq!(fingerprint(&[-0., f32::NAN]), fingerprint(&[0., -f32::NAN]));
        assert_ne!(fingerprint(&[1., 2.]), fingerprint(&[2., 1.]));
    }
}
