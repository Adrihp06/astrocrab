//! Signed, eight-connected footprints above threshold. Measure the raw
//! sky-subtracted sum on each footprint once, including negative pixels.
use super::{background::Grid, scales::Peak};
use crate::geo::Position;
use crabfits::Sky;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Region {
    pub id: usize,
    pub sign: &'static str,
    pub x: f64,
    pub y: f64,
    pub sky: Option<Position>,
    pub bounds_xyxy: [usize; 4],
    pub peak_xy: [usize; 2],
    pub score: f32,
    pub scale_px: u16,
    pub area_px: usize,
    pub core_px: usize,
    pub cores: usize,
    /// Inclusive FITS rows as [y, first_x, last_x].
    pub runs: Vec<[usize; 3]>,
    pub area_arcsec2: Option<f64>,
    pub flux: f64,
    pub mean_per_pixel: f64,
    pub mag_per_arcsec2: Option<f64>,
    pub major_rms_px: f64,
    pub minor_rms_px: f64,
    pub angle_ccw_from_x_deg: Option<f64>,
    pub flags: Vec<&'static str>,
}

fn coord(s: &Sky, x: f64, y: f64) -> Option<Position> {
    let (a, d) = s.to_sky(x, y);
    Position::new(a, d).ok()
}

/// Jacobian area, retaining rotation and shear of the celestial axes.
pub fn area(s: &Sky, x: f64, y: f64) -> Option<f64> {
    let a = coord(s, x, y)?;
    let b = coord(s, x + 1., y)?;
    let c = coord(s, x, y + 1.)?;
    let value = a.separation(&b) * a.separation(&c) * (a.direction(&b) - a.direction(&c)).to_radians().sin().abs();
    (value.is_finite() && value > 0.).then_some(value)
}

pub struct Search<'a> {
    pub w: usize,
    pub h: usize,
    pub pixels: &'a [f32],
    pub peaks: &'a [Peak],
    pub grid: &'a Grid,
    pub sky: Option<&'a Sky>,
    pub zero: Option<f64>,
    pub threshold: f32,
    pub min_area: usize,
    pub grow: usize,
    pub include_runs: bool,
    pub grow_to: f32,
    pub conservative: bool,
}

