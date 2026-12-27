//! What is fixed (in the sky, or on the sensor) and what moves along a straight line at a steady rate.
use super::frames::{Det, Exposure, Fate};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub struct Params {
    /// How far a source may be from where a track puts it, in arcseconds
    pub tol: f64,
    /// How far a source may be from the same pixel of another exposure, in pixels, to be the same pixel
    pub pix_tol: f64,
    /// Least displacement over the whole set, in arcseconds, to call it a motion
    pub min_motion: f64,
    /// Arcseconds per second
    pub max_rate: f64,
    pub min_frames: usize,
    /// Most pairs of sources that are looked at
    pub budget: u64,
}

/// A line in the tangent plane: position at the time `tm` (seconds) and velocity (arcseconds per second).
#[derive(Debug, Clone)]
pub struct Fit {
    pub tm: f64,
    pub p: (f64, f64),
    pub v: (f64, f64),
    /// Scatter of the sources about the line (root mean square of the distance), arcseconds
    pub rms: f64,
    /// One sigma of a position, arcseconds: the scatter if it can be told, never less than the measuring error
    pub sigma_pos: f64,
    /// One sigma of each component of the velocity, arcseconds per second
    pub sigma_v: f64,
    pub n: usize,
}

impl Fit {
    pub fn at(&self, t: f64) -> (f64, f64) {
        (self.p.0 + self.v.0 * (t - self.tm), self.p.1 + self.v.1 * (t - self.tm))
    }
    pub fn rate(&self) -> f64 {
        self.v.0.hypot(self.v.1)
    }
}

/// Least squares of (time, east, north, error) against a line. Needs two different times.
pub fn fit_line(pts: &[(f64, f64, f64, f64)]) -> Option<Fit> {
    let n = pts.len();
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let tm = pts.iter().map(|p| p.0).sum::<f64>() / nf;
    let stt: f64 = pts.iter().map(|p| (p.0 - tm).powi(2)).sum();
    if stt <= 0.0 {
        return None;
    }
    let mean = |f: fn(&(f64, f64, f64, f64)) -> f64| pts.iter().map(f).sum::<f64>() / nf;
    let (mx, my) = (mean(|p| p.1), mean(|p| p.2));
    let vx = pts.iter().map(|p| (p.0 - tm) * (p.1 - mx)).sum::<f64>() / stt;
    let vy = pts.iter().map(|p| (p.0 - tm) * (p.2 - my)).sum::<f64>() / stt;
    let sum2: f64 =
        pts.iter().map(|p| (p.1 - mx - vx * (p.0 - tm)).powi(2) + (p.2 - my - vy * (p.0 - tm)).powi(2)).sum();
    let floor = (pts.iter().map(|p| p.3 * p.3).sum::<f64>() / nf).sqrt();
    let scatter = if n >= 3 { (sum2 / (2.0 * nf - 4.0)).sqrt() } else { 0.0 };
    let sigma_pos = scatter.max(floor);
    Some(Fit { tm, p: (mx, my), v: (vx, vy), rms: (sum2 / nf).sqrt(), sigma_pos, sigma_v: sigma_pos / stt.sqrt(), n })
}

// ---------------------------------------------------------------------------------------------------------------------
// Fixed things

/// A source this many times brighter than the fixed one that it sits on is not that fixed source.
pub const BRIGHTER: f64 = 3.0;

type Grid = HashMap<(i64, i64), Vec<usize>>;

fn cell_of(x: f64, y: f64, size: f64) -> (i64, i64) {
    ((x / size).floor() as i64, (y / size).floor() as i64)
}

fn build(ids: &[usize], size: f64, at: impl Fn(usize) -> (f64, f64)) -> Grid {
    let mut g = Grid::new();
    for &i in ids {
        let (x, y) = at(i);
        g.entry(cell_of(x, y, size)).or_default().push(i);
    }
    g
}

/// Ids in the cells that touch the circle of radius `r` about (x, y).
fn near<'a>(g: &'a Grid, x: f64, y: f64, r: f64, size: f64) -> impl Iterator<Item = usize> + 'a {
    let (c0, c1) = (cell_of(x - r, y - r, size), cell_of(x + r, y + r, size));
    (c0.0..=c1.0).flat_map(move |i| (c0.1..=c1.1).map(move |j| (i, j))).filter_map(|c| g.get(&c)).flatten().copied()
}

