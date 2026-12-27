//! Registration: the WCS puts both images on one grid; the stars say how well, and the polynomial that is left over
//! is measured, applied and reported. If the stars do not agree, the comparison stops there.
use super::frame::Frame;
use super::par;
use super::warp::{Correction, Mapping, TERMS, terms};
use crate::detect::Source;
use serde_json::{Value, json};

/// A star good enough to register and to match PSFs with.
pub fn clean_stars(f: &Frame, least_snr: f64) -> Vec<Source> {
    let fw = f.found.fwhm;
    let mut v: Vec<Source> = f
        .found
        .sources
        .iter()
        .filter(|s| {
            let x = (s.x - 1.0).round() as i64;
            let y = (s.y - 1.0).round() as i64;
            let inside = x >= 0 && y >= 0 && (x as usize) < f.w && (y as usize) < f.h;
            inside
                && s.snr >= least_snr
                && !(s.flags.edge
                    || s.flags.saturated
                    || s.flags.cosmic
                    || s.flags.trail
                    || s.flags.blended
                    || s.flags.extended)
                && s.fwhm > 0.6 * fw
                && s.fwhm < 1.5 * fw
                && s.ellipticity < 0.35
                && f.px[y as usize * f.w + x as usize].is_finite()
        })
        .copied()
        .collect();
    v.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    v.truncate(600);
    v
}

/// A pair of the same star in both images.
#[derive(Debug, Clone)]
pub struct Pair {
    /// Science pixel, 0-based
    pub sx: f64,
    pub sy: f64,
    /// The reference pixel that the WCS gives for it, and the one where the star is, 0-based
    pub nominal: (f64, f64),
    pub actual: (f64, f64),
    pub sci: Source,
    pub refs: Source,
}

#[derive(Debug)]
pub struct Registration {
    pub status: &'static str,
    pub reason: Option<String>,
    pub pairs: Vec<Pair>,
    /// Pairs kept by the fit
    pub used: usize,
    pub rejected: usize,
    pub order: usize,
    /// Median offset of the WCS, in reference pixels (x, y), before the fit
    pub wcs_offset: (f64, f64),
    pub wcs_offset_arcsec: f64,
    /// Scatter of the stars about the fitted offsets, in science pixels, before and after
    pub rms_before: f64,
    pub rms_after: f64,
    pub quadrants: usize,
    pub candidates_science: usize,
    pub candidates_reference: usize,
}

pub struct Params {
    pub search_px: f64,
    pub min_stars: usize,
    pub max_order: usize,
    pub trust_wcs: bool,
    pub threads: usize,
}

struct Fit {
    coef: [Vec<f64>; 2],
    used: Vec<bool>,
    rms: f64,
}

fn solve(m: &mut [Vec<f64>], v: &mut [f64]) -> Option<Vec<f64>> {
    let n = v.len();
    for c in 0..n {
        let p = (c..n).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()))?;
        if m[p][c].abs() < 1e-14 {
            return None;
        }
        m.swap(c, p);
        v.swap(c, p);
        for r in c + 1..n {
            let f = m[r][c] / m[c][c];
            for k in c..n {
                m[r][k] -= f * m[c][k];
            }
            v[r] -= f * v[c];
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        let s: f64 = (c + 1..n).map(|k| m[c][k] * x[k]).sum();
        x[c] = (v[c] - s) / m[c][c];
    }
    Some(x)
}

/// Least squares of one value on the terms, with `w` the weights.
pub fn least_squares(rows: &[Vec<f64>], y: &[f64], w: &[f64]) -> Option<Vec<f64>> {
    let n = rows.first()?.len();
    let mut m = vec![vec![0.0; n]; n];
    let mut v = vec![0.0; n];
    for ((r, y), w) in rows.iter().zip(y).zip(w) {
        for i in 0..n {
            v[i] += w * r[i] * y;
            for j in 0..n {
                m[i][j] += w * r[i] * r[j];
            }
        }
    }
    solve(&mut m, &mut v)
}

