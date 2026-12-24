//! Which galaxy does a new light belong to? Distances are measured in radii of each galaxy, towards the
//! light (directional light radius: Sullivan et al. 2006, Gupta et al. 2016). Pure: no network, no disk.
use crate::geo::Position;
use serde::Serialize;

/// Farther than this many radii, a galaxy is not a host.
const REACH: f64 = 3.0;
/// The best one must be this close, and this many times closer than the next, to be sure.
const SURE: f64 = 1.5;
const MARGIN: f64 = 2.0;
/// Radius given to galaxies that nobody measured.
const UNKNOWN_RADIUS: f64 = 4.0;

/// Galaxies listed by this many sources are real ones, whole.
const WELL_KNOWN: usize = 3;

/// Apparent ellipse of a galaxy.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Shape {
    /// Semi-major axis in arcseconds, out to where the galaxy fades into the sky
    pub radius_arcsec: f64,
    /// Minor axis over major axis
    pub axis_ratio: f64,
    /// Degrees from north to east, when known
    pub angle: Option<f64>,
}

impl Shape {
    /// Radius of the ellipse towards a direction. Without an angle, that of a circle of the same area.
    fn towards(&self, direction: f64) -> f64 {
        let (a, q) = (self.radius_arcsec, self.axis_ratio.clamp(0.1, 1.0));
        match self.angle {
            Some(angle) => {
                let (s, c) = (direction - angle).to_radians().sin_cos();
                a * q / (q * q * c * c + s * s).sqrt()
            }
            None => a * q.sqrt(),
        }
    }
}