impl Search<'_> {
    fn expand(&self, mask: &mut [u8]) -> Vec<usize> {
        let mut origins = Vec::new();
        if self.grow == 0 || self.grow_to >= self.threshold {
            return origins;
        }
        let (w, h) = (self.w, self.h);
        let mut seeds = Vec::new();
        // Keep only connected high-score cores of the requested size.
        // Weak pixels can extend a footprint but cannot initiate it.
        for start in 0..mask.len() {
            let label = mask[start];
            if !matches!(label, 3 | 4) {
                continue;
            }
            let first = seeds.len();
            seeds.push(start);
            mask[start] = label + 2;
            let mut k = first;
            while k < seeds.len() {
                let at = seeds[k];
                k += 1;
                let (x, y) = (at % w, at / w);
                for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let p = j * w + i;
                        if mask[p] == label {
                            mask[p] = label + 2;
                            seeds.push(p)
                        }
                    }
                }
            }
            if seeds.len() - first < self.min_area {
                for at in seeds.drain(first..) {
                    mask[at] = 0
                }
            } else {
                // The scan is in index order. Keep one position for each retained seed.
                origins.push(start);
                // One marginal core should not spread across a large connected
                // noise fluctuation. Preserve the sign in the low bit (5/7
                // positive, 6/8 negative). Carry the growth rule with the front.
                if self.conservative && seeds[first..].iter().all(|&p| self.peaks[p].score.abs() < self.threshold + 1.)
                {
                    for &p in &seeds[first..] {
                        mask[p] += 2;
                    }
                }
            }
        }
        let mut cursor = 0;
        for step in 0..self.grow {
            let end = seeds.len();
            if cursor == end {
                break;
            }
            while cursor < end {
                let at = seeds[cursor];
                cursor += 1;
                let label = mask[at];
                let marginal = label > 6;
                if marginal && step >= 4 {
                    continue;
                }
                let cutoff = if marginal { self.grow_to.max(2.5) } else { self.grow_to };
                let sign = if label % 2 == 1 { 1. } else { -1. };
                let (x, y) = (at % w, at / w);
                for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let p = j * w + i;
                        if mask[p] == 0 && sign * self.peaks[p].score >= cutoff {
                            mask[p] = label;
                            seeds.push(p)
                        }
                    }
                }
            }
        }
        for at in seeds {
            mask[at] -= if mask[at] > 6 { 4 } else { 2 }
        }
        origins
    }
    pub fn run(&self) -> (Vec<u8>, Vec<Region>) {
        let w = self.w;
        let h = self.h;
        // Working labels 3/4 are either promoted to 1/2 or removed after
        // measuring the footprint. A missing centre stays 255 throughout.
        let mut mask: Vec<u8> = self
            .peaks
            .iter()
            .map(|p| {
                if p.size == 0 {
                    255
                } else if p.score >= self.threshold {
                    3
                } else if p.score <= -self.threshold {
                    4
                } else {
                    0
                }
            })
            .collect();
        let origins = self.expand(&mut mask);
        let mut group = Vec::new();
        let mut output = Vec::new();
        for start in 0..mask.len() {
            let label = mask[start];
            if !matches!(label, 3 | 4) {
                continue;
            }
            group.clear();
            group.push(start);
            let mut cursor = 0;
            let mut peak_at = start;
            let mut near_mask = false;
            mask[start] = label - 2;
            while cursor < group.len() {
                let at = group[cursor];
                cursor += 1;
                if self.peaks[at].score.abs() > self.peaks[peak_at].score.abs() {
                    peak_at = at
                }
                let (x, y) = (at % w, at / w);
                for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let p = j * w + i;
                        if mask[p] == label {
                            mask[p] = label - 2;
                            group.push(p)
                        } else if mask[p] == 255 {
                            near_mask = true
                        }
                    }
                }
            }
            if group.len() < self.min_area {
                for &at in &group {
                    mask[at] = 0
                }
                continue;
            }
            let peak = self.peaks[peak_at];
            let mut bounds = [w, h, 1, 1];
            let (mut sx, mut sy, mut flux) = (0., 0., 0.);
            let mut extrapolated = false;
            let mut runs = Vec::new();
            for &at in &group {
                let (i, j) = (at % w, at / w);
                if self.include_runs && (i == 0 || mask[at - 1] != label - 2) {
                    let mut end = i + 1;
                    while end < w && mask[j * w + end] == label - 2 {
                        end += 1;
                    }
                    runs.push([j + 1, i + 1, end]);
                }
                bounds[0] = bounds[0].min(i + 1);
                bounds[1] = bounds[1].min(j + 1);
                bounds[2] = bounds[2].max(i + 1);
                bounds[3] = bounds[3].max(j + 1);
                sx += i as f64 + 1.;
                sy += j as f64 + 1.;
                flux += self.pixels[at] as f64 - self.grid.value(i, j, w, h).0 as f64;
                let node = (j * self.grid.rows / h) * self.grid.columns + (i * self.grid.columns / w);
                extrapolated |= self.grid.nodes[node].samples == 0;
            }
            runs.sort_unstable();
            let count = group.len() as f64;
            let (x, y) = (sx / count, sy / count);
            let (mut xx, mut xy, mut yy) = (0., 0., 0.);
            for &at in &group {
                let (a, b) = ((at % w) as f64 + 1. - x, (at / w) as f64 + 1. - y);
                xx += a * a;
                xy += a * b;
                yy += b * b;
            }
            let diff = (xx - yy).hypot(2. * xy);
            let (major, minor) =
                (((xx + yy + diff) / (2. * count)).sqrt(), ((xx + yy - diff).max(0.) / (2. * count)).sqrt());
            let angle = (diff > 1e-10).then(|| (0.5 * (2. * xy).atan2(xx - yy).to_degrees()).rem_euclid(180.));
            let sky = self.sky.and_then(|s| coord(s, x, y));
            let area_arcsec2 = self.sky.and_then(|s| area(s, x, y)).map(|a| a * count);
            let cores = if origins.is_empty() {
                1
            } else {
                group
                    .iter()
                    .filter(|&&i| self.peaks[i].score.abs() >= self.threshold && origins.binary_search(&i).is_ok())
                    .count()
            };
            let mut flags = Vec::new();
            if cores > 1 {
                flags.push("joined_cores")
            }
            let rim = (peak.size / 2) as usize;
            if bounds[0] <= rim + 1 || bounds[1] <= rim + 1 || w - bounds[2] <= rim || h - bounds[3] <= rim {
                flags.push("edge")
            }
            if near_mask {
                flags.push("near_mask")
            }
            if extrapolated {
                flags.push("sky_extrapolated")
            }
            if (peak.score > 0.) != (flux > 0.) || flux == 0. {
                flags.push("check_flux_sign")
            }
            if major < 2. {
                flags.push("compact")
            }
            if sky.is_none() {
                flags.push("pixel_only")
            }
            // The score is a smoothed statistic. It is not a calibrated
            // probability or an error on the integrated flux.
            let mag_per_arcsec2 = self
                .zero
                .zip(area_arcsec2)
                .filter(|_| flux > 0. && peak.score > 0.)
                .map(|(z, a)| z - 2.5 * (flux / a).log10());
            output.push(Region {
                id: 0,
                sign: if peak.score > 0. { "positive" } else { "negative" },
                x,
                y,
                sky,
                bounds_xyxy: bounds,
                peak_xy: [peak_at % w + 1, peak_at / w + 1],
                score: peak.score,
                scale_px: peak.size,
                area_px: group.len(),
                cores,
                runs,
                core_px: group.iter().filter(|&&i| self.peaks[i].score.abs() >= self.threshold).count(),
                area_arcsec2,
                flux,
                mean_per_pixel: flux / count,
                mag_per_arcsec2,
                major_rms_px: major,
                minor_rms_px: minor,
                angle_ccw_from_x_deg: angle,
                flags,
            });
        }
        output.sort_by(|a, b| b.score.abs().total_cmp(&a.score.abs()).then(a.peak_xy.cmp(&b.peak_xy)));
        for (i, p) in output.iter_mut().enumerate() {
            p.id = i + 1
        }
        (mask, output)
    }
}