fn fit(pairs: &[Pair], order: usize, centre: (f64, f64), half: (f64, f64)) -> Option<Fit> {
    let rows: Vec<Vec<f64>> =
        pairs.iter().map(|p| terms(order, (p.sx - centre.0) / half.0, (p.sy - centre.1) / half.1)).collect();
    let dx: Vec<f64> = pairs.iter().map(|p| p.actual.0 - p.nominal.0).collect();
    let dy: Vec<f64> = pairs.iter().map(|p| p.actual.1 - p.nominal.1).collect();
    let mut keep = vec![true; pairs.len()];
    let mut coef = [vec![], vec![]];
    let mut rms = f64::NAN;
    for _ in 0..8 {
        let (r, a, b, w): (Vec<_>, Vec<_>, Vec<_>, Vec<_>) = rows
            .iter()
            .zip(&dx)
            .zip(&dy)
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(((r, a), b), _)| (r.clone(), *a, *b, 1.0))
            .collect();
        if r.len() < TERMS[order] + 2 {
            return None;
        }
        coef = [least_squares(&r, &a, &w)?, least_squares(&r, &b, &w)?];
        let res: Vec<f64> = rows
            .iter()
            .zip(&dx)
            .zip(&dy)
            .map(|((r, a), b)| {
                let (px, py): (f64, f64) = (
                    r.iter().zip(&coef[0]).map(|(u, v)| u * v).sum(),
                    r.iter().zip(&coef[1]).map(|(u, v)| u * v).sum(),
                );
                (a - px).hypot(b - py)
            })
            .collect();
        let used: Vec<f64> = res.iter().zip(&keep).filter(|(_, k)| **k).map(|(r, _)| *r).collect();
        let (_, s) = par::robust(&used.iter().flat_map(|r| [*r, -*r]).collect::<Vec<_>>());
        let limit = (3.0 * s).max(0.15);
        rms = (used.iter().map(|r| r * r).sum::<f64>() / used.len() as f64 / 2.0).sqrt();
        let new: Vec<bool> = res.iter().map(|r| *r <= limit).collect();
        if new == keep {
            break;
        }
        keep = new;
    }
    Some(Fit { coef, used: keep, rms })
}

/// Pairs by the most frequent offset between the stars of both images, then by the nearest star within a tolerance.
fn pairs(map: &Mapping, a: &[Source], b: &[Source], search: f64, tol: f64) -> (Vec<Pair>, (f64, f64)) {
    // Where each science star falls in the reference, nominally.
    let mut nominal: Vec<Option<(f64, f64)>> = vec![];
    for s in a {
        nominal.push(map.nominal_at(s.x - 1.0, s.y - 1.0));
    }
    // Anchor one-pixel bins at zero. Changing the search radius must
    // not translate the bins. A sparse histogram also bounds storage
    // by the number of star pairs at very fine angular sampling.
    let mut hist = std::collections::BTreeMap::<(i64, i64), usize>::new();
    for nom in nominal.iter().flatten() {
        for r in b {
            let (dx, dy) = (r.x - 1.0 - nom.0, r.y - 1.0 - nom.1);
            if dx.abs() <= search && dy.abs() <= search {
                *hist.entry((dx.round() as i64, dy.round() as i64)).or_default() += 1;
            }
        }
    }
    // A compact peak gives nine equally good smoothed bins. Choose
    // an occupied bin, preferring its own support and then the WCS.
    let mut best = (0, 0, f64::INFINITY);
    let mut offset = (0., 0.);
    for (&(i, j), &count) in &hist {
        let mut support = 0;
        for y in j.saturating_sub(1)..=j.saturating_add(1) {
            for x in i.saturating_sub(1)..=i.saturating_add(1) {
                support += hist.get(&(x, y)).copied().unwrap_or_default();
            }
        }
        let d = (i as f64).hypot(j as f64);
        if (support, count) > (best.0, best.1) || ((support, count) == (best.0, best.1) && d < best.2) {
            best = (support, count, d);
            offset = (i as f64, j as f64);
        }
    }
    if hist.is_empty() {
        return (vec![], offset);
    }
    let mut out = vec![];
    for round in 0..3 {
        out.clear();
        let t = if round == 0 { tol.max(1.5) } else { tol };
        // Nearest pairs both ways.
        let mut near_b: Vec<Option<(usize, f64)>> = vec![None; b.len()];
        let mut best_a: Vec<Option<(usize, f64)>> = vec![None; a.len()];
        for (i, nom) in nominal.iter().enumerate() {
            let Some(nom) = nom else { continue };
            for (j, r) in b.iter().enumerate() {
                let d = (r.x - 1.0 - nom.0 - offset.0).hypot(r.y - 1.0 - nom.1 - offset.1);
                if d <= t {
                    if best_a[i].is_none_or(|(_, e)| d < e) {
                        best_a[i] = Some((j, d));
                    }
                    if near_b[j].is_none_or(|(_, e)| d < e) {
                        near_b[j] = Some((i, d));
                    }
                }
            }
        }
        for (i, m) in best_a.iter().enumerate() {
            let Some((j, _)) = m else { continue };
            if near_b[*j].is_some_and(|(k, _)| k == i) {
                let nom = nominal[i].unwrap_or((0.0, 0.0));
                out.push(Pair {
                    sx: a[i].x - 1.0,
                    sy: a[i].y - 1.0,
                    nominal: nom,
                    actual: (b[*j].x - 1.0, b[*j].y - 1.0),
                    sci: a[i],
                    refs: b[*j],
                });
            }
        }
        if out.len() >= 3 {
            let mut dx: Vec<f64> = out.iter().map(|p| p.actual.0 - p.nominal.0).collect();
            let mut dy: Vec<f64> = out.iter().map(|p| p.actual.1 - p.nominal.1).collect();
            offset = (par::median(&mut dx), par::median(&mut dy));
        }
    }
    (out, offset)
}