/// A galaxy as one source gives it.
#[derive(Debug, Clone)]
pub struct Galaxy {
    pub source: String,
    pub name: String,
    pub pos: Position,
    pub shape: Option<Shape>,
    pub redshift: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Host {
    pub name: String,
    pub sources: Vec<String>,
    pub position: Position,
    pub shape: Option<Shape>,
    pub redshift: Option<f64>,
    pub separation_arcsec: f64,
    /// Projected on the sky, at the distance given by the redshift
    pub separation_kpc: Option<f64>,
    /// Separation in radii of the galaxy; below 1, inside its disc
    pub radii: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Best {
    #[serde(flatten)]
    pub host: Host,
    /// No other galaxy competes
    pub sure: bool,
}

/// Angular size distance over flat space (H0 = 70, matter 0.3), as kiloparsecs per arcsecond.
/// Too close, the redshift says more about the motion of the galaxy than about its distance.
fn kpc_per_arcsec(z: f64) -> Option<f64> {
    if !(0.003..10.0).contains(&z) {
        return None;
    }
    let steps = 200;
    let h = z / f64::from(steps);
    let f = |x: f64| 1.0 / (0.3 * (1.0 + x).powi(3) + 0.7).sqrt();
    let sum: f64 = (0..steps).map(|i| f((f64::from(i) + 0.5) * h) * h).sum();
    let mpc = 299_792.458 / 70.0 * sum / (1.0 + z);
    Some(mpc * 1000.0 * (1.0_f64 / 3600.0).to_radians())
}

fn measured(g: &Galaxy, pos: Position) -> Host {
    let separation = g.pos.separation(&pos);
    let shape = g.shape.unwrap_or(Shape { radius_arcsec: UNKNOWN_RADIUS, axis_ratio: 1.0, angle: None });
    Host {
        name: g.name.clone(),
        sources: vec![g.source.clone()],
        position: g.pos,
        shape: g.shape,
        redshift: g.redshift,
        separation_arcsec: (separation * 100.0).round() / 100.0,
        separation_kpc: g.redshift.and_then(kpc_per_arcsec).map(|k| (k * separation * 100.0).round() / 100.0),
        radii: (separation / shape.towards(g.pos.direction(&pos)) * 1000.0).round() / 1000.0,
    }
}

/// Classic catalogue names say more than those with coordinates, and those more than bare numbers.
fn fame(name: &str) -> u8 {
    let classic = ["NGC", "IC", "MESSIER", "UGC", "ESO", "MCG"];
    match name {
        n if classic.iter().any(|c| n.starts_with(c)) => 3,
        n if n.starts_with("PGC") => 2,
        n if n.starts_with(|c: char| c.is_ascii_alphabetic()) => 1,
        _ => 0,
    }
}

/// The same galaxy in several sources becomes one, with the largest ellipse and the first redshift.
fn merge(all: Vec<Galaxy>) -> Vec<Galaxy> {
    let radius = |g: &Galaxy| g.shape.map_or(0.0, |s| s.radius_arcsec);
    let mut all = all;
    all.sort_by(|a, b| radius(b).total_cmp(&radius(a)));
    let mut out: Vec<(Galaxy, Vec<String>)> = vec![];
    for g in all {
        // Large galaxies have a blurred centre, and their catalogues are old.
        match out.iter_mut().find(|(o, _)| o.pos.separation(&g.pos) <= (radius(o) * 0.2).clamp(3.0, 20.0)) {
            Some((o, sources)) => {
                if !sources.contains(&g.source) {
                    sources.push(g.source);
                }
                o.redshift = o.redshift.or(g.redshift);
                if fame(&g.name) > fame(&o.name) {
                    o.name = g.name;
                }
            }
            None => {
                let s = vec![g.source.clone()];
                out.push((g, s));
            }
        }
    }
    out.into_iter().map(|(g, s)| Galaxy { source: s.join(","), ..g }).collect()
}

/// Galaxies that could hold something at `pos`, the most likely first, and the best one if it is near enough.
pub fn rank(pos: Position, all: Vec<Galaxy>) -> (Option<Best>, Vec<Host>) {
    let all = merge(all);
    // Surveys break large galaxies into pieces, each listed as one more galaxy.
    let count = |g: &Galaxy| g.source.split(',').count();
    let whole = |g: &Galaxy| {
        !all.iter().any(|big| {
            let (Some(b), small) = (big.shape, g.shape.map_or(UNKNOWN_RADIUS, |s| s.radius_arcsec)) else {
                return false;
            };
            let inside = big.pos.separation(&g.pos) < b.towards(big.pos.direction(&g.pos));
            // Seen by a single survey and without a redshift, within a galaxy that everybody lists.
            let loose = count(g) == 1 && g.redshift.is_none() && count(big) >= WELL_KNOWN;
            inside && (b.radius_arcsec > 3.0 * small || loose)
        })
    };
    let mut hosts: Vec<Host> = all.iter().filter(|g| whole(g)).map(|g| measured(g, pos)).collect();
    for h in &mut hosts {
        h.sources = h.sources[0].split(',').map(str::to_string).collect();
    }
    hosts.retain(|h| h.radii <= REACH);
    hosts.sort_by(|a, b| a.radii.total_cmp(&b.radii));
    let next = hosts.get(1).map_or(f64::INFINITY, |h| h.radii);
    let best = hosts.first().map(|h| Best { host: h.clone(), sure: h.radii <= SURE && next >= h.radii * MARGIN });
    hosts.truncate(10);
    (best, hosts)
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: Position = Position { ra: 10.0, dec: 0.0 };

    fn galaxy(name: &str, east: f64, north: f64, shape: Option<(f64, f64, f64)>) -> Galaxy {
        Galaxy {
            source: name.into(),
            name: name.into(),
            pos: Position { ra: 10.0 + east / 3600.0, dec: north / 3600.0 },
            shape: shape.map(|(radius_arcsec, axis_ratio, a)| Shape { radius_arcsec, axis_ratio, angle: Some(a) }),
            redshift: None,
        }
    }

    #[test]
    fn a_large_galaxy_wins_over_a_small_one_that_is_nearer() {
        let v = vec![
            galaxy("small", 20.0, 0.0, Some((2.0, 1.0, 0.0))),
            galaxy("large", -60.0, 0.0, Some((90.0, 1.0, 0.0))),
        ];
        let (best, all) = rank(P, v);
        let best = best.unwrap();
        assert!(best.host.name == "large" && best.sure && all.len() == 1);
        assert!((best.host.radii - 0.667).abs() < 0.01);
    }

    #[test]
    fn the_orientation_counts() {
        // Both 30" away and 40" long; one points at the light and the other shows it its thin side.
        let v = vec![
            galaxy("across", 30.0, 0.0, Some((40.0, 0.2, 0.0))),
            galaxy("along", 0.0, 30.0, Some((40.0, 0.2, 0.0))),
        ];
        let (best, all) = rank(P, v);
        assert_eq!(best.unwrap().host.name, "along");
        assert!((all[0].radii - 0.75).abs() < 0.01 && all.len() == 1, "{all:?}");
    }

    #[test]
    fn two_equal_galaxies_are_not_a_sure_answer() {
        let shape = Some((10.0, 1.0, 0.0));
        let (best, all) = rank(P, vec![galaxy("a", 9.0, 0.0, shape), galaxy("b", -11.0, 0.0, shape)]);
        assert!(!best.unwrap().sure && all.len() == 2);
        assert!(rank(P, vec![galaxy("far", 100.0, 0.0, shape)]).0.is_none());
    }

    #[test]
    fn a_large_piece_does_not_beat_the_galaxy_that_everybody_lists() {
        let v = |piece_z| {
            let mut v: Vec<Galaxy> =
                ["sga", "pgc", "ned"].iter().map(|n| galaxy(n, 13.0, 0.0, Some((40.0, 1.0, 0.0)))).collect();
            let mut piece = galaxy("piece", 1.0, 0.0, Some((19.0, 1.0, 0.0)));
            piece.redshift = piece_z;
            v.push(piece);
            rank(P, v)
        };
        let (best, all) = v(None);
        assert!(best.unwrap().host.name != "piece" && all.len() == 1);
        assert_eq!(v(Some(0.1)).1.len(), 2, "with its own redshift it is another galaxy");
    }

    #[test]
    fn pieces_of_a_galaxy_do_not_compete_and_twins_merge() {
        let mut twin = galaxy("ned", -59.0, 0.0, None);
        twin.redshift = Some(0.02);
        twin.name = "NGC 1".into();
        let v = vec![
            galaxy("piece", 1.0, 0.0, Some((3.0, 1.0, 0.0))),
            galaxy("pgc", -60.0, 0.0, Some((90.0, 1.0, 0.0))),
            twin,
        ];
        let (best, all) = rank(P, v);
        let h = best.unwrap().host;
        assert!(all.len() == 1 && h.sources == ["pgc", "ned"] && h.name == "NGC 1");
        // 60" at z = 0.02 are some 24 kpc.
        assert!((h.separation_kpc.unwrap() - 24.3).abs() < 0.3, "{:?}", h.separation_kpc);
    }
}
