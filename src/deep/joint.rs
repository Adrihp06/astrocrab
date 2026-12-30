//! Accumulate eligible exposures on a single sky grid. Keep disjoint
//! interleaved halves so one interloper cannot count as a repeated detection.
use super::{
    Options,
    regions::Region,
    survey::{Field, Map, Plane},
};
use crate::{
    compare::{
        fitsout::{float, history, int, text},
        par,
    },
    detect,
    imaging::stack::{self, Transform},
    observations::{self, Inputs},
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) struct Joint {
    pub document: Value,
    pub count: Vec<f32>,
    halves: [Vec<f32>; 2],
    filter: String,
    unit: String,
    n: usize,
}
#[derive(Clone, Copy, Default)]
struct Sum {
    light: [f64; 2],
    weight: [f64; 2],
    n: u32,
}

fn read(path: &str, part: Option<usize>, plane: usize, n: usize, spare: Vec<f32>) -> Result<detect::Image, String> {
    let file = crabfits::open(path).map_err(|e| format!("{path}: {e}"))?;
    let img = detect::read_plane(file, part, plane, n, spare)?;
    crate::fits::require_science(&img.header, path)?;
    Ok(img)
}

pub(super) fn load(o: &Options, threads: usize, verbose: bool) -> Result<(detect::Image, Option<Joint>), String> {
    let extra = &o.extra;
    if !extra.joint(o) {
        return Ok((read(&o.image, o.part, o.plane, threads, vec![])?, None));
    }
    let inputs = Inputs {
        files: std::iter::once(o.image.clone()).chain(extra.add.iter().cloned()).collect(),
        part: o.part,
        plane: o.plane,
        threads: Some(threads as u16),
    };
    let series = observations::read_series(&inputs, 5., verbose, |_, _| ())?;
    let time_order = series.dated();
    if time_order.len() < 2 {
        let reasons =
            series.provenance.iter().flat_map(|p| &p.excluded).take(4).cloned().collect::<Vec<_>>().join(", ");
        return Err(format!(
            "need at least two independent exposures with WCS, UTC and duration. {} eligible. {reasons}",
            time_order.len()
        ));
    }
    // The first eligible INPUT sets the grid even if the files have not been
    // sorted in time. Only the assignment to disjoint groups is by date.
    let first = *time_order.iter().min().unwrap();
    let reference = &series.frames[first];
    let mut image = read(&reference.file, Some(reference.image.part), o.plane, threads, vec![])?;
    let (w, h) = (image.width, image.height);
    if w.saturating_mul(h).saturating_mul(64) > 1_500_000_000 {
        return Err("joint image planes need more than 1.5 GB. Cut out the common field first".into());
    }
    let sizes = o.widths(w.min(h))?;
    let mesh = o.mesh_size.unwrap_or((2 * sizes.last().copied().unwrap_or(1)).max(64));
    let field = Field { w, h, mesh, threads, sizes: &sizes, options: o };
    let band = series.provenance[first]
        .filter
        .clone()
        .filter(|v| {
            !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "" | "none" | "null" | "unknown" | "n/a" | "n.a." | "undef" | "undefined" | "?"
            )
        })
        .ok_or("joint search requires a filter in every header")?;
    let unit = image.header.text("BUNIT").unwrap_or_default();
    if unit.is_empty() {
        image.notes.push("No BUNIT. Assuming matching linear counts in all exposures.".into());
    }
    let zp = image.units.zero.map(|z| z.0);
    let secs = |i: usize| series.frames[i].time.as_ref().and_then(|t| t.exposure_s).unwrap_or_default();
    let mut sums = vec![Sum::default(); w * h];
    let mut details = series.describe();
    let mut spare = vec![];
    let mut grid_order = vec![first];
    grid_order.extend(time_order.iter().copied().filter(|&i| i != first));
    for i in grid_order {
        let rank = time_order.iter().position(|&id| id == i).unwrap();
        let group = rank % 2;
        let f = &series.frames[i];
        let path = &f.file;
        if series.provenance[i].filter.as_ref() != Some(&band) {
            return Err(format!("{path}: missing or different filter. Joint search requires one known band"));
        }
        let mut more;
        let im = if i == first {
            &mut image
        } else {
            more = read(path, Some(f.image.part), o.plane, threads, std::mem::take(&mut spare))?;
            &mut more
        };
        if f.sha256 != crate::identify::sha256(path)? {
            return Err(format!("{path}: file changed after the provenance check"));
        }
        if (im.width, im.height) != (w, h) || im.header.text("BUNIT").unwrap_or_default() != unit {
            return Err(format!("{path}: mismatched dimensions or units"));
        }
        let gain = match (zp, im.units.zero.map(|z| z.0)) {
            (Some(a), Some(b)) if (a - b).abs() <= 5. => 10f64.powf((a - b) * 0.4),
            (None, None) if (secs(first) - secs(i)).abs() < 1e-6 => 1.,
            _ => {
                return Err(format!(
                    "{path}: need comparable zero points, or equal exposure lengths without zero points"
                ));
            }
        };
        let (transform, info) = if i == first {
            (Transform::Shift([0.; 2]), json!({"method":"reference"}))
        } else {
            stack::sky_registration(reference.image.sky(), f.image.sky(), w, h, threads, false)
                .map_err(|e| format!("{path}: {e}"))?
        };
        let saturation_masked = im
            .units
            .saturation
            .map_or(0, |limit| super::background::remove_saturation(&mut im.pixels, w, h, limit, o.grow_mask));
        let (grid, solution) = field.fit(&im.pixels, o.sky_level)?;
        let mut noise: Vec<_> =
            grid.nodes.iter().filter(|s| s.samples > 0).map(|s| f64::from(s.noise) * gain).collect();
        let sigma = crate::aperture::median(&mut noise);
        let weight = 1. / sigma.powi(2);
        if !weight.is_finite() || weight <= 0. {
            return Err(format!("{path}: unusable sky scatter"));
        }
        par::rows(threads, w, &mut im.pixels, |y, row| {
            for (x, p) in row.iter_mut().enumerate() {
                *p -= grid.value(x, y, w, h).0;
            }
        });
        par::rows(threads, w, &mut sums, |y, row| {
            for (x, a) in row.iter_mut().enumerate() {
                let v = transform.sample(&im.pixels, w, h, x, y);
                if v.is_finite() {
                    a.light[group] += gain * f64::from(v) * weight;
                    a.weight[group] += weight;
                    a.n += 1;
                }
            }
        });
        details[i]["joint"] = json!({"group":group+1,"registration":info,"gain":gain,"sigma":sigma,"sky":solution,"saturation_masked":saturation_masked});
        if i != first {
            spare = std::mem::take(&mut im.pixels);
        }
    }
    drop(spare);
    let supported = sums.iter().filter(|s| s.weight[0] > 0. && s.weight[1] > 0.).count();
    if supported < 256 {
        return Err("fewer than 256 common pixels between the two independent groups".into());
    }
    let mut halves = [Vec::with_capacity(w * h), Vec::with_capacity(w * h)];
    let mut count = Vec::with_capacity(w * h);
    for (p, s) in image.pixels.iter_mut().zip(sums) {
        count.push(s.n as f32);
        *p = if s.weight[0] > 0. && s.weight[1] > 0. {
            ((s.light[0] + s.light[1]) / (s.weight[0] + s.weight[1])) as f32
        } else {
            f32::NAN
        };
        for (g, array) in halves.iter_mut().enumerate() {
            array.push(if s.weight[g] > 0. { (s.light[g] / s.weight[g]) as f32 } else { f32::NAN });
        }
    }
    image.units.saturation = None;
    let n = time_order.len();
    let skipped = series.frames.len() + series.skipped.len() - n;
    if skipped > 0 {
        image.notes.push(format!(
            "{} excluded. Check joint.frames and joint.skipped before interpreting support.",
            observations::count(skipped, "input")
        ));
    }
    image.notes.push("Registration trusts the input WCS. Verify it against stars first. Split groups share the selection footprint and may share sky or instrument artifacts.".into());
    let document = json!({"frames":details,"skipped":series.skipped,"used":n,"excluded":skipped,
        "reference":first+1,"groups":[n.div_ceil(2),n/2],"supported_pixels":supported,
        "weight":"inverse median sky variance per frame after flux scaling",
        "support_basis":"Separate searches on disjoint groups before stellar subtraction. Flux sums use each group sky over the joint footprint. The two groups may share systematic errors."});
    Ok((image, Some(Joint { document, count, halves, filter: band, unit, n })))
}

