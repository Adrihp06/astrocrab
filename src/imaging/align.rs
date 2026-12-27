//! Translation registration in detector space. Large connected objects are
//! measured as a whole rather than matched by a bright pixel on their surface.
use crate::compare::par;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
struct Anchor {
    x: f64,
    y: f64,
    flux: f64,
    area: usize,
}

impl Anchor {
    fn offset(self, other: Self) -> [f64; 2] {
        [self.x - other.x, self.y - other.y]
    }
    fn compatible(self, other: Self) -> bool {
        (0.25..=4.).contains(&(self.flux / other.flux)) && (0.25..=4.).contains(&(self.area as f64 / other.area as f64))
    }
}

pub(super) struct Anchors(Vec<Anchor>);

/// Connected components above the sky, excluding isolated defects, trails
/// and edge-truncated objects. Positions use the FITS (one-based) convention.
pub(super) fn measure(p: &[f32], w: usize, h: usize) -> Anchors {
    let sample: Vec<_> =
        p.iter().step_by(p.len().div_ceil(65_536).max(1)).copied().filter(|v| v.is_finite()).map(f64::from).collect();
    let (sky, noise) = par::robust(&sample);
    let cut = sky + 5. * noise;
    let mut anchors = vec![];
    let mut pending = Vec::new();
    let mut seen = vec![false; p.len()];
    for (i, &v) in p.iter().enumerate() {
        if seen[i] || !v.is_finite() || f64::from(v) <= cut || !cut.is_finite() {
            continue;
        }
        pending.push(i);
        seen[i] = true;
        let (mut xmin, mut xmax, mut ymin, mut ymax) = (w, 0, h, 0);
        let (mut area, mut flux, mut peak, mut sx, mut sy) = (0usize, 0., 0f64, 0., 0.);
        while let Some(k) = pending.pop() {
            let (x, y) = (k % w, k / w);
            xmin = xmin.min(x);
            xmax = xmax.max(x);
            ymin = ymin.min(y);
            ymax = ymax.max(y);
            let weight = f64::from(p[k]) - sky;
            area += 1;
            flux += weight;
            peak = peak.max(weight);
            sx += weight * (x + 1) as f64;
            sy += weight * (y + 1) as f64;
            for row in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = row * w + col;
                    if !seen[j] && p[j].is_finite() && f64::from(p[j]) > cut {
                        seen[j] = true;
                        pending.push(j);
                    }
                }
            }
        }
        let (a, b) = (xmax + 1 - xmin, ymax + 1 - ymin);
        if area >= 5
            && a.min(b) >= 2
            && a.max(b) <= 3 * a.min(b)
            && peak < 0.7 * flux
            && xmin > 0
            && ymin > 0
            && xmax + 1 < w
            && ymax + 1 < h
        {
            anchors.push(Anchor { x: sx / flux, y: sy / flux, flux, area });
        }
    }
    anchors.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    anchors.truncate(128);
    Anchors(anchors)
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(super) struct Fit {
    pub method: &'static str,
    /// Position to add to the input centroid to put it on the reference.
    pub shift_px: [f64; 2],
    pub matches: usize,
    pub rms_px: Option<f64>,
}

fn norm([x, y]: [f64; 2]) -> f64 {
    x.hypot(y)
}
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    norm([a[0] - b[0], a[1] - b[1]])
}

impl Anchors {
    pub(super) fn dominant(&self) -> bool {
        self.0.first().is_some_and(|a| a.area >= 256 && self.0.get(1).is_none_or(|b| a.flux >= 20. * b.flux))
    }

    pub(super) fn target(&self, other: &Self, point: Option<[f64; 2]>, max_shift: f64) -> Result<Fit, String> {
        let first = if let Some(p) = point {
            self.0
                .iter()
                .filter(|a| {
                    let r = (a.area as f64 / std::f64::consts::PI).sqrt();
                    distance([a.x, a.y], p) <= r.max(4.)
                })
                .min_by(|a, b| distance([a.x, a.y], p).total_cmp(&distance([b.x, b.y], p)))
        } else {
            self.0.first().filter(|_| self.dominant() && other.dominant())
        }
        .ok_or("no isolated registration target at the selected position")?;
        let mut candidates = other.0.iter().filter(|a| first.compatible(**a) && norm(first.offset(**a)) <= max_shift);
        let second = candidates.next().ok_or("target missing or outside --max-shift")?;
        if candidates.next().is_some() {
            return Err("ambiguous registration target. Reduce --max-shift or use more stars".into());
        }
        Ok(Fit { method: "target", shift_px: first.offset(*second), matches: 1, rms_px: None })
    }

