//! Compares where the WCS puts the detected stars with where a reference catalogue puts the same stars.
//!
//! 1. The reference is projected into pixels with the WCS under test, and the offsets between every detected star and every
//!    reference star within the search radius are counted in bins. A real shift makes many pairs agree on one offset; chance
//!    pairs spread out. The peak is a result only if its Poisson tail, corrected for the number of places and tries, is tiny.
//! 2. If there is no peak, the same is tried with the stars scaled about the centre of the image by factors from 0.75 to 1.33.
//! 3. From the peak, stars and reference are associated one to one, an affine correction is fitted (a shift only, if there are
//!    fewer than 12 associations), the association is made again with the fitted model, and so on until it settles.
//! 4. Offsets are measured on the sky, in the tangent plane of each star, so that nothing depends on where RA wraps.
use super::report::{Check, Status, n};
use crate::geo::Position;
use crabfits::Sky;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Fewest associations that give a shift, and the fewest that also give a scale and a turn
const MIN_ASSOCIATIONS: usize = 6;
const AFFINE_FROM: usize = 12;
/// Fewest stars, in each list, to try
const MIN_LIST: usize = 6;
/// Bin of the offset histogram, in pixels
const BIN: f64 = 2.0;
/// A peak counts if its chance of coming from the background, over every place and try, is below this
const CHANCE: f64 = 1e-4;
const MAX_STARS: usize = 1000;
const MAX_REFS: usize = 8000;
const MAX_PAIRS: usize = 3_000_000;
/// Associations listed one by one in the JSON
const MAX_LISTED: usize = 1000;
const LARGEST_SEARCH_PIXELS: f64 = 1500.0;

pub struct Star {
    pub x: f64,
    pub y: f64,
    pub snr: f64,
}

pub struct RefStar {
    pub pos: Position,
    pub error_arcsec: Option<f64>,
    pub magnitude: Option<f64>,
    pub position_only: bool,
}

pub struct Input<'a> {
    pub stars: &'a [Star],
    pub refs: &'a [RefStar],
    pub sky: &'a Sky,
    pub width: f64,
    pub height: f64,
    /// Arcseconds per pixel at the centre
    pub scale: f64,
    pub search_arcsec: f64,
    pub has_data: &'a dyn Fn(f64, f64) -> bool,
}

#[derive(Debug, Clone)]
pub struct Model {
    /// "shift" or "affine"
    pub kind: &'static str,
    /// Displacement of the centre of the image that puts the stars on the reference, in pixels
    pub shift: [f64; 2],
    pub shift_error: [f64; 2],
    pub scale_ratio: Option<f64>,
    pub scale_ratio_error: Option<f64>,
    pub rotation: Option<f64>,
    pub rotation_error: Option<f64>,
    /// Largest displacement over the centre and the four corners, in pixels, and its uncertainty
    pub displacement: f64,
    pub displacement_error: f64,
    pub corners: Vec<[f64; 2]>,
}

pub struct Fit {
    pub model: Model,
    pub measured: Value,
    pub associations: usize,
    pub position_only_associations: usize,
    pub rms_pixels: f64,
    /// Whether a change of CRPIX alone would put the stars on the reference
    pub only_a_shift: bool,
    pub scale_found_by_search: Option<f64>,
}

pub enum Outcome {
    Fit(Box<Fit>),
    /// There was not enough to try
    NotEvaluable(String, Value),
    /// Both lists were enough, but no consistent association was found
    NotConfirmed(String, Value),
}

struct Grid {
    cell: f64,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl Grid {
    fn new(points: &[(f64, f64)], cell: f64) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (i, p) in points.iter().enumerate() {
            cells.entry(((p.0 / cell).floor() as i64, (p.1 / cell).floor() as i64)).or_default().push(i as u32);
        }
        Self { cell, cells }
    }