pub fn run(sci: &Frame, refr: &Frame, map: &mut Mapping, p: &Params) -> Registration {
    // The brightest stars first; fainter ones only if the bright are too few to pair.
    let ratio = refr.scale / sci.scale;
    let fw_ref = refr.found.fwhm;
    let tol = (0.5 * fw_ref).clamp(1.0, 4.0).max(0.5 * sci.found.fwhm / ratio);
    let mut best: Option<(Vec<Source>, Vec<Source>, Vec<Pair>, (f64, f64))> = None;
    for snr in [20.0, 10.0, 6.0] {
        let (a, b) = (clean_stars(sci, snr), clean_stars(refr, snr));
        let (found, offset) = pairs(map, &a, &b, p.search_px, tol);
        let enough = found.len() >= 25;
        if best.as_ref().is_none_or(|x| found.len() > x.2.len()) {
            best = Some((a, b, found, offset));
        }
        if enough {
            break;
        }
    }
    let (a, b, found, offset) = best.expect("one round");
    let mut reg = Registration {
        status: "failed",
        reason: None,
        pairs: vec![],
        used: 0,
        rejected: 0,
        order: 0,
        wcs_offset: (0.0, 0.0),
        wcs_offset_arcsec: 0.0,
        rms_before: f64::NAN,
        rms_after: f64::NAN,
        quadrants: 0,
        candidates_science: a.len(),
        candidates_reference: b.len(),
    };
    reg.wcs_offset = offset;
    reg.wcs_offset_arcsec = offset.0.hypot(offset.1) * refr.scale;
    let centre = ((sci.w as f64 - 1.0) / 2.0, (sci.h as f64 - 1.0) / 2.0);
    let half = (centre.0.max(1.0), centre.1.max(1.0));
    if found.len() < 3 {
        reg.reason = Some(format!(
            "{} clean stars of the science image and {} of the reference have fewer than three common stars within {:.1} reference pixels of one offset: the images may not overlap, or the WCS is off by more than the search",
            a.len(),
            b.len(),
            p.search_px
        ));
        if p.trust_wcs && found.len() < p.min_stars {
            reg.status = "wcs_only";
        }
        reg.pairs = found;
        return reg;
    }
    // The order that the stars can bear.
    let quad = |q: &Pair| usize::from(q.sx > centre.0) + 2 * usize::from(q.sy > centre.1);
    let mut seen = [false; 4];
    found.iter().for_each(|q| seen[quad(q)] = true);
    reg.quadrants = seen.iter().filter(|s| **s).count();
    let mut allowed = p.max_order.min(2);
    while allowed > 0 && (found.len() < [0, 12, 40][allowed] || reg.quadrants < [0, 3, 4][allowed]) {
        allowed -= 1;
    }
    // The lowest order that the stars do not ask to raise: a higher one must lower the scatter by more than 15%, or it only
    // adds noise at the places where there are no stars.
    let mut chosen: Option<(usize, Fit)> = None;
    for order in 0..=allowed {
        let Some(f) = fit(&found, order, centre, half) else { continue };
        let better = chosen.as_ref().is_none_or(|(_, c)| f.rms < 0.85 * c.rms && c.rms > 0.03);
        if better {
            chosen = Some((order, f));
        }
    }
    let Some((order, f)) = chosen else {
        reg.reason = Some("the offsets of the stars could not be fitted".into());
        reg.pairs = found;
        return reg;
    };
    let kept: Vec<Pair> = found.iter().zip(&f.used).filter(|(_, u)| **u).map(|(p, _)| p.clone()).collect();
    reg.rejected = found.len() - kept.len();
    reg.used = kept.len();
    reg.order = order;
    // Scatter in science pixels: the offsets are measured in reference pixels.
    let to_sci = ratio;
    reg.rms_after = f.rms * to_sci;
    let (mut dx, mut dy): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
    for q in &kept {
        dx.push(q.actual.0 - q.nominal.0 - offset.0);
        dy.push(q.actual.1 - q.nominal.1 - offset.1);
    }
    reg.rms_before =
        ((dx.iter().map(|v| v * v).sum::<f64>() + dy.iter().map(|v| v * v).sum::<f64>()) / kept.len() as f64 / 2.0)
            .sqrt()
            * to_sci;
    map.correction = Correction { order, centre, half, dx: f.coef[0].clone(), dy: f.coef[1].clone() };
    reg.pairs = kept;
    if reg.used < p.min_stars {
        if p.trust_wcs {
            map.correction = Correction::default();
            reg.status = "wcs_only";
            reg.reason = Some(format!(
                "{} in common, fewer than the {} needed: the WCS is used as it is, and its alignment is not verified",
                super::report::count(reg.used, "star"),
                p.min_stars
            ));
        } else {
            reg.reason = Some(format!(
                "only {} in common, fewer than the {} needed to verify the alignment (use --trust-wcs to go on with the WCS alone)",
                super::report::count(reg.used, "star"),
                p.min_stars
            ));
        }
        return reg;
    }
    reg.status = if reg.rms_after > 1.0 {
        reg.reason = Some(format!(
            "the stars do not agree after the fit: {:.2} science pixels of scatter, more than 1 pixel; subtraction would leave a residual at every star",
            reg.rms_after
        ));
        "failed"
    } else if reg.rms_after > 0.15 * sci.found.fwhm.max(2.0) || reg.quadrants < 3 {
        "degraded"
    } else {
        "ok"
    };
    reg
}

