//! Refine candidate solutions using only training detections. No held-out
//! detection can create a seed, choose a model, or alter a fit.
use super::{geometry::*, pattern};
use crate::geo::Position;

#[derive(Clone, Copy, Debug)]
pub(super) struct Pair {
    pub i: usize,
    pub j: usize,
}

struct Field<'a> {
    pixels: &'a [P],
    half: P,
    plane: Vec<P>,
    ordered: Vec<usize>,
}

impl<'a> Field<'a> {
    fn new(pixels: &'a [P], half: P, plane: Vec<P>) -> Self {
        let mut ordered: Vec<_> = (0..plane.len()).collect();
        ordered.sort_by(|&a, &b| plane[a][0].total_cmp(&plane[b][0]));
        Self { pixels, half, plane, ordered }
    }

    /// Reject contested assignments on either side. The gate is in pixels.
    fn pairs(&self, p: Plate, gate: f64, held: bool) -> Vec<Pair> {
        let r = p.scale() * gate;
        let mut pairs = vec![];
        let mut count = vec![0usize; self.plane.len()];
        for (i, &pixel) in self.pixels.iter().enumerate() {
            if is_held(i) != held {
                continue;
            }
            let q = p.at(pixel);
            let start = self.ordered.partition_point(|&j| self.plane[j][0] < q[0] - r);
            let (mut first, mut second, mut index) = (f64::INFINITY, f64::INFINITY, 0);
            for &j in &self.ordered[start..] {
                if self.plane[j][0] > q[0] + r {
                    break;
                }
                let d = sq(sub(self.plane[j], q));
                if d < first {
                    (first, second, index) = (d, first, j);
                } else if d < second {
                    second = d;
                }
            }
            if first <= r * r && second > 4. * first.max((0.05 * p.scale()).powi(2)) {
                pairs.push(Pair { i, j: index });
                count[index] += 1;
            }
        }
        pairs.retain(|pair| count[pair.j] == 1);
        pairs
    }

    fn fit(&self, pairs: &[Pair], quadratic: bool) -> Option<Plate> {
        fit(pairs.iter().map(|t| (self.pixels[t.i], self.plane[t.j])), self.half, quadratic)
    }
    fn residual(&self, p: Plate, t: Pair) -> f64 {
        sq(sub(p.at(self.pixels[t.i]), self.plane[t.j])).sqrt() / p.scale()
    }
    fn rms(&self, p: Plate, pairs: &[Pair]) -> f64 {
        (pairs.iter().map(|&t| self.residual(p, t).powi(2)).sum::<f64>() / pairs.len() as f64).sqrt()
    }
    fn area(&self, pairs: &[Pair]) -> f64 {
        coverage(pairs.iter().map(|t| self.pixels[t.i]).collect(), self.half)
    }
    // A broad convex hull can still fit entirely in one half of a frame.
    // Require leverage on both sides of both detector axes.
    fn spans_field(&self, pairs: &[Pair]) -> bool {
        (0..2).all(|axis| {
            [-1., 1.]
                .into_iter()
                .all(|side| pairs.iter().any(|t| side * self.pixels[t.i][axis] > 0.25 * self.half[axis]))
        })
    }

    fn gate(&self) -> f64 {
        (0.008 * sq(self.half).sqrt()).clamp(2., 16.)
    }

    fn clip(&self, p: Plate, pairs: &mut Vec<Pair>, floor: f64, ceiling: f64) {
        let mut d: Vec<_> = pairs.iter().map(|&t| self.residual(p, t)).collect();
        if d.is_empty() {
            return;
        }
        let i = d.len() / 2;
        let median = *d.select_nth_unstable_by(i, f64::total_cmp).1;
        let limit = (median * 3.5).clamp(floor, ceiling);
        pairs.retain(|&t| self.residual(p, t) <= limit);
    }

    // Rank hypotheses before spending the validation sample. Two distinct
    // transformations of comparable support are grounds to abstain.
    fn candidate(&self, mut p: Plate) -> Option<Candidate> {
        let mut pairs = vec![];
        for iteration in 0..4 {
            pairs = self.pairs(p, self.gate(), false);
            if iteration > 0 {
                self.clip(p, &mut pairs, 0.65, self.gate());
            }
            if pairs.len() < 8 {
                return None;
            }
            p = self.fit(&pairs, false)?;
        }
        if self.area(&pairs) < 0.14 {
            return None;
        }
        let rms = self.rms(p, &pairs);
        let score = pairs.len() as f64 / (1. + rms * 0.35);
        Some(Candidate { plate: p, pairs, score })
    }

    /// Compare the two models by three-fold prediction on training pairs.
    /// The separate final validation set remains untouched.
    fn quadratic(&self, pairs: &[Pair]) -> bool {
        if pairs.len() < 24 || self.area(pairs) < 0.32 {
            return false;
        }
        let mut sum = [0.; 2];
        for fold in 0..3 {
            let train: Vec<_> = pairs.iter().enumerate().filter(|(i, _)| i % 3 != fold).map(|(_, &t)| t).collect();
            for (k, v) in sum.iter_mut().enumerate() {
                let Some(p) = self.fit(&train, k == 1) else { return false };
                for &t in pairs.iter().skip(fold).step_by(3) {
                    *v += self.residual(p, t).powi(2);
                }
            }
        }
        let [linear, sip] = sum.map(|s| (s / pairs.len() as f64).sqrt());
        sip < linear * 0.7 && linear - sip > 0.05
    }
}