    /// Calls `f(index, dx, dy)` for each point within `r` of `p` (r must not be more than the cell)
    fn near(&self, points: &[(f64, f64)], p: (f64, f64), r: f64, mut f: impl FnMut(usize, f64, f64)) {
        let (cx, cy) = ((p.0 / self.cell).floor() as i64, (p.1 / self.cell).floor() as i64);
        let reach = (r / self.cell).ceil() as i64;
        for gx in cx - reach..=cx + reach {
            for gy in cy - reach..=cy + reach {
                for &i in self.cells.get(&(gx, gy)).into_iter().flatten() {
                    let (dx, dy) = (points[i as usize].0 - p.0, points[i as usize].1 - p.1);
                    if dx * dx + dy * dy <= r * r {
                        f(i as usize, dx, dy);
                    }
                }
            }
        }
    }
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Probability of `k` or more events when `lambda` are expected
fn poisson_tail(k: u32, lambda: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    let lambda = lambda.max(1e-300);
    let ln_factorial: f64 = (2..=k).map(|i| f64::from(i).ln()).sum();
    let first = (-lambda + f64::from(k) * lambda.ln() - ln_factorial).exp();
    let (mut term, mut sum) = (1.0, 1.0);
    for i in 1..20_000 {
        term *= lambda / (f64::from(k) + f64::from(i));
        sum += term;
        if term < 1e-18 * sum {
            break;
        }
    }
    (first * sum).min(1.0)
}

struct Vote {
    votes: u32,
    pairs: usize,
    lambda: f64,
    /// Offset from the stars to the reference, in pixels
    at: (f64, f64),
    scale: f64,
}

/// The histogram of the offsets, with the stars scaled by `s` about `c`. `None` if there are too many pairs.
fn vote(stars: &[(f64, f64)], refs: &[(f64, f64)], grid: &Grid, c: (f64, f64), s: f64, r: f64) -> Option<Vote> {
    let mut pairs: Vec<(f64, f64)> = vec![];
    for p in stars {
        let q = (c.0 + s * (p.0 - c.0), c.1 + s * (p.1 - c.1));
        grid.near(refs, q, r, |_, dx, dy| pairs.push((dx, dy)));
        if pairs.len() > MAX_PAIRS {
            return None;
        }
    }
    let key = |d: (f64, f64)| (((d.0 + r) / BIN).floor() as i64, ((d.1 + r) / BIN).floor() as i64);
    let mut counts: HashMap<(i64, i64), u32> = HashMap::new();
    for d in &pairs {
        *counts.entry(key(*d)).or_default() += 1;
    }
    // A window of 3 x 3 bins
    let (mut best, mut best_at) = (0, (0, 0));
    for &(i, j) in counts.keys() {
        let sum: u32 = (-1..=1)
            .flat_map(|a| (-1..=1).map(move |b| (a, b)))
            .map(|(a, b)| counts.get(&(i + a, j + b)).copied().unwrap_or(0))
            .sum();
        if sum > best || (sum == best && (i, j) < best_at) {
            (best, best_at) = (sum, (i, j));
        }
    }
    let inside: Vec<(f64, f64)> = pairs
        .iter()
        .copied()
        .filter(|d| (key(*d).0 - best_at.0).abs() <= 1 && (key(*d).1 - best_at.1).abs() <= 1)
        .collect();
    let at = (
        median(&mut inside.iter().map(|d| d.0).collect::<Vec<_>>()),
        median(&mut inside.iter().map(|d| d.1).collect::<Vec<_>>()),
    );
    let lambda = pairs.len() as f64 * (3.0 * BIN).powi(2) / (std::f64::consts::PI * r * r);
    Some(Vote { votes: best, pairs: pairs.len(), lambda, at, scale: s })
}

/// `p_cat - c = a u + t`, where `u = p - c` is the position of a star in the image.
#[derive(Clone, Copy, Debug)]
struct Affine {
    a: [[f64; 2]; 2],
    t: [f64; 2],
}

impl Affine {
    fn apply(&self, u: (f64, f64)) -> (f64, f64) {
        (self.a[0][0] * u.0 + self.a[0][1] * u.1 + self.t[0], self.a[1][0] * u.0 + self.a[1][1] * u.1 + self.t[1])
    }
}

/// One to one association of stars with reference stars: the nearest first, within `tol` of where the model puts them.
fn associate(stars: &[(f64, f64)], refs: &[(f64, f64)], grid: &Grid, m: &Affine, tol: f64) -> Vec<(usize, usize)> {
    let mut candidates: Vec<(f64, usize, usize)> = vec![];
    for (i, u) in stars.iter().enumerate() {
        grid.near(refs, m.apply(*u), tol, |j, dx, dy| candidates.push((dx.hypot(dy), i, j)));
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let (mut used_star, mut used_ref) = (vec![false; stars.len()], vec![false; refs.len()]);
    let mut out = vec![];
    for (_, i, j) in candidates {
        if !used_star[i] && !used_ref[j] {
            used_star[i] = true;
            used_ref[j] = true;
            out.push((i, j));
        }
    }
    out.sort_unstable();
    out
}

type Matrix3 = [[f64; 3]; 3];

fn invert3(m: &Matrix3) -> Option<Matrix3> {
    let d = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if d.abs() < 1e-12 * (m[0][0].abs() * m[1][1].abs() * m[2][2].abs()).max(1e-300) {
        return None;
    }
    let c = |a: usize, b: usize, c: usize, d2: usize| m[a][c] * m[b][d2] - m[a][d2] * m[b][c];
    Some([
        [c(1, 2, 1, 2) / d, -c(0, 2, 1, 2) / d, c(0, 1, 1, 2) / d],
        [-c(1, 2, 0, 2) / d, c(0, 2, 0, 2) / d, -c(0, 1, 0, 2) / d],
        [c(1, 2, 0, 1) / d, -c(0, 2, 0, 1) / d, c(0, 1, 0, 1) / d],
    ])
}

struct Solved {
    model: Affine,
    /// (star, reference, residual in pixels) of the pairs kept
    kept: Vec<(usize, usize, f64)>,
    /// Residual per axis, 1 sigma, in pixels
    sigma: f64,
    /// Inverse of the normal matrix of [1, ux, uy], when the model is affine
    covariance: Option<Matrix3>,
    affine: bool,
}

/// Least squares with the pairs that are far from the fit left out (3.5 sigma), a few times.
fn solve(
    stars: &[(f64, f64)],
    refs: &[(f64, f64)],
    pairs: &[(usize, usize)],
    start: &Affine,
    affine: bool,
) -> Option<Solved> {
    let mut set: Vec<(usize, usize)> = pairs.to_vec();
    let mut model = *start;
    for _ in 0..6 {
        if set.len() < 3 {
            return None;
        }
        let affine_now = affine && set.len() >= AFFINE_FROM;
        if affine_now {
            let mut n: Matrix3 = [[0.0; 3]; 3];
            let (mut bx, mut by) = ([0.0; 3], [0.0; 3]);
            for &(i, j) in &set {
                let (u, r) = (stars[i], refs[j]);
                let h = [1.0, u.0, u.1];
                for a in 0..3 {
                    for b in 0..3 {
                        n[a][b] += h[a] * h[b];
                    }
                    bx[a] += h[a] * r.0;
                    by[a] += h[a] * r.1;
                }
            }
            let inv = invert3(&n)?;
            let mul = |b: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|a| (0..3).map(|k| inv[a][k] * b[k]).sum()) };
            let (px, py) = (mul(&bx), mul(&by));
            model = Affine { a: [[px[1], px[2]], [py[1], py[2]]], t: [px[0], py[0]] };
        } else {
            // A shift: the model keeps its matrix
            let (mut dx, mut dy): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
            for &(i, j) in &set {
                let p = Affine { t: [0.0, 0.0], ..model }.apply(stars[i]);
                dx.push(refs[j].0 - p.0);
                dy.push(refs[j].1 - p.1);
            }
            model.t = [median(&mut dx), median(&mut dy)];
        }
        let resid: Vec<f64> = set
            .iter()
            .map(|&(i, j)| {
                let p = model.apply(stars[i]);
                (refs[j].0 - p.0).hypot(refs[j].1 - p.1)
            })
            .collect();
        let sigma = (median(&mut resid.clone()) / 1.1774).max(0.1);
        let keep: Vec<(usize, usize)> =
            set.iter().zip(&resid).filter(|(_, r)| **r <= 3.5 * sigma).map(|(p, _)| *p).collect();
        if keep.len() == set.len() || keep.len() < 3 {
            let dof = (2.0 * set.len() as f64 - if affine_now { 6.0 } else { 2.0 }).max(1.0);
            let rms = (resid.iter().map(|r| r * r).sum::<f64>() / dof).sqrt();
            let covariance = if affine_now {
                let mut n: Matrix3 = [[0.0; 3]; 3];
                for &(i, _) in &set {
                    let u = stars[i];
                    let h = [1.0, u.0, u.1];
                    for a in 0..3 {
                        for b in 0..3 {
                            n[a][b] += h[a] * h[b];
                        }
                    }
                }
                invert3(&n)
            } else {
                None
            };
            let kept = set.iter().zip(&resid).map(|(p, r)| (p.0, p.1, *r)).collect();
            return Some(Solved { model, kept, sigma: rms.max(1e-3), covariance, affine: affine_now });
        }
        set = keep;
    }
    None
}