#[cfg(test)]
mod tests {
    use super::super::background::Node;
    use super::*;

    #[test]
    fn growth_marks_joined_islands_and_leaves_isolated_weak_peaks_out() {
        let grid = Grid {
            columns: 1,
            rows: 1,
            cell_width_px: 25.,
            cell_height_px: 5.,
            fallback_cells: 0,
            nodes: vec![Node { sky: 0., noise: 1., samples: 125 }],
        };
        let mut peaks = vec![Peak { size: 3, score: 0. }; 125];
        for i in 2..=22 {
            peaks[50 + i].score = match i {
                2..=4 | 12..=14 | 22 => 6.,
                18 => 0.,
                _ => 2.,
            };
        }
        let mut search = Search {
            w: 25,
            h: 5,
            pixels: &[1.; 125],
            peaks: &peaks,
            grid: &grid,
            sky: None,
            zero: None,
            threshold: 4.,
            min_area: 3,
            grow: 2,
            include_runs: true,
            grow_to: 2.,
            conservative: false,
        };
        let (map, regions) = search.run();
        assert_eq!(regions.len(), 2);
        assert!(regions.iter().all(|r| r.cores == 1 && !r.flags.contains(&"joined_cores")));
        assert_eq!(map[50 + 8], 0);
        search.grow = 16;
        let (map, regions) = search.run();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].cores, 2);
        assert!(regions[0].flags.contains(&"joined_cores"));
        assert_eq!(map[50 + 8], 1);
        assert_eq!(map[50 + 22], 0);
        assert_eq!(regions[0].core_px, 6);
        assert_eq!(regions[0].runs, vec![[3, 3, 18]]);
        for size in [0, 1] {
            search.grow = size;
            assert_eq!(search.run().1.len(), 2);
        }
    }
    #[test]
    fn conservative_growth_only_caps_marginal_cores_of_either_sign() {
        let grid = Grid {
            columns: 1,
            rows: 1,
            cell_width_px: 25.,
            cell_height_px: 5.,
            fallback_cells: 0,
            nodes: vec![Node { sky: 0., noise: 1., samples: 125 }],
        };
        for sign in [1., -1.] {
            for (height, expected) in [(4.6, 7), (5.5, 12)] {
                let mut peaks = vec![Peak { size: 3, score: 0. }; 125];
                for p in &mut peaks[52..=63] {
                    p.score = 3. * sign;
                }
                for p in &mut peaks[52..=54] {
                    p.score = height * sign;
                }
                let mut search = Search {
                    w: 25,
                    h: 5,
                    pixels: &[1.; 125],
                    peaks: &peaks,
                    grid: &grid,
                    sky: None,
                    zero: None,
                    threshold: 4.5,
                    min_area: 3,
                    grow: 16,
                    include_runs: true,
                    grow_to: 2.,
                    conservative: true,
                };
                let (_, r) = search.run();
                assert_eq!(r.len(), 1);
                assert_eq!(r[0].area_px, expected);
                assert_eq!(r[0].sign, if sign > 0. { "positive" } else { "negative" });
                search.conservative = false;
                assert_eq!(search.run().1[0].area_px, 12);
                search.conservative = true;
                search.grow = 0;
                assert_eq!(search.run().1[0].area_px, 3);
            }
        }
    }
}