impl Joint {
    pub fn save(&self, path: &Path, map: &Map, p: &[f32], zero: Option<f64>) -> Result<(), String> {
        let mut keys =
            vec![int("NCOMBINE", self.n as i64, "independent input exposures"), text("FILTER", &self.filter, "")];
        if let Some(z) = zero {
            keys.push(float("MAGZP", z, "for integrated pixel sums"));
        }
        keys.extend(history("Sky-subtracted coadd before final external masks and halo fitting. Split planes contain alternating UTC-ordered exposures."));
        for row in self.document["frames"].as_array().into_iter().flatten() {
            if let Some(g) = row["joint"]["group"].as_u64()
                && let Some(s) = row["sha256"].as_str()
            {
                keys.extend(history(&format!("Group {g} input SHA256 {s}")));
            }
        }
        map.write(
            path,
            &[
                Plane { name: "COADD", product: "COADD", unit: &self.unit, data: p },
                Plane { name: "NEXP", product: "COVERAGE", unit: "count", data: &self.count },
                Plane { name: "GROUP1", product: "SPLIT", unit: &self.unit, data: &self.halves[0] },
                Plane { name: "GROUP2", product: "SPLIT", unit: &self.unit, data: &self.halves[1] },
            ],
            &keys,
        )
    }
    pub fn measure(&mut self, regions: &mut [Region], field: &Field, pixels: &[f32]) {
        let w = field.w;
        let mut maps = Vec::new();
        let mut diagnostics = Vec::new();
        for group in &self.halves {
            match split(group, field, pixels) {
                Ok((maps_for_group, summary)) => {
                    maps.push(Some(maps_for_group));
                    diagnostics.push(summary);
                }
                Err(reason) => {
                    maps.push(None);
                    diagnostics.push(json!({"unavailable":reason}));
                }
            }
        }
        let mut rows = Vec::new();
        for r in regions {
            let mut flux = [Some(0.); 2];
            let mut n = 0usize;
            let mut support = usize::MAX;
            let mut hits = [0usize; 2];
            let sign = if r.sign == "positive" { 1 } else { 2 };
            for &[y, x, x2] in &r.runs {
                for i in (y - 1) * w + x - 1..(y - 1) * w + x2 {
                    let [a, b] = [self.halves[0][i], self.halves[1][i]];
                    if a.is_finite() && b.is_finite() {
                        n += 1;
                        support = support.min(self.count[i] as usize);
                    }
                    for g in 0..2 {
                        if let Some(s) = &maps[g] {
                            hits[g] += usize::from(s.labels[i] == sign);
                            let sky = s.grid.value(i % w, i / w, w, field.h).0;
                            let measured = f64::from(self.halves[g][i]) - f64::from(sky);
                            flux[g] = flux[g].filter(|_| measured.is_finite()).map(|sum| sum + measured);
                        } else {
                            flux[g] = None;
                        }
                    }
                }
            }
            let agree = (n == r.area_px && n > 0 && flux.iter().all(Option::is_some))
                .then(|| flux.iter().flatten().all(|&v| if sign == 1 { v > 0. } else { v < 0. }));
            let peak = (r.peak_xy[1] - 1) * w + r.peak_xy[0] - 1;
            let found = maps
                .iter()
                .map(|m| m.as_ref().and_then(|s| (s.labels[peak] != 255).then_some(s.labels[peak] == sign)))
                .collect::<Vec<_>>();
            let status = if r.flags.contains(&"halo_subtracted") {
                "halo_model_required"
            } else if found.iter().any(Option::is_none) {
                "unavailable"
            } else if agree == Some(true) && found.iter().all(|&x| x == Some(true)) {
                "detected_in_both"
            } else {
                "not_repeated"
            };
            if status != "detected_in_both" {
                r.flags.push("check_split_groups");
            }
            rows.push(json!({"region_id":r.id,"pixels":n,"min_exposures":(n>0).then_some(support),
                "group_flux":flux,"same_sign":agree,"same_sign_overlap_px":hits,"peak_in_group_footprint":found,"split_test":status}));
        }
        self.document["group_searches"] = json!(diagnostics);
        self.document["regions"] = json!(rows);
    }
}