/// Four-fold prediction error conditional on an association. Associations
/// were selected with the full field, so this is not external validation.
fn check_prediction(s: &Solved, stars: &[(f64, f64)], refs: &[(f64, f64)], scale: f64) -> Value {
    if !s.affine || s.kept.len() < 16 {
        return Value::Null;
    }
    let mut distances = Vec::with_capacity(s.kept.len());
    let start = Affine { a: [[1., 0.], [0., 1.]], t: [0., 0.] };
    for k in 0..4 {
        let fit: Vec<_> = s.kept.iter().enumerate().filter(|(i, _)| i % 4 != k).map(|(_, p)| (p.0, p.1)).collect();
        let Some(m) = solve(stars, refs, &fit, &start, true).filter(|m| m.affine) else { return Value::Null };
        for &(i, j, _) in s.kept.iter().skip(k).step_by(4) {
            let at = m.model.apply(stars[i]);
            distances.push((at.0 - refs[j].0).hypot(at.1 - refs[j].1));
        }
    }
    distances.sort_by(f64::total_cmp);
    let rms = (distances.iter().map(|d| d * d).sum::<f64>() / distances.len() as f64).sqrt();
    json!({"method":"four_fold_on_retained_pairs","pairs":distances.len(),"rms_pixels":rms,
        "rms_arcsec":scale*rms,"p95_pixels":distances[(95*distances.len()).div_ceil(100)-1]})
}

