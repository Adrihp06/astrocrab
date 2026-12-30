//! A deterministic triangle search. The target WCS is never a prior.
//! The vertex opposite each side, ordered by side length, is invariant
//! to rotation and reflection. Area signs recover both possible parities.
use super::geometry::*;
use std::collections::{BTreeSet, HashMap};

const EPS: f64 = 0.012;
const MAX_COMPARISONS: usize = 2_000_000;

#[derive(Clone, Copy)]
struct Triangle {
    vertices: [P; 3],
    ratios: P,
}

fn triangles(points: &[P], bright: usize, depths: &[usize], neighbours: usize) -> Vec<Triangle> {
    let mut keys = BTreeSet::new();
    for i in 0..points.len().min(bright) {
        for j in 0..i {
            for k in 0..j {
                keys.insert([k, j, i]);
            }
        }
    }
    // Vary the depth before finding neighbours. Faint training detections
    // can supply the only common triangles in a partial overlap. A shallow
    // search still helps if the reference stops at the brighter stars.
    // The ordered set counts each triplet only once across all depths.
    for &depth in depths {
        let p = &points[..points.len().min(depth)];
        for (i, &centre) in p.iter().enumerate() {
            let mut closest: Vec<_> =
                p.iter().enumerate().filter(|(j, _)| *j != i).map(|(j, &q)| (sq(sub(q, centre)), j)).collect();
            closest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for j in 0..closest.len().min(neighbours) {
                for k in 0..j {
                    let mut key = [i, closest[j].1, closest[k].1];
                    key.sort_unstable();
                    keys.insert(key);
                }
            }
        }
        if depth >= points.len() {
            break;
        }
    }
    keys.into_iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| points[i]);
            let mut sides = [(sq(sub(b, c)), a), (sq(sub(a, c)), b), (sq(sub(a, b)), c)];
            sides.sort_by(|x, y| x.0.total_cmp(&y.0));
            let [(short, a), (middle, b), (long, c)] = sides;
            if short <= 0.04 * long || cross(sub(a, c), sub(b, c)).abs() < 0.14 * long {
                return None;
            }
            let ratios = [(short / long).sqrt(), (middle / long).sqrt()];
            Some(Triangle { vertices: [a, b, c], ratios })
        })
        .collect()
}

fn transform([a, b, c]: [P; 3], [u, v, w]: [P; 3]) -> Plate {
    let ([x, y], [s, t]) = (sub(b, a), sub(c, a));
    let (p, q) = (sub(v, u), sub(w, u));
    let k = 1. / (x * t - y * s);
    let b = mul(sub(mul(p, t), mul(q, y)), k);
    let c = mul(sub(mul(q, x), mul(p, s)), k);
    let a = sub(u, add(mul(b, a[0]), mul(c, a[1])));
    Plate([a, b, c, [0.; 2], [0.; 2], [0.; 2]])
}

fn bin([a, b]: P) -> [i32; 2] {
    [(a / EPS) as i32, (b / EPS) as i32]
}

pub(super) fn seeds(target: &[P], reference: &[P], half: P) -> Result<Vec<Plate>, String> {
    let mut index: HashMap<_, Vec<Triangle>> = HashMap::new();
    for tri in triangles(reference, 52, &[640], 9) {
        index.entry(bin(tri.ratios)).or_default().push(tri);
    }
    // Triangle seeds are affine. Keeping only their three nonzero
    // coefficients limits the memory used by singleton voting bins.
    let mut votes: HashMap<_, (usize, [P; 3])> = HashMap::new();
    let mut attempts = 0;
    for t in triangles(target, 25, &[84, target.len()], 7) {
        let [x, y] = bin(t.ratios);
        for i in x - 1..=x + 1 {
            for j in y - 1..=y + 1 {
                let Some(candidates) = index.get(&[i, j]) else { continue };
                for r in candidates {
                    if sub(t.ratios, r.ratios).iter().any(|d| d.abs() > EPS) {
                        continue;
                    }
                    attempts += 1;
                    if attempts > MAX_COMPARISONS {
                        return Err(
                            "Too many similar triangles to test safely. Supply a sparser local reference field".into(),
                        );
                    }
                    let model = transform(t.vertices, r.vertices);
                    if !model.plausible(half) {
                        continue;
                    }
                    // Vote in translation, log scale, orientation and parity.
                    // Quantize the scale before choosing a bin for translation.
                    let [a, b, c, ..] = model.0;
                    let log_scale = (model.scale().ln() * 50.).round();
                    let delta = (log_scale / 50.).exp() * sq(half).sqrt() * 0.02;
                    let key = [
                        (a[0] / delta).round() as i32,
                        (a[1] / delta).round() as i32,
                        log_scale as i32,
                        (b[1].atan2(b[0]) * 50.).round() as i32,
                        cross(b, c).signum() as i32,
                    ];
                    let (n, sum) = votes.entry(key).or_default();
                    *n += 1;
                    for (total, term) in sum.iter_mut().zip([a, b, c]) {
                        *total = add(*total, term);
                    }
                }
            }
        }
    }
    let mut best: Vec<_> = votes.into_iter().filter(|(_, (n, _))| *n >= 2).collect();
    best.sort_unstable_by_key(|(key, (n, _))| (std::cmp::Reverse(*n), *key));
    if best.len() > 128 && best[128].1.0 * 2 >= best[0].1.0 {
        return Err("Ambiguous repeated star patterns. No unique plate was established".into());
    }
    Ok(best
        .into_iter()
        .take(128)
        .map(|(_, (n, sum))| {
            let [a, b, c] = sum.map(|v| mul(v, 1. / n as f64));
            Plate([a, b, c, [0.; 2], [0.; 2], [0.; 2]])
        })
        .collect())
}