/// A source that is in the same place of the sky in most of the exposures that cover it does not move.
/// Returns how many were marked.
pub fn mark_static(ex: &[Exposure], all: &mut [Det], by: &[Vec<usize>], p: &Params) -> usize {
    mark_static_in(ex, all, by, p, |_| true)
}

pub(crate) fn mark_static_in(
    ex: &[Exposure],
    all: &mut [Det],
    by: &[Vec<usize>],
    p: &Params,
    eligible: impl Fn(usize) -> bool,
) -> usize {
    let grids: Vec<Grid> = by
        .iter()
        .map(|ids| {
            build(&ids.iter().copied().filter(|i| all[*i].fate == Fate::Free).collect::<Vec<_>>(), p.tol, |i| {
                (all[i].xi, all[i].eta)
            })
        })
        .collect();
    let mut found = vec![];
    for (f, ids) in by.iter().enumerate() {
        for &i in ids.iter().filter(|i| all[**i].fate == Fate::Free) {
            let d = &all[i];
            let (mut covered, mut matched) = (0usize, 0usize);
            let mut fluxes: Vec<f64> = vec![];
            for (g, other) in ex.iter().enumerate().filter(|(g, _)| *g != f) {
                if !eligible(g) || !other.covers(d.ra, d.dec, 0.0) {
                    continue;
                }
                covered += 1;
                let hit = near(&grids[g], d.xi, d.eta, p.tol, p.tol)
                    .filter(|j| (all[*j].xi - d.xi).hypot(all[*j].eta - d.eta) <= p.tol)
                    .min_by(|a, b| {
                        let da = (all[*a].xi - d.xi).hypot(all[*a].eta - d.eta);
                        let db = (all[*b].xi - d.xi).hypot(all[*b].eta - d.eta);
                        da.total_cmp(&db)
                    });
                if let Some(j) = hit {
                    matched += 1;
                    fluxes.push(all[j].flux);
                }
            }
            if matched >= 1 && (matched + 1) as f64 >= 0.6 * (covered + 1) as f64 {
                // Much brighter than what is there in the other exposures: something has come over a fixed source
                fluxes.sort_by(f64::total_cmp);
                let usual = fluxes[fluxes.len() / 2];
                if usual > 0.0 && d.flux > BRIGHTER * usual {
                    continue;
                }
                found.push(i);
            }
        }
    }
    for &i in &found {
        all[i].fate = Fate::Static;
    }
    found.len()
}

#[derive(Debug, Clone)]
pub struct DefectItem {
    pub kind: &'static str,
    pub ids: Vec<usize>,
    pub evidence: String,
}

#[derive(Debug, Default)]
pub struct Defects {
    /// Could any source be told apart as sensor or sky?
    pub evaluated: bool,
    pub reason: String,
    /// Most that the sky position of a source moved on the sensor between two exposures, in pixels
    pub largest_shift_px: f64,
    /// Pairs of exposures whose pointings differ by more than 3 pixel tolerances, and all the pairs there are
    pub pairs_apart: usize,
    pub pairs_total: usize,
    pub items: Vec<DefectItem>,
}

/// Sources that stay in the same pixel of the sensor while the telescope moves are defects, not sky. This needs the
/// pixels of the original exposures: if the exposures are aligned, a sky repeat and a pixel repeat are the same thing.
fn width_of(ex: &[Exposure], axis: usize) -> f64 {
    ex.iter().map(|e| if axis == 0 { e.image.width } else { e.image.height }).fold(f64::MAX, f64::min)
}