    /// Bin possible translations, then verify the leading peaks with a
    /// one-to-one assignment, rejecting ambiguous and poorly supported fits.
    pub(super) fn stars(&self, other: &Self, max_shift: f64) -> Result<Fit, String> {
        let mut votes = BTreeMap::new();
        let mut pairs = vec![];
        for (i, &a) in self.0.iter().enumerate() {
            for (j, &b) in other.0.iter().enumerate() {
                let [x, y] = a.offset(b);
                if a.compatible(b) && x.hypot(y) <= max_shift {
                    pairs.push((i, j, [x, y]));
                    *votes.entry((x.round() as i32, y.round() as i32)).or_insert(0usize) += 1;
                }
            }
        }
        let mut peaks: Vec<_> = votes
            .iter()
            .map(|(&(x, y), _)| {
                let mut n = 0;
                for i in -1..=1 {
                    for j in -1..=1 {
                        n += votes.get(&(x + i, y + j)).copied().unwrap_or(0);
                    }
                }
                (n, [x as f64, y as f64])
            })
            .collect();
        peaks.sort_by_key(|r| std::cmp::Reverse(r.0));
        let mut fits = vec![];
        for (_, mut shift) in peaks.into_iter().take(32) {
            for limit in [1.65, 0.9] {
                let mut candidates: Vec<_> =
                    pairs.iter().map(|&(i, j, s)| (distance(s, shift), i, j, s)).filter(|p| p.0 <= limit).collect();
                candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (mut left, mut right) = ([false; 128], [false; 128]);
                let mut shifts = vec![];
                for (_, i, j, s) in candidates {
                    if !left[i] && !right[j] {
                        shifts.push(s);
                        left[i] = true;
                        right[j] = true;
                    }
                }
                let n = shifts.len();
                if n < 3 {
                    break;
                }
                shift = [0, 1].map(|idx| shifts.iter().map(|s| s[idx]).sum::<f64>() / n as f64);
                if limit < 1. && n * 4 >= self.0.len().min(other.0.len()) {
                    let rms = (shifts.iter().map(|&s| distance(s, shift).powi(2)).sum::<f64>() / n as f64).sqrt();
                    if rms <= 0.6 {
                        fits.push(Fit { method: "stars", shift_px: shift, matches: n, rms_px: Some(rms) });
                    }
                }
            }
        }
        fits.sort_by(|a, b| b.matches.cmp(&a.matches).then_with(|| a.rms_px.unwrap().total_cmp(&b.rms_px.unwrap())));
        let best = fits
            .first()
            .ok_or("no reliable translation from three or more common stars. Check overlap or specify --target X,Y")?;
        if fits.iter().any(|f| f.matches * 5 >= best.matches * 4 && distance(best.shift_px, f.shift_px) > 1.) {
            return Err("multiple translations have similar support. Check the field and --max-shift".into());
        }
        Ok(*best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field(dx: f64, dy: f64) -> Vec<f32> {
        (0..10000)
            .map(|k| {
                let x = (k % 100) as f64 - dx;
                let y = (k / 100) as f64 - dy;
                let mut v = 3.;
                for (i, (a, b)) in [(17., 21.), (83., 63.), (39., 54.), (62., 34.)].into_iter().enumerate() {
                    v += 120. * (i + 1) as f64 * (-((x - a).powi(2) + (y - b).powi(2)) / 5.).exp();
                }
                v as f32
            })
            .collect()
    }
    #[test]
    fn translation_has_the_sign_for_moving_the_input_to_reference() {
        let a = measure(&field(0., 0.), 100, 100);
        let mut shifted = field(3.35, -4.75);
        shifted[456] = 1e8;
        shifted[934] = f32::NAN;
        let b = measure(&shifted, 100, 100);
        let fit = a.stars(&b, 15.).unwrap();
        assert_eq!(fit.matches, 4);
        assert!(distance(fit.shift_px, [-3.35, 4.75]) < 0.01);
        assert!(a.stars(&b, 2.).is_err());
        let target = a.target(&b, Some([18., 22.]), 10.).unwrap();
        assert!(distance(target.shift_px, fit.shift_px) < 0.01);
    }
    #[test]
    fn no_solution_for_repeating_patterns_missing_shape_or_lone_peaks() {
        let dots = Anchors((0..10).map(|n| Anchor { x: 10. * n as f64, y: 3., flux: 100., area: 10 }).collect());
        assert!(dots.stars(&dots, 50.).is_err());
        assert!(dots.target(&dots, Some([10., 3.]), 30.).is_err());
        let mut p = vec![0.; 10000];
        p[4444] = 99.;
        let empty = measure(&p, 100, 100);
        assert!(empty.0.is_empty());
        assert!(empty.stars(&empty, 2.).is_err());
    }
}
