//! Exact square-drop overlap for translations on parallel detector grids.
//! The inverse footprint is at most one original pixel along either axis,
//! so one output pixel intersects at most four input pixels per exposure.
use super::fitsout;
use crabfits::Sky;

// The sampled warp used by ordinary stacking stores f32 positions. A
// detector drop exactly on an output edge must not create spurious votes
// on its far side, so measure the translation directly in double precision.
pub(super) fn translation(from: &Sky, to: &Sky, w: usize, h: usize) -> Result<[f64; 2], String> {
    let d = |x: f64, y: f64| {
        let (ra, dec) = from.to_sky(x + 1., y + 1.);
        to.to_pixel(ra, dec).map(|(u, v)| [x + 1. - u, y + 1. - v]).ok_or("no WCS mapping for a drizzle control point")
    };
    let centre = d((w - 1) as f64 / 2., (h - 1) as f64 / 2.)?;
    for j in 0..=8 {
        for i in 0..=8 {
            let at = d(i as f64 * (w - 1) as f64 / 8., j as f64 * (h - 1) as f64 / 8.)?;
            let delta = (at[0] - centre[0]).hypot(at[1] - centre[1]);
            if !delta.is_finite() || delta > 0.01 {
                return Err(
                    "drizzle needs translations. WCS rotation, distortion or scale change exceeds 0.01 pixel".into()
                );
            }
        }
    }
    Ok(centre.map(|s| if (s - s.round()).abs() < 1e-5 { s.round() } else { s }))
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub(super) scale: usize,
    pub(super) side: f64,
}

// The coordinate origin for this calculation is the outer detector edge.
fn overlap(k: usize, s: f64, shift: f64, side: f64, len: usize) -> [(usize, f64); 2] {
    let start = k as f64 / s - shift;
    let end = (k + 1) as f64 / s - shift;
    let first = start.floor().max(0.) as usize;
    [first, first.saturating_add(1)].map(|i| {
        if i >= len {
            return (0, 0.);
        }
        let mid = i as f64 + 0.5;
        let width = (end.min(mid + 0.5 * side) - start.max(mid - 0.5 * side)).max(0.);
        (i, if width < 1e-8 { 0. } else { width })
    })
}

impl Grid {
    /// Mean intensity in an output pixel and fraction of a detector drop.
    /// All overlapping samples from a single exposure have a single vote.
    #[inline]
    pub(super) fn sample(self, p: &[f32], w: usize, xy: [usize; 2], shift: [f64; 2]) -> (f64, f64) {
        let scale = self.scale as f64;
        let xs = overlap(xy[0], scale, shift[0], self.side, w);
        let ys = overlap(xy[1], scale, shift[1], self.side, p.len() / w);
        let (mut value, mut area) = (0., 0.);
        for (y, dy) in ys {
            if dy == 0. {
                continue;
            }
            for (x, dx) in xs {
                let v = f64::from(p[y * w + x]);
                if dx != 0. && v.is_finite() {
                    let a = dx * dy;
                    value += v * a;
                    area += a;
                }
            }
        }
        if area > 0. { (value / area, area / self.side.powi(2)) } else { (f64::NAN, 0.) }
    }

    pub(super) fn rescale(self, cards: &mut [fitsout::Card]) {
        // In FITS centres start at 1. Pixel edges start at 0.5. SIP
        // coefficients are expressed in pixel powers about CRPIX.
        let s = self.scale as f64;
        for c in cards {
            let Some(fitsout::Value::Float(v)) = c.value.as_mut() else { continue };
            match c.key.as_str() {
                "CRPIX1" | "CRPIX2" => *v = (*v - 0.5) * s + 0.5,
                "CD1_1" | "CD1_2" | "CD2_1" | "CD2_2" | "CDELT1" | "CDELT2" => *v /= s,
                "A_DMAX" | "B_DMAX" => *v *= s,
                key => {
                    let mut parts = key.split('_');
                    if matches!(parts.next(), Some("A" | "B" | "AP" | "BP"))
                        && let (Some(a), Some(b)) = (
                            parts.next().and_then(|n| n.parse::<u8>().ok()),
                            parts.next().and_then(|n| n.parse::<u8>().ok()),
                        )
                    {
                        *v *= s.powi(1 - i32::from(a) - i32::from(b));
                    }
                }
            }
        }
    }
}

pub(super) fn phases(shifts: &[[f64; 2]]) -> (usize, bool) {
    // Translation phases are periodic in detector pixels. Opposite sides
    // of an integer are part of the same phase within the stated tolerance.
    let mut list = vec![];
    let fraction = |d: f64| (d - d.round()).abs();
    for &p in shifts {
        if !list.iter().any(|q: &[f64; 2]| fraction(p[0] - q[0]).hypot(fraction(p[1] - q[1])) < 0.05) {
            list.push(p);
        }
    }
    let spread = |axis: usize| list.iter().any(|p| fraction(p[axis] - list[0][axis]) >= 0.05);
    (list.len(), spread(0) && spread(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flux_and_weight_of_one_drop_are_conserved() {
        for s in 2..=4 {
            for side in [0.2, 0.61, 1.] {
                let grid = Grid { scale: s, side };
                let mut pixels = [f32::NAN; 25];
                pixels[12] = 29.;
                for shift in [[0., 0.], [-0.22, 0.49], [0.61, -1.2]] {
                    let mut weight = 0.;
                    for y in 0..5 * s {
                        for x in 0..5 * s {
                            let (v, w) = grid.sample(&pixels, 5, [x, y], shift);
                            if w > 0. {
                                assert!((v - 29.).abs() < 1e-7);
                            }
                            weight += w;
                        }
                    }
                    assert!((weight - 1.).abs() < 1e-7);
                }
            }
        }
    }
    #[test]
    fn offset_diversity_is_periodic() {
        assert_eq!(phases(&[[0., 0.], [1., -2.], [-0.01, 1.]]), (1, false));
        assert_eq!(phases(&[[0., 0.], [0.4, 0.], [1., -0.45]]), (3, true));
    }
}