/// Standard coordinates of `to` around `from`, in arcseconds to the east and to the north. Nothing here depends on where
/// right ascension wraps.
fn tangent(from: &Position, to: &Position) -> (f64, f64) {
    let (d0, d1) = (from.dec.to_radians(), to.dec.to_radians());
    let (sa, ca) = (to.ra - from.ra).to_radians().sin_cos();
    let k = d0.sin() * d1.sin() + d0.cos() * d1.cos() * ca;
    let (xi, eta) = (d1.cos() * sa / k, (d0.cos() * d1.sin() - d0.sin() * d1.cos() * ca) / k);
    (xi.to_degrees() * 3600.0, eta.to_degrees() * 3600.0)
}

fn robust_sigma(v: &[f64]) -> f64 {
    let m = median(&mut v.to_vec());
    1.4826 * median(&mut v.iter().map(|x| (x - m).abs()).collect::<Vec<_>>())
}

pub fn compare(i: &Input) -> Outcome {
    let (w, h) = (i.width, i.height);
    let centre = ((w + 1.0) / 2.0, (h + 1.0) / 2.0);
    let r_px = (i.search_arcsec / i.scale).clamp(10.0, LARGEST_SEARCH_PIXELS);
    // Stars: the brightest ones
    let mut order: Vec<usize> = (0..i.stars.len()).collect();
    order.sort_by(|a, b| i.stars[*b].snr.total_cmp(&i.stars[*a].snr));
    order.truncate(MAX_STARS);
    let stars_xy: Vec<(f64, f64)> =
        order.iter().map(|k| (i.stars[*k].x - centre.0, i.stars[*k].y - centre.1)).collect();
    // The reference, in the pixels of the WCS under test, with the margin of the search
    let mut refs_all: Vec<(usize, (f64, f64))> = vec![];
    let mut in_frame = 0;
    for (k, r) in i.refs.iter().enumerate() {
        let Some((x, y)) = i.sky.to_pixel(r.pos.ra, r.pos.dec) else { continue };
        let inside = (0.5..=w + 0.5).contains(&x) && (0.5..=h + 0.5).contains(&y);
        if inside && (i.has_data)(x, y) {
            in_frame += 1;
        }
        if (0.5 - r_px..=w + 0.5 + r_px).contains(&x) && (0.5 - r_px..=h + 0.5 + r_px).contains(&y) {
            refs_all.push((k, (x - centre.0, y - centre.1)));
        }
    }
    let base = json!({"stars_detected_usable": i.stars.len(), "reference_stars_in_the_frame": in_frame,
        "reference_stars_within_the_search_margin": refs_all.len(), "search_radius_pixels": r_px,
        "search_radius_arcsec": r_px * i.scale});
    let with = |extra: Value| {
        let mut b = base.clone();
        if let (Some(b), Some(e)) = (b.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        b
    };
    if i.stars.len() < MIN_LIST {
        return Outcome::NotEvaluable(
            format!(
                "too few compact sources were detected: {} usable, and at least {MIN_LIST} are needed",
                i.stars.len()
            ),
            base.clone(),
        );
    }
    if in_frame < MIN_LIST {
        return Outcome::NotEvaluable(
            format!(
                "the reference has {} in this frame, and at least {MIN_LIST} are needed: the reference is too sparse here (or does not cover this field). That says nothing about the WCS or about the sky",
                n(
                    in_frame,
                    if i.refs.iter().any(|r| r.position_only) { "catalogue position" } else { "catalogued star" }
                )
            ),
            base.clone(),
        );
    }
    if refs_all.len() > MAX_REFS {
        refs_all.sort_by(|a, b| {
            let m = |k: usize| i.refs[k].magnitude.unwrap_or(f64::INFINITY);
            m(a.0).total_cmp(&m(b.0))
        });
        refs_all.truncate(MAX_REFS);
    }
    let refs_xy: Vec<(f64, f64)> = refs_all.iter().map(|r| r.1).collect();
    let grid = Grid::new(&refs_xy, r_px);
    let trials = std::f64::consts::PI * r_px * r_px / (BIN * BIN);
    let p_value = |v: &Vote, tries: f64| poisson_tail(v.votes, v.lambda) * trials * tries;
    // 1. No change of scale
    let first = vote(&stars_xy, &refs_xy, &grid, (0.0, 0.0), 1.0, r_px);
    let Some(first) = first else {
        return Outcome::NotEvaluable(
            "the search radius holds too many pairs of sources and catalogue positions. Lower --search".into(),
            base.clone(),
        );
    };
    let mut best = first;
    let mut tries = 1.0;
    let mut searched = false;
    if best.votes < MIN_ASSOCIATIONS as u32 || p_value(&best, 1.0) >= CHANCE {
        // 2. Changes of scale
        searched = true;
        let half = (w.hypot(h) / 2.0).max(1.0);
        let step = (BIN / half).max(0.0005);
        let n = ((1.33 - 0.75) / step).ceil() as usize;
        tries = n as f64 + 1.0;
        let mut found: Option<Vote> = None;
        for k in 0..=n {
            let s = 0.75 + step * k as f64;
            if let Some(v) = vote(&stars_xy, &refs_xy, &grid, (0.0, 0.0), s, r_px)
                && found.as_ref().is_none_or(|f| p_value(&v, tries) < p_value(f, tries))
            {
                found = Some(v);
            }
        }
        if let Some(f) = found.filter(|f| f.votes > best.votes || p_value(f, tries) < p_value(&best, tries)) {
            best = f;
        }
    }
    let p = p_value(&best, tries);
    let vote_info = json!({"peak_votes": best.votes, "expected_by_chance": best.lambda, "pairs": best.pairs,
        "chance_probability": p, "window_pixels": 3.0 * BIN, "scale_searched": searched,
        "scale_of_peak": best.scale, "offset_of_peak_pixels": [best.at.0, best.at.1]});
    if best.votes < MIN_ASSOCIATIONS as u32 || p >= CHANCE {
        return Outcome::NotConfirmed(
            format!(
                "no consistent shift between the compact sources and the catalogue positions was found within {:.0}\" ({:.0} pixels){}. The best peak has {} where chance gives {:.1} (probability {:.2e}, over every place tried)",
                r_px * i.scale,
                r_px,
                if searched { " and for scales from 0.75 to 1.33 of the WCS one" } else { "" },
                n(best.votes as usize, "pair"),
                best.lambda,
                p
            ),
            with(json!({"vote": vote_info})),
        );
    }
    // 3. Associate and fit
    let mut model = Affine { a: [[best.scale, 0.0], [0.0, best.scale]], t: [best.at.0, best.at.1] };
    let ref_grid = Grid::new(&refs_xy, 6.0);
    let mut tol = 3.0f64.max(1.5 * BIN);
    let mut previous: Vec<(usize, usize)> = vec![];
    let mut solved: Option<Solved> = None;
    for _ in 0..12 {
        let pairs = associate(&stars_xy, &refs_xy, &ref_grid, &model, tol);
        if pairs.len() < 3 {
            break;
        }
        let Some(s) = solve(&stars_xy, &refs_xy, &pairs, &model, true) else { break };
        model = s.model;
        let settled = pairs == previous;
        previous = pairs;
        tol = (4.0 * s.sigma).clamp(1.0, 4.0);
        solved = Some(s);
        if settled {
            break;
        }
    }
    let Some(s) = solved.filter(|s| s.kept.len() >= MIN_ASSOCIATIONS) else {
        return Outcome::NotEvaluable(
            "a peak was found but fewer than 6 compact sources could be associated with catalogue positions around it"
                .into(),
            with(json!({"vote": vote_info})),
        );
    };
    let n = s.kept.len();
    // 4. Numbers
    let sigma = s.sigma;
    let var_at = |u: (f64, f64)| -> f64 {
        match &s.covariance {
            Some(q) => {
                let h = [1.0, u.0, u.1];
                sigma * (0..3).map(|a| (0..3).map(|b| h[a] * q[a][b] * h[b]).sum::<f64>()).sum::<f64>().max(0.0).sqrt()
            }
            None => sigma / (n as f64).sqrt(),
        }
    };
    let m = s.model;
    let displacement = |u: (f64, f64)| {
        let p = m.apply(u);
        [p.0 - u.0, p.1 - u.1]
    };
    let corners_u = [
        (0.5 - centre.0, 0.5 - centre.1),
        (w + 0.5 - centre.0, 0.5 - centre.1),
        (0.5 - centre.0, h + 0.5 - centre.1),
        (w + 0.5 - centre.0, h + 0.5 - centre.1),
    ];
    let shift = displacement((0.0, 0.0));
    let corners: Vec<[f64; 2]> = corners_u.iter().map(|u| displacement(*u)).collect();
    let mut points = vec![((0.0, 0.0), shift)];
    points.extend(corners_u.iter().copied().zip(corners.iter().copied()));
    let (worst, worst_error) = points
        .iter()
        .map(|(u, d)| (d[0].hypot(d[1]), var_at(*u)))
        .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a });
    let det = m.a[0][0] * m.a[1][1] - m.a[0][1] * m.a[1][0];
    let (scale_ratio, scale_error, rotation, rotation_error) = if s.affine {
        let q = s.covariance.as_ref();
        let (qb, qc) = (q.map_or(0.0, |q| q[1][1]), q.map_or(0.0, |q| q[2][2]));
        // The coefficients of the matrix have a variance of sigma^2 times these entries of the inverse
        let (sa, sb) = (sigma * qb.sqrt(), sigma * qc.sqrt());
        let ratio = det.abs().sqrt();
        let e_det =
            ((m.a[1][1] * sa).powi(2) + (m.a[0][0] * sa).powi(2) + (m.a[1][0] * sb).powi(2) + (m.a[0][1] * sb).powi(2))
                .sqrt();
        let turn = (m.a[1][0] - m.a[0][1]).atan2(m.a[0][0] + m.a[1][1]).to_degrees();
        (Some(ratio), Some(e_det / (2.0 * ratio.max(1e-9))), Some(turn), Some((sa.hypot(sb)).to_degrees()))
    } else if (m.a[0][0] - 1.0).abs() > 1e-9 {
        // The scale came from the search, and the matrix was kept
        (Some(det.abs().sqrt()), Some(0.0), None, None)
    } else {
        (None, None, None, None)
    };
    // Offsets on the sky: the position the WCS gives to each star minus the one of the reference
    let (mut east, mut north) = (vec![], vec![]);
    let mut pairs: Vec<Value> = vec![];
    let mut position_only_associations = 0;
    for &(a, b, residual) in &s.kept {
        let ka = order[a];
        let (x, y) = (i.stars[ka].x, i.stars[ka].y);
        let (ra, dec) = i.sky.to_sky(x, y);
        let reference = &i.refs[refs_all[b].0];
        position_only_associations += usize::from(reference.position_only);
        let (xi, eta) = tangent(&reference.pos, &Position { ra, dec });
        east.push(xi);
        north.push(eta);
        if pairs.len() < MAX_LISTED {
            pairs.push(json!({"x": x, "y": y, "ra": ra, "dec": dec, "reference_ra": reference.pos.ra,
                "reference_dec": reference.pos.dec, "position_only": reference.position_only, "east_arcsec": xi, "north_arcsec": eta, "residual_pixels": residual}));
        }
    }
    let sep: Vec<f64> = east.iter().zip(&north).map(|(a, b)| a.hypot(*b)).collect();
    let (e_med, n_med) = (median(&mut east.clone()), median(&mut north.clone()));
    let (e_sig, n_sig) = (robust_sigma(&east), robust_sigma(&north));
    let err = |s: f64| 1.2533 * s / (n as f64).sqrt();
    let rms_px = (s.kept.iter().map(|k| k.2 * k.2).sum::<f64>() / n as f64).sqrt();
    let sky_rms = (east.iter().zip(&north).map(|(a, b)| (a - e_med).powi(2) + (b - n_med).powi(2)).sum::<f64>()
        / n as f64)
        .sqrt();
    let reference_errors: Vec<f64> = s.kept.iter().filter_map(|k| i.refs[refs_all[k.1].0].error_arcsec).collect();
    let density = in_frame as f64 / (w * h);
    let chance = stars_xy.len() as f64 * density * std::f64::consts::PI * tol * tol;
    // A change of CRPIX alone is enough if every corner moves as the centre does
    let only_a_shift = corners.iter().all(|c| (c[0] - shift[0]).hypot(c[1] - shift[1]) <= 0.25 + 3.0 * worst_error);
    let model_out = Model {
        kind: if s.affine { "affine" } else { "shift" },
        shift,
        shift_error: [var_at((0.0, 0.0)), var_at((0.0, 0.0))],
        scale_ratio,
        scale_ratio_error: scale_error,
        rotation,
        rotation_error,
        displacement: worst,
        displacement_error: worst_error,
        corners,
    };
    let measured = with(json!({
        "vote": vote_info,
        "associations": n,
        "position_only_associations":position_only_associations,
        "pairs": pairs,
        "pairs_listed": pairs.len().min(n),
        "association_radius_pixels": tol,
        "expected_chance_associations": chance,
        "stars_used": stars_xy.len(),
        "offsets_wcs_minus_reference": {
            "east_arcsec": {"median": e_med, "uncertainty": err(e_sig), "scatter": e_sig},
            "north_arcsec": {"median": n_med, "uncertainty": err(n_sig), "scatter": n_sig},
            "separation_median_arcsec": median(&mut sep.clone()),
            "separation_max_arcsec": sep.iter().copied().fold(0.0, f64::max),
            "convention": "east and north in the tangent plane of each star; positive when the WCS puts the star east or north of the reference",
        },
        "model": {
            "kind": model_out.kind,
            "shift_of_centre_pixels": shift, "shift_uncertainty_pixels": model_out.shift_error[0],
            "shift_of_centre_arcsec": [shift[0] * i.scale, shift[1] * i.scale],
            "true_over_wcs_scale": scale_ratio, "true_over_wcs_scale_uncertainty": scale_error,
            "rotation_degrees": rotation, "rotation_uncertainty_degrees": rotation_error,
            "largest_displacement_pixels": worst, "largest_displacement_uncertainty_pixels": worst_error,
            "largest_displacement_arcsec": worst * i.scale,
            "corner_displacements_pixels": model_out.corners,
            "only_a_shift": only_a_shift,
        },
        "cross_validation":check_prediction(&s,&stars_xy,&refs_xy,i.scale),
        "residual_after_fit": {"rms_pixels": rms_px, "rms_arcsec": rms_px * i.scale, "sky_rms_arcsec_about_median": sky_rms},
        "reference_position_error_arcsec": if reference_errors.is_empty() { Value::Null } else { json!({"stars_with_error": reference_errors.len(), "median": median(&mut reference_errors.clone())}) },
    }));
    Outcome::Fit(Box::new(Fit {
        model: model_out,
        measured,
        associations: n,
        position_only_associations,
        rms_pixels: rms_px,
        only_a_shift,
        scale_found_by_search: searched.then_some(best.scale),
    }))
}