// Independently repeat the search on each split before looking at the
// combined peak positions. Counting compatible flux signs alone is biased
// by selecting the footprint from a sum which contains both images.
struct Split {
    labels: Vec<u8>,
    grid: super::background::Grid,
}
fn split(group: &[f32], f: &Field, common: &[f32]) -> Result<(Split, Value), String> {
    use super::{background, regions::Search, scales};
    let (w, h, o) = (f.w, f.h, f.options);
    let p = group.iter().zip(common).map(|(&v, &b)| if b.is_finite() { v } else { f32::NAN }).collect::<Vec<_>>();
    let fixed = o.sky_level.map(|_| 0.);
    let (grid, _) = f.fit(&p, fixed)?;
    let mut z = grid.standardize(&p, w, h, f.threads);
    let good = background::mask(&mut z, w, h, o.clip, o.grow_mask, &[]);
    let (peaks, filters) =
        scales::Field { w, h, z: &z, good: &good, threads: f.threads }.filter(f.sizes, fixed.is_some())?;
    if filters.len() != f.sizes.len() {
        return Err("only partial filter coverage".into());
    }
    drop(z);
    drop(good);
    let (map, regions) = Search {
        w,
        h,
        pixels: &p,
        peaks: &peaks,
        grid: &grid,
        sky: None,
        zero: None,
        threshold: o.threshold,
        min_area: o.min_area,
        grow: o.grow,
        include_runs: false,
        grow_to: o.grow_to,
        conservative: o.conservative,
    }
    .run();
    let positive = regions.iter().filter(|r| r.sign == "positive").count();
    let summary = json!({"positive":positive,"negative":regions.len()-positive,"filters":filters,"background":&grid});
    Ok((Split { labels: map, grid }, summary))
}