pub(super) fn is_held(i: usize) -> bool {
    i % 4 == 3
}

struct Candidate {
    plate: Plate,
    pairs: Vec<Pair>,
    score: f64,
}

pub(super) struct Solution {
    pub plate: Plate,
    pub origin: Position,
    pub train: Vec<Pair>,
    pub check: Vec<Pair>,
    pub area: f64,
    pub expected_random: f64,
    pub hypotheses: usize,
}

pub(super) fn solve(pixels: &[P], half: P, coords: &[Position]) -> Result<Solution, String> {
    if pixels.len() < 12 || coords.len() < 12 {
        return Err("At least 12 compact detections and 12 reference stars are required".into());
    }
    let start = centre(coords)?;
    let field = Field::new(pixels, half, project(start, coords)?);
    let train_pixels: Vec<_> = pixels.iter().enumerate().filter(|(i, _)| !is_held(*i)).map(|(_, p)| *p).collect();
    let seeds = pattern::seeds(&train_pixels, &field.plane, half)?;
    let hypotheses = seeds.len();
    let mut candidates: Vec<_> = seeds.into_iter().filter_map(|s| field.candidate(s)).collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    let Some(best) = candidates.first() else {
        return Err("No reliable common star pattern with sufficient coverage across the field".into());
    };
    for rival in candidates.iter().skip(1).take_while(|r| r.score >= 0.8 * best.score) {
        let distinct = best
            .pairs
            .iter()
            .filter(|p| {
                let q = pixels[p.i];
                sq(sub(best.plate.at(q), rival.plate.at(q))) > (2. * best.plate.scale()).powi(2)
            })
            .count();
        if distinct * 2 >= best.pairs.len() {
            return Err("Ambiguous field: competing plate solutions have comparable support".into());
        }
    }

    // Reproject about the centre of this exposure to reduce perspective
    // effects when the supplied reference extends well past the image.
    let origin = sky(start, best.plate.at([0.; 2]));
    let f = Field::new(pixels, half, project(origin, coords)?);
    let mut train = best.pairs.clone();
    let quadratic = f.quadratic(&train);
    let mut plate = f.fit(&train, quadratic).ok_or("Unstable astrometric fit")?;
    for _ in 0..4 {
        train = f.pairs(plate, f.gate(), false);
        f.clip(plate, &mut train, 0.45, 1.25);
        if train.len() < if quadratic { 24 } else { 9 } {
            return Err("Too few independent stars after rejecting outliers".into());
        }
        plate = f.fit(&train, quadratic).ok_or("Unstable astrometric fit after rejecting outliers")?;
    }
    let area = f.area(&train);
    if area < if quadratic { 0.32 } else { 0.18 } || !f.spans_field(&train) || f.rms(plate, &train) > 0.5 {
        return Err("Insufficient field coverage or excessive training residuals".into());
    }
    // A solution covering a tiny dense patch of the supplied sky is
    // particularly prone to accidental alignments. Count local stars, not
    // unrelated rows elsewhere in a large reference file.
    let [a, b] = [plate.0[1], plate.0[2]];
    let det = cross(a, b);
    let available = f
        .plane
        .iter()
        .filter(|&&q| {
            let v = sub(q, plate.0[0]);
            (cross(v, b) / det).abs() <= half[0] * 1.05 && (cross(a, v) / det).abs() <= half[1] * 1.05
        })
        .count();
    let held_count = pixels.len() - train_pixels.len();
    let expected_random = held_count as f64 * available as f64 * std::f64::consts::PI / (4. * half[0] * half[1]);
    let mut check = f.pairs(plate, 2.5, true);
    let mut used = vec![false; coords.len()];
    for t in &train {
        used[t.j] = true;
    }
    check.retain(|t| !used[t.j]);
    let consistent = check.len() * train_pixels.len() * 5 >= 2 * train.len() * held_count;
    if check.len() < 3
        || !consistent
        || train.len() * 6 < train_pixels.len().min(available)
        || expected_random > 0.1 * check.len() as f64
    {
        return Err("Not enough held-out matches above the local chance-alignment background".into());
    }
    let spread = check.iter().any(|a| check.iter().any(|b| sq(sub(pixels[a.i], pixels[b.i])) > 0.16 * sq(half)));
    if !spread {
        return Err("Held-out matches are confined to a small patch".into());
    }
    if f.rms(plate, &check) > 0.65 || check.iter().any(|&t| f.residual(plate, t) > 1.5) {
        return Err("Held-out residuals exceed the astrometric quality limits".into());
    }
    Ok(Solution { plate, origin, train, check, area, expected_random, hypotheses })
}