pub fn mark_defects(ex: &[Exposure], all: &mut [Det], by: &[Vec<usize>], p: &Params) -> Defects {
    let mut out = Defects::default();
    let grids: Vec<Grid> = by.iter().map(|ids| build(ids, p.pix_tol.max(0.5), |i| (all[i].x, all[i].y))).collect();
    let apart = 3.0 * p.pix_tol;
    let mut flagged: Vec<(Vec<usize>, String)> = vec![];
    let mut taken: HashSet<usize> = HashSet::new();
    let mut shifts: Vec<f64> = vec![];
    let mut pairs: HashSet<(usize, usize)> = HashSet::new();
    for (f, ids) in by.iter().enumerate() {
        for &i in ids {
            if taken.contains(&i) {
                continue;
            }
            let d = &all[i];
            let (mut evaluable, mut repeats, mut moved) = (0usize, vec![i], 0.0f64);
            for (g, other) in ex.iter().enumerate().filter(|(g, _)| *g != f) {
                let Some((qx, qy)) = other.image.sky().to_pixel(d.ra, d.dec) else { continue };
                // Where a thing fixed in the sky would be in the other exposure, and whether the sensor has a pixel there
                let inside = qx >= 0.5 && qy >= 0.5 && qx <= other.image.width + 0.5 && qy <= other.image.height + 0.5;
                let shift = (qx - d.x).hypot(qy - d.y);
                if !inside || shift.partial_cmp(&apart) != Some(std::cmp::Ordering::Greater) {
                    continue;
                }
                evaluable += 1;
                shifts.push(shift);
                pairs.insert((f.min(g), f.max(g)));
                let hit = near(&grids[g], d.x, d.y, p.pix_tol, p.pix_tol.max(0.5))
                    .filter(|j| (all[*j].x - d.x).hypot(all[*j].y - d.y) <= p.pix_tol)
                    .min_by(|a, b| {
                        let da = (all[*a].x - d.x).hypot(all[*a].y - d.y);
                        let db = (all[*b].x - d.x).hypot(all[*b].y - d.y);
                        da.total_cmp(&db)
                    });
                if let Some(j) = hit {
                    repeats.push(j);
                    moved = moved.max(shift * other.scale);
                }
            }
            if evaluable > 0 {
                out.evaluated = true;
            }
            // Two sources in one pixel are common by chance in a crowded field; three exposures are not
            if repeats.len() >= 3 {
                let frames: Vec<String> = repeats.iter().map(|j| format!("{}", all[*j].frame + 1)).collect();
                let evidence = format!(
                    "the same pixel (x = {:.1}, y = {:.1}, within {:.1} px) has a source in exposures {}, while the pointing moved \
                     it on the sky by up to {:.1} arcsec between them",
                    d.x,
                    d.y,
                    p.pix_tol,
                    frames.join(", "),
                    moved
                );
                taken.extend(repeats.iter().copied());
                flagged.push((repeats, evidence));
            }
        }
    }
    out.largest_shift_px = shifts.iter().copied().fold(0.0, f64::max);
    out.pairs_apart = pairs.len();
    out.pairs_total = ex.len() * ex.len().saturating_sub(1) / 2;
    for (ids, evidence) in flagged {
        out.items.push(DefectItem { kind: "fixed_pixel", ids, evidence });
    }
    // Columns and rows: several sources on the same line of the sensor, in two or more exposures
    for (axis, kind) in [(0usize, "hot_column"), (1, "hot_row")] {
        let key = |d: &Det| if axis == 0 { d.x } else { d.y };
        let along = |d: &Det| if axis == 0 { d.y } else { d.x };
        let mut groups: Vec<Vec<Vec<usize>>> = vec![]; // by exposure: groups of ids on one line
        for ids in by {
            let mut v: Vec<usize> = ids.iter().copied().filter(|i| !taken.contains(i)).collect();
            v.sort_by(|a, b| key(&all[*a]).total_cmp(&key(&all[*b])));
            let mut gs: Vec<Vec<usize>> = vec![];
            let mut k = 0;
            while k < v.len() {
                let mut e = k + 1;
                while e < v.len() && key(&all[v[e]]) - key(&all[v[k]]) <= 0.6 {
                    e += 1;
                }
                let g = &v[k..e];
                let (lo, hi) =
                    g.iter().fold((f64::MAX, f64::MIN), |a, i| (a.0.min(along(&all[*i])), a.1.max(along(&all[*i]))));
                // Many more sources on one line than chance puts there (the mean is per line of 1.2 pixels)
                let mean = v.len() as f64 * 1.2 / width_of(ex, axis).max(1.0);
                if g.len() as f64 >= (5.0f64).max(mean + 5.0 * mean.sqrt() + 1.0) && hi - lo >= 20.0 {
                    gs.push(g.to_vec());
                }
                k = e;
            }
            groups.push(gs);
        }
        for f in 0..by.len() {
            for g in &groups[f] {
                if g.iter().any(|i| taken.contains(i)) {
                    continue;
                }
                let line = g.iter().map(|i| key(&all[*i])).sum::<f64>() / g.len() as f64;
                let mut together = g.clone();
                let mut frames = vec![f];
                for h in (0..by.len()).filter(|h| *h != f) {
                    // The line must also be a line in the sky that moves: the same sources would be elsewhere
                    let moved = {
                        let q: Vec<f64> = g
                            .iter()
                            .filter_map(|i| {
                                let d = &all[*i];
                                ex[h]
                                    .image
                                    .sky()
                                    .to_pixel(d.ra, d.dec)
                                    .map(|(qx, qy)| if axis == 0 { qx - d.x } else { qy - d.y })
                            })
                            .collect();
                        !q.is_empty() && (q.iter().sum::<f64>() / q.len() as f64).abs() > 3.0 * 0.6
                    };
                    if !moved {
                        continue;
                    }
                    if let Some(o) = groups[h].iter().find(|o| {
                        (o.iter().map(|i| key(&all[*i])).sum::<f64>() / o.len() as f64 - line).abs() <= 0.6
                            && !o.iter().any(|i| taken.contains(i))
                    }) {
                        together.extend(o.iter().copied());
                        frames.push(h);
                    }
                }
                if frames.len() >= 2 {
                    out.evaluated = true;
                    let evidence = format!(
                        "{} sources lie on {} {:.1} of the sensor in each of exposures {}, which also moved on the sky",
                        g.len(),
                        if axis == 0 { "the column x =" } else { "the row y =" },
                        line,
                        frames.iter().map(|f| (f + 1).to_string()).collect::<Vec<_>>().join(", ")
                    );
                    taken.extend(together.iter().copied());
                    out.items.push(DefectItem { kind, ids: together, evidence });
                }
            }
        }
    }
    for item in &out.items {
        for i in &item.ids {
            all[*i].fate = Fate::Defect(item.kind);
        }
    }
    out.reason = if out.evaluated {
        format!(
            "{} of the {} pairs of exposures point far enough apart (more than {:.1} px, up to {:.1} px) to tell the sensor from the sky",
            out.pairs_apart, out.pairs_total, apart, out.largest_shift_px
        )
    } else {
        format!(
            "the exposures point at the same place within {:.1} px (or are aligned): a source fixed on the sensor cannot be told \
             from one fixed in the sky, so fixed pixels are not separated here",
            out.largest_shift_px.max(apart)
        )
    };
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// Moving things

#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub id: usize,
    /// Position in the list of times
    pub slot: usize,
    pub xi: f64,
    pub eta: f64,
    pub err: f64,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub members: Vec<usize>,
    pub fit: Fit,
    /// Other tracks that share a source with this one but not all of them: (exposures that they have, scatter)
    pub competing: Vec<(usize, f64)>,
    /// Slots where more than one source is within tolerance of the line: (slot, how many)
    pub crowded: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub struct Search {
    pub tracks: Vec<Track>,
    pub pairs: u64,
    /// False if the budget of pairs ended the search
    pub complete: bool,
}

/// Straight lines through at least `min_frames` exposures. `times` has the seconds of each slot, in order.
pub fn search(points: &[Point], times: &[f64], p: &Params) -> Search {
    let slots = times.len();
    let mut by: Vec<Vec<usize>> = vec![vec![]; slots];
    for (k, pt) in points.iter().enumerate() {
        by[pt.slot].push(k);
    }
    let grids: Vec<Grid> = by.iter().map(|ids| build(ids, p.tol, |k| (points[k].xi, points[k].eta))).collect();
    let mut seen: HashSet<Vec<usize>> = HashSet::new();
    let mut pairs_done: HashSet<(usize, usize)> = HashSet::new();
    let mut found: Vec<Track> = vec![];
    let (mut visited, mut complete) = (0u64, true);
    let fit_of = |members: &[usize]| {
        let v: Vec<_> =
            members.iter().map(|k| (times[points[*k].slot], points[*k].xi, points[*k].eta, points[*k].err)).collect();
        fit_line(&v)
    };
    // The nearest source of a slot within `r` of a position, unless it is the slot of `skip`
    let nearest = |slot: usize, x: f64, y: f64, r: f64| {
        // Two close times followed by another night can give an enormous
        // extrapolation circle. Scanning the actual points bounds the work.
        let scan = (2. * r / p.tol).powi(2) > by[slot].len().max(64) as f64;
        let cells = (!scan).then(|| near(&grids[slot], x, y, r, p.tol)).into_iter().flatten();
        let direct = scan.then(|| by[slot].iter().copied()).into_iter().flatten();
        cells
            .chain(direct)
            .map(|k| (k, (points[k].xi - x).hypot(points[k].eta - y)))
            .filter(|(_, d)| *d <= r)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|a| a.0)
    };
    'seeds: for i in 0..slots {
        for j in i + 1..slots {
            let dt = times[j] - times[i];
            if dt <= 0.0 {
                continue;
            }
            let reach = p.max_rate * dt;
            let brute = (2.0 * reach / p.tol).powi(2) > by[j].len() as f64;
            for &a in &by[i] {
                let pa = points[a];
                let candidates: Vec<usize> =
                    if brute { by[j].clone() } else { near(&grids[j], pa.xi, pa.eta, reach, p.tol).collect() };
                for b in candidates {
                    visited += 1;
                    if visited > p.budget {
                        complete = false;
                        break 'seeds;
                    }
                    let pb = points[b];
                    let dist = (pb.xi - pa.xi).hypot(pb.eta - pa.eta);
                    if dist > reach || pairs_done.contains(&(a, b)) {
                        continue;
                    }
                    let v = ((pb.xi - pa.xi) / dt, (pb.eta - pa.eta) / dt);
                    let mut members = vec![a, b];
                    for k in (0..slots).filter(|k| *k != i && *k != j) {
                        let ahead = times[k] - times[i];
                        let extra = if times[k] < times[i] {
                            (times[i] - times[k]) / dt
                        } else if times[k] > times[j] {
                            (times[k] - times[j]) / dt
                        } else {
                            0.0
                        };
                        if let Some(c) = nearest(k, pa.xi + v.0 * ahead, pa.eta + v.1 * ahead, p.tol * (1.0 + extra)) {
                            members.push(c);
                        }
                    }
                    if members.len() < p.min_frames {
                        continue;
                    }
                    // Refit, and take the nearest source of each slot to the line, a few times
                    let mut fit = fit_of(&members);
                    for _ in 0..4 {
                        let Some(f) = fit.clone() else { break };
                        let mut next: Vec<usize> = vec![];
                        for (s, t) in times.iter().enumerate() {
                            let (x, y) = f.at(*t);
                            if let Some(c) = nearest(s, x, y, p.tol) {
                                next.push(c);
                            }
                        }
                        next.sort_unstable();
                        let mut old = members.clone();
                        old.sort_unstable();
                        if next == old || next.len() < 3 {
                            members = next;
                            fit = fit_of(&members);
                            break;
                        }
                        members = next;
                        fit = fit_of(&members);
                    }
                    let Some(fit) = fit else { continue };
                    members.sort_unstable();
                    members.dedup();
                    if members.len() < p.min_frames
                        || members.iter().map(|k| points[*k].slot).collect::<HashSet<_>>().len() != members.len()
                    {
                        continue;
                    }
                    let (first, last) = members.iter().fold((f64::MAX, f64::MIN), |m, k| {
                        let t = times[points[*k].slot];
                        (m.0.min(t), m.1.max(t))
                    });
                    if fit.rate() * (last - first) < p.min_motion
                        || fit.rms > 0.5 * p.tol
                        || fit.rate() > p.max_rate * 1.0001
                    {
                        continue;
                    }
                    let ids: Vec<usize> = members.clone();
                    for x in &ids {
                        for y in &ids {
                            if x < y {
                                pairs_done.insert((*x, *y));
                            }
                        }
                    }
                    if seen.insert(ids) {
                        found.push(Track { members, fit, competing: vec![], crowded: vec![] });
                    }
                }
            }
        }
    }
    // The best ones first; each source belongs to one track. A rival that has a source of its own is kept as a doubt.
    found.sort_by(|a, b| b.members.len().cmp(&a.members.len()).then(a.fit.rms.total_cmp(&b.fit.rms)));
    let mut accepted: Vec<Track> = vec![];
    let mut owner: HashMap<usize, usize> = HashMap::new();
    for t in found {
        let shared: HashSet<usize> = t.members.iter().filter_map(|m| owner.get(m).copied()).collect();
        if shared.is_empty() {
            for m in &t.members {
                owner.insert(*m, accepted.len());
            }
            accepted.push(t);
            continue;
        }
        // Two real objects can meet in one blended source: then each has enough sources of its own, and each is ambiguous
        let own: Vec<usize> = t.members.iter().copied().filter(|m| !owner.contains_key(m)).collect();
        if own.len() >= p.min_frames && own.len() >= 3 {
            let me = accepted.len();
            let mut t = t;
            for s in &shared {
                t.competing.push((accepted[*s].members.len(), accepted[*s].fit.rms));
                accepted[*s].competing.push((t.members.len(), t.fit.rms));
            }
            for m in &own {
                owner.insert(*m, me);
            }
            accepted.push(t);
            continue;
        }
        for s in shared {
            // A rival differs in one source only: another source fits one exposure as well
            let differs = t.members.iter().filter(|m| !accepted[s].members.contains(m)).count();
            if differs == 1 && t.members.len() == accepted[s].members.len() {
                accepted[s].competing.push((t.members.len(), t.fit.rms));
            }
        }
    }
    for t in &mut accepted {
        for s in 0..slots {
            let (x, y) = t.fit.at(times[s]);
            let n = near(&grids[s], x, y, p.tol, p.tol)
                .filter(|k| (points[*k].xi - x).hypot(points[*k].eta - y) <= p.tol)
                .count();
            if n >= 2 {
                t.crowded.push((s, n));
            }
        }
    }
    Search { tracks: accepted, pairs: visited, complete }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(id: usize, slot: usize, x: f64, y: f64) -> Point {
        Point { id, slot, xi: x, eta: y, err: 0.1 }
    }

    fn params() -> Params {
        Params { tol: 2.0, pix_tol: 1.0, min_motion: 4.0, max_rate: 1.0, min_frames: 3, budget: 10_000_000 }
    }

    #[test]
    fn a_line_is_fitted_with_its_velocity() {
        let pts: Vec<_> = (0..5)
            .map(|i| (i as f64 * 100.0, 10.0 + 0.05 * i as f64 * 100.0, -3.0 + 0.02 * i as f64 * 100.0, 0.1))
            .collect();
        let f = fit_line(&pts).unwrap();
        assert!((f.v.0 - 0.05).abs() < 1e-12 && (f.v.1 - 0.02).abs() < 1e-12 && f.rms < 1e-9);
        assert!(fit_line(&[(1.0, 0.0, 0.0, 1.0), (1.0, 5.0, 5.0, 1.0)]).is_none());
    }

    #[test]
    fn a_track_with_a_missing_exposure_is_found_and_a_pair_is_not() {
        let times = [0.0, 100.0, 200.0, 300.0, 400.0];
        let mut pts = vec![];
        for (s, t) in times.iter().enumerate() {
            if s != 2 {
                pts.push(pt(pts.len(), s, 0.05 * t, 0.02 * t));
            }
        }
        let r = search(&pts, &times, &params());
        assert_eq!(r.tracks.len(), 1);
        assert_eq!(r.tracks[0].members.len(), 4);
        let r = search(&pts[..2], &times, &params());
        assert!(r.tracks.is_empty(), "two points always make a line, and that is not a track");
    }

    #[test]
    fn a_track_that_goes_nowhere_is_not_a_motion() {
        let times = [0.0, 100.0, 200.0];
        let pts: Vec<_> = (0..3).map(|s| pt(s, s, 0.001 * s as f64, 0.0)).collect();
        assert!(search(&pts, &times, &params()).tracks.is_empty());
    }

    #[test]
    fn two_lines_that_cross_leave_a_doubt() {
        let times = [0.0, 100.0, 200.0, 300.0, 400.0];
        let mut pts = vec![];
        for (s, t) in times.iter().enumerate() {
            let t = *t;
            // They meet at t = 200, 0.5 arcsec apart
            pts.push(pt(pts.len(), s, 0.05 * (t - 200.0), 0.05 * (t - 200.0)));
            pts.push(pt(pts.len(), s, 0.05 * (t - 200.0) + 0.5, -0.05 * (t - 200.0)));
        }
        let r = search(&pts, &times, &params());
        assert!(!r.tracks.is_empty());
        assert!(r.tracks.iter().any(|t| !t.crowded.is_empty()), "{:?}", r.tracks);
    }

    #[test]
    fn a_short_pair_and_a_distant_epoch_have_a_bounded_search() {
        let v = [pt(0, 0, 0., 0.), pt(1, 1, 1., 0.), pt(2, 2, 1e7, 0.)];
        let f = search(&v, &[0., 1., 1e7], &Params { max_rate: 2., ..params() });
        assert!(f.complete);
        assert_eq!(f.tracks.len(), 1);
    }

    #[test]
    fn a_budget_that_is_too_small_says_so() {
        let times = [0.0, 100.0, 200.0];
        let pts: Vec<_> = (0..60).map(|k| pt(k, k % 3, k as f64, 0.0)).collect();
        let r = search(&pts, &times, &Params { budget: 10, ..params() });
        assert!(!r.complete);
    }
}