impl Registration {
    pub fn json(&self) -> Value {
        json!({
            "status": self.status,
            "reason": self.reason,
            "stars_in_common": self.pairs.len(),
            "stars_used": self.used,
            "stars_rejected": self.rejected,
            "science_stars_offered": self.candidates_science,
            "reference_stars_offered": self.candidates_reference,
            "polynomial_order": self.order,
            "wcs_offset_reference_pixels": [self.wcs_offset.0, self.wcs_offset.1],
            "wcs_offset_arcsec": self.wcs_offset_arcsec,
            "scatter_before_fit_science_pixels": self.rms_before,
            "scatter_after_fit_science_pixels": self.rms_after,
            "image_quadrants_with_stars": self.quadrants,
        })
    }
}

/// More pairs, fainter ones too, once the map is final: each science star and the reference star nearest to where the map says
/// it falls, within a tolerance, if neither has another candidate as near. They are for fitting a PSF kernel, which needs many
/// stars with no pixel missing, not for the alignment.
pub fn extra_pairs(sci: &Frame, refr: &Frame, map: &Mapping, least_snr: f64) -> Vec<Pair> {
    let a = clean_stars(sci, least_snr);
    let b = clean_stars(refr, least_snr);
    let tol = (0.4 * refr.found.fwhm).clamp(0.8, 3.0);
    let mut best_b: Vec<Option<(usize, f64)>> = vec![None; b.len()];
    let mut best_a: Vec<Option<(usize, f64)>> = vec![None; a.len()];
    let predicted: Vec<Option<(f64, f64)>> = a.iter().map(|s| map.at(s.x - 1.0, s.y - 1.0)).collect();
    for (i, p) in predicted.iter().enumerate() {
        let Some(p) = p else { continue };
        for (j, r) in b.iter().enumerate() {
            let d = (r.x - 1.0 - p.0).hypot(r.y - 1.0 - p.1);
            if d <= tol {
                if best_a[i].is_none_or(|(_, e)| d < e) {
                    best_a[i] = Some((j, d));
                }
                if best_b[j].is_none_or(|(_, e)| d < e) {
                    best_b[j] = Some((i, d));
                }
            }
        }
    }
    let mut out = vec![];
    for (i, m) in best_a.iter().enumerate() {
        let Some((j, _)) = m else { continue };
        if best_b[*j].is_some_and(|(k, _)| k == i) {
            out.push(Pair {
                sx: a[i].x - 1.0,
                sy: a[i].y - 1.0,
                nominal: map.nominal_at(a[i].x - 1.0, a[i].y - 1.0).unwrap_or((0.0, 0.0)),
                actual: (b[*j].x - 1.0, b[*j].y - 1.0),
                sci: a[i],
                refs: b[*j],
            });
        }
    }
    out.sort_by(|p, q| q.sci.flux.total_cmp(&p.sci.flux));
    out
}