/// What the comparison means. `crpix` is the reference pixel of the header, to say what change would remove a shift.
pub fn check(outcome: &Outcome, input_scale: f64, tolerance_px: f64, crpix: Option<(f64, f64)>) -> Check {
    let mut c = Check::new("astrometry", "Astrometry against catalogue positions");
    c.limit("The check compares the WCS with catalogue positions. An offset alone cannot establish which is wrong.");
    c.limit("Sources with both motion components and a reference epoch use a linear tangent-plane correction when the image has a reliable UTC date. Other catalogue positions can retain an epoch offset. Parallax and radial velocity are outside this model.");
    c.limit("an offset of the WCS from the reference says nothing about objects in the sky: a star that has no counterpart is not a new object");
    match outcome {
        Outcome::NotEvaluable(why, m) => {
            c.fix("give `--catalogue FILE` with catalogued reference stars (RA, Dec in degrees), or `--online` to ask the public services; the result is only as good as the reference");
            c.measured(m.clone()).say(Status::NotEvaluable, why.clone())
        }
        Outcome::NotConfirmed(why, m) => {
            c.fix("if the WCS is thought to be off by more than the search radius, raise --search; if the reference does not belong to this field or epoch, give a better one; otherwise solve the image again");
            c.measured(m.clone()).say(Status::Warning, format!("the WCS could not be confirmed: {why}"))
        }
        Outcome::Fit(f) => {
            let m = &f.model;
            let lo = m.displacement - 3.0 * m.displacement_error;
            let status = if lo > tolerance_px {
                Status::Fail
            } else if lo > tolerance_px / 2.0 || f.rms_pixels > tolerance_px {
                Status::Warning
            } else {
                Status::Ok
            };
            if f.position_only_associations > 0 {
                c.saw(format!(
                    "{} used positions without stellar classifications",
                    n(f.position_only_associations, "association")
                ));
            }
            let off = &f.measured["offsets_wcs_minus_reference"];
            let v = &f.measured["vote"];
            c.saw(format!(
                "{} out of {} and {} in the frame (about {:.2} would be chance); the offset peak has {} where chance gives {:.2} (probability {:.1e})",
                n(f.associations, "association"),
                n(f.measured["stars_used"].as_u64().unwrap_or(0) as usize, "compact source"),
                n(f.measured["reference_stars_in_the_frame"].as_u64().unwrap_or(0) as usize, "catalogue position"),
                f.measured["expected_chance_associations"].as_f64().unwrap_or(f64::NAN),
                n(v["peak_votes"].as_u64().unwrap_or(0) as usize, "pair"),
                v["expected_by_chance"].as_f64().unwrap_or(f64::NAN),
                v["chance_probability"].as_f64().unwrap_or(f64::NAN),
            ));
            c.saw(format!(
                "the WCS puts the compact sources {:+.3}\" east and {:+.3}\" north of the reference (median, uncertainty {:.3}\" and {:.3}\", scatter {:.3}\" and {:.3}\"); median separation {:.3}\"",
                off["east_arcsec"]["median"].as_f64().unwrap_or(f64::NAN),
                off["north_arcsec"]["median"].as_f64().unwrap_or(f64::NAN),
                off["east_arcsec"]["uncertainty"].as_f64().unwrap_or(f64::NAN),
                off["north_arcsec"]["uncertainty"].as_f64().unwrap_or(f64::NAN),
                off["east_arcsec"]["scatter"].as_f64().unwrap_or(f64::NAN),
                off["north_arcsec"]["scatter"].as_f64().unwrap_or(f64::NAN),
                off["separation_median_arcsec"].as_f64().unwrap_or(f64::NAN),
            ));
            c.saw(format!(
                "the correction that fits is a {}: {:.3} pixels ({:.3}\") at the centre, {:.3} +- {:.3} pixels at worst over the image; residual after it {:.3} pixels ({:.3}\") rms",
                if m.kind == "shift" { "shift only (fewer than 12 associations)" } else { "shift, scale and turn" },
                m.shift[0].hypot(m.shift[1]),
                m.shift[0].hypot(m.shift[1]) * input_scale,
                m.displacement,
                m.displacement_error,
                f.rms_pixels,
                f.rms_pixels * input_scale
            ));
            if let (Some(r), Some(e)) = (m.scale_ratio, m.scale_ratio_error) {
                c.saw(format!(
                    "the catalogue positions imply a pixel scale of {r:.5} +- {e:.5} times the WCS scale{} with a turn of {}",
                    f.scale_found_by_search.map_or(String::new(), |s| format!(
                        " (found by searching scales: the peak needed the compact sources scaled by {s:.4})"
                    )),
                    match (m.rotation, m.rotation_error) {
                        (Some(t), Some(e)) => format!("{t:+.4} +- {e:.4} degrees"),
                        _ => "not fitted".to_string(),
                    }
                ));
            }
            let scaled =
                m.scale_ratio.zip(m.scale_ratio_error).is_some_and(|(r, e)| (r - 1.0).abs() > (3.0 * e).max(0.003))
                    || m.rotation.zip(m.rotation_error).is_some_and(|(t, e)| t.abs() > (3.0 * e).max(0.05));
            let what = if scaled && !f.only_a_shift { "a different scale or turn" } else { "a shift" };
            let summary = match status {
                Status::Ok => format!(
                    "the WCS agrees with the catalogue positions to {:.3} +- {:.3} pixels at worst over the image, {} associations, residual {:.3}\" rms",
                    m.displacement,
                    m.displacement_error,
                    f.associations,
                    f.rms_pixels * input_scale
                ),
                _ if f.rms_pixels > tolerance_px && lo <= tolerance_px / 2.0 => format!(
                    "the compact sources scatter {:.2} pixels rms about the best fit, more than the {tolerance_px:.2} allowed",
                    f.rms_pixels
                ),
                _ => format!(
                    "the WCS disagrees with the catalogue positions by {what} of {:.2} +- {:.2} pixels ({:.2}\") at worst over the image, more than {}the {tolerance_px:.2} pixels allowed",
                    m.displacement,
                    m.displacement_error,
                    m.displacement * input_scale,
                    if status == Status::Fail { "" } else { "half of " }
                ),
            };
            if status != Status::Ok {
                if f.rms_pixels > tolerance_px {
                    c.fix("the sources do not follow a smooth correction: the WCS may lack distortion terms, or the detections or the reference are poor here");
                }
                if f.only_a_shift && m.displacement > tolerance_px / 2.0 {
                    if let Some((x, y)) = crpix {
                        c.fix(format!(
                            "the data suggest a change of the reference pixel only: CRPIX1 = {:.3} and CRPIX2 = {:.3} (now {x} and {y}), estimated to {:.2} pixels. Apply it to a copy of the file and run doctor on the copy; doctor never changes the file",
                            x - m.shift[0],
                            y - m.shift[1],
                            m.shift_error[0]
                        ));
                    }
                } else if scaled {
                    c.fix("the catalogue positions indicate a scale or rotation difference. Solve the WCS again");
                }
                c.fix("the sound remedy is to solve the image again with a plate solver (Astrometry.net, ASTAP) and run doctor on the result");
            }
            c.measured(f.measured.clone()).say(status, summary)
        }
    }
}