#[cfg(test)]
mod tests {
    use super::*;
    const O: Position = Position { ra: 359.999, dec: 77. };
    const HALF: P = [500., 420.];

    fn points(n: usize, mut seed: u64) -> Vec<P> {
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as f64 / u32::MAX as f64 - 0.5
        };
        (0..n).map(|_| [930. * next(), 780. * next()]).collect()
    }
    fn catalogue(p: &[P]) -> Vec<Position> {
        p.iter().map(|&[x, y]| sky(O, [0.72 * x + 0.54 * y, 0.54 * x - 0.72 * y])).collect()
    }

    #[test]
    fn separate_solutions_and_duplicate_rows_are_ambiguous() {
        let p = points(23, 567);
        let mut refs = catalogue(&p);
        assert!(solve(&p, HALF, &refs).is_ok());
        refs.extend(catalogue(&p.iter().map(|&a| add(a, [1100., 0.])).collect::<Vec<_>>()));
        let result = solve(&p, HALF, &refs);
        assert!(result.is_err_and(|e| e.contains("Ambiguous")));
        let mut refs = catalogue(&p);
        refs.extend_from_within(..);
        assert!(solve(&p, HALF, &refs).is_err());
    }

    #[test]
    fn a_field_seen_only_in_the_fainter_detections_is_still_discoverable() {
        let p = points(240, 128);
        // No common star in the first 84 ranked training detections. This
        // can happen with a different band, mask or exposure depth.
        let faint = catalogue(&p[120..]);
        let solved = solve(&p, HALF, &faint).unwrap();
        assert!(solved.train.len() >= 80 && solved.check.len() >= 25);
        assert!(solved.train.iter().chain(&solved.check).all(|t| t.i == t.j + 120));
        let unrelated = catalogue(&points(240, 530));
        assert!(solve(&p, HALF, &unrelated).is_err());
    }

    #[test]
    fn a_second_field_in_fainter_detections_must_veto_a_bright_solution() {
        let p = points(240, 128);
        let mut refs = catalogue(&p[..120]);
        let bright = solve(&p, HALF, &refs).unwrap();
        assert!(bright.train.iter().chain(&bright.check).all(|t| t.i == t.j));
        // Two equally supported, disjoint mappings. A bright-only search
        // can pass validation without ever considering the other field.
        let displaced = p[120..].iter().map(|&a| add(a, [1100., 0.])).collect::<Vec<_>>();
        refs.extend(catalogue(&displaced));
        assert!(solve(&p, HALF, &refs).is_err_and(|e| e.contains("Ambiguous field")));
    }

    #[test]
    fn held_out_stars_cannot_train_the_plate_or_be_clipped_to_pass() {
        let mut p = points(40, 56);
        let cat = catalogue(&p);
        let before = solve(&p, HALF, &cat).unwrap();
        for v in p.iter_mut().skip(3).step_by(4) {
            v[1] += 0.24;
        }
        let after = solve(&p, HALF, &cat).unwrap();
        assert_eq!(before.plate.0, after.plate.0);
        assert_eq!(before.origin, after.origin);
        for v in p.iter_mut().skip(3).step_by(4) {
            v[1] += 1.0;
        }
        assert!(solve(&p, HALF, &cat).is_err_and(|e| e.contains("Held-out residuals")));
    }

    #[test]
    fn sparse_one_sided_collinear_and_unrelated_fields_fail() {
        let p = points(36, 123);
        assert!(solve(&p, HALF, &catalogue(&points(38, 8920))).is_err());
        assert!(solve(&p[..11], HALF, &catalogue(&p)).is_err());
        let patch: Vec<_> = p.iter().map(|&p| mul(p, 0.15)).collect();
        let strip: Vec<_> = p.iter().map(|&[x, y]| [x, y * 0.48 - 210.]).collect();
        let line: Vec<_> = p.iter().map(|&[x, _]| [x, x * 0.75]).collect();
        for field in [patch, strip, line] {
            assert!(solve(&field, HALF, &catalogue(&field)).is_err());
        }
    }

    #[test]
    fn quadratic_requires_predictive_improvement_and_survives_contamination() {
        let p = points(68, 734);
        let mut cat = catalogue(&p);
        for (i, c) in cat.iter_mut().enumerate() {
            let [x, y] = p[i];
            if i % 12 == 0 {
                *c = sky(O, [1000. + i as f64, -900.]);
            } else {
                *c = sky(O, [0.72 * x + 0.54 * y + 6e-6 * x * x, 0.54 * x - 0.72 * y - 7e-6 * y * y]);
            }
        }
        let result = solve(&p, HALF, &cat).unwrap();
        let model = result.plate.wcs(result.origin, HALF, "ICRS").unwrap();
        assert_eq!(model.projection, "TAN-SIP");
        assert_eq!(model.parity, -1);
        for pair in result.train.iter().chain(result.check.iter()) {
            assert_eq!(pair.i, pair.j);
            assert_ne!(pair.i % 12, 0);
            let d = sky(result.origin, result.plate.at(p[pair.i])).separation(&cat[pair.j]);
            assert!(d < 0.005, "{d}");
        }
    }
}
