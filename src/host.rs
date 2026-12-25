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
/// Surveys see pieces of a galaxy up to this many radii from its centre.
const EDGE: f64 = 1.5;
/// The catalogues that hold the large galaxies and their sizes. Without them, a small one can win by mistake.
const LARGE: [&str; 2] = ["pgc", "sga"];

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
    /// Somebody studied it: it is not a mere shape in an image
    pub reliable: bool,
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
    /// No other galaxy competes, and nothing says that this one could be a mistake
    pub sure: bool,
    /// Why it is not sure
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doubt: Option<String>,
}

impl Best {
    pub fn doubt(&mut self, why: String) {
        self.sure = false;
        self.doubt = Some(why);
    }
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
        sources: g.source.split(',').map(str::to_string).collect(),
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
                o.reliable |= g.reliable;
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

fn count(g: &Galaxy) -> usize {
    g.source.split(',').count()
}

/// Surveys break large galaxies into pieces, each listed as one more galaxy. Is `g` a piece of `big`?
fn piece(g: &Galaxy, big: &Galaxy) -> bool {
    let Some(b) = big.shape else { return false };
    let radii = big.pos.separation(&g.pos) / b.towards(big.pos.direction(&g.pos));
    // Measured by many on its own, like the companions of large galaxies.
    let whole = g.redshift.is_some() && g.shape.is_some() && count(g) >= WELL_KNOWN;
    // Hardly known and without a redshift, next to a galaxy that everybody lists.
    let loose = g.redshift.is_none() && count(g) < WELL_KNOWN && count(big) >= WELL_KNOWN;
    let tiny = b.radius_arcsec > 3.0 * g.shape.map_or(UNKNOWN_RADIUS, |s| s.radius_arcsec);
    !whole && (radii < 1.0 && tiny || radii < EDGE && loose)
}

/// Galaxies that could hold something at `pos`, the most likely first, and the best one if it is near enough.
/// `missing` names the sources that did not answer.
pub fn rank(pos: Position, all: Vec<Galaxy>, missing: &[&str]) -> (Option<Best>, Vec<Host>) {
    let all = merge(all);
    let whole = all.iter().enumerate().filter(|(i, g)| !all.iter().enumerate().any(|(j, b)| *i != j && piece(g, b)));
    let mut hosts: Vec<(Host, bool)> = whole.map(|(_, g)| (measured(g, pos), g.reliable)).collect();
    hosts.retain(|(h, _)| h.radii <= REACH);
    hosts.sort_by(|(a, _), (b, _)| a.radii.total_cmp(&b.radii));
    let next = hosts.get(1).map_or(f64::INFINITY, |(h, _)| h.radii);
    let best = hosts.first().map(|(h, reliable)| {
        let lost: Vec<&str> = LARGE.into_iter().filter(|s| missing.contains(s)).collect();
        let doubt = if h.radii > SURE {
            Some("it is far from the galaxy".into())
        } else if next < h.radii * MARGIN {
            Some("another galaxy is about as likely".into())
        } else if h.shape.is_none() {
            Some("nobody measured the size of the galaxy".into())
        } else if !reliable {
            Some("only image surveys list it, and it may be a piece of another galaxy".into())
        } else if !lost.is_empty() {
            Some(format!("no answer from {}, which could know a larger galaxy", lost.join(" and ")))
        } else {
            None
        };
        Best { host: h.clone(), sure: doubt.is_none(), doubt }
    });
    hosts.truncate(10);
    (best, hosts.into_iter().map(|(h, _)| h).collect())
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
            reliable: true,
        }
    }

    #[test]
    fn a_large_galaxy_wins_over_a_small_one_that_is_nearer() {
        let v = vec![
            galaxy("small", 20.0, 0.0, Some((2.0, 1.0, 0.0))),
            galaxy("large", -60.0, 0.0, Some((90.0, 1.0, 0.0))),
        ];
        let (best, all) = rank(P, v, &[]);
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
        let (best, all) = rank(P, v, &[]);
        assert_eq!(best.unwrap().host.name, "along");
        assert!((all[0].radii - 0.75).abs() < 0.01 && all.len() == 1, "{all:?}");
    }

    #[test]
    fn two_equal_galaxies_are_not_a_sure_answer() {
        let shape = Some((10.0, 1.0, 0.0));
        let (best, all) = rank(P, vec![galaxy("a", 9.0, 0.0, shape), galaxy("b", -11.0, 0.0, shape)], &[]);
        assert!(!best.unwrap().sure && all.len() == 2);
        assert!(rank(P, vec![galaxy("far", 100.0, 0.0, shape)], &[]).0.is_none());
    }

    #[test]
    fn a_large_piece_does_not_beat_the_galaxy_that_everybody_lists() {
        let v = |piece_z| {
            let mut v: Vec<Galaxy> =
                ["sga", "pgc", "ned"].iter().map(|n| galaxy(n, 13.0, 0.0, Some((40.0, 1.0, 0.0)))).collect();
            let mut piece = galaxy("piece", 1.0, 0.0, Some((19.0, 1.0, 0.0)));
            piece.redshift = piece_z;
            v.push(piece);
            rank(P, v, &[])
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
        let (best, all) = rank(P, v, &[]);
        let h = best.unwrap().host;
        assert!(all.len() == 1 && h.sources == ["pgc", "ned"] && h.name == "NGC 1");
        // 60" at z = 0.02 are some 24 kpc.
        assert!((h.separation_kpc.unwrap() - 24.3).abs() < 0.3, "{:?}", h.separation_kpc);
    }

    /// A galaxy listed by three sources, with its redshift, and 40" of radius.
    fn famous(name: &str, east: f64, shape: Option<(f64, f64, f64)>) -> Vec<Galaxy> {
        let one =
            |source: &&str| Galaxy { source: (*source).into(), redshift: Some(0.01), ..galaxy(name, east, 0.0, shape) };
        ["sga", "pgc", "ned"].iter().map(one).collect()
    }

    #[test]
    fn pieces_are_also_found_at_the_edge_but_companions_are_galaxies() {
        // The light is 45" from the centre, and the piece 48": out of the ellipse, but not of the galaxy.
        let mut v = famous("large", 45.0, Some((40.0, 1.0, 0.0)));
        v.push(galaxy("piece", -3.0, 0.0, None));
        let (best, all) = rank(P, v.clone(), &[]);
        assert!(best.unwrap().sure && all.len() == 1);
        v.pop();
        v.extend(famous("companion", -3.0, Some((10.0, 1.0, 0.0))));
        let (best, all) = rank(P, v, &[]);
        assert!(best.unwrap().host.name == "companion" && all.len() == 2);
    }

    #[test]
    fn a_weak_answer_is_not_sure_and_says_why() {
        let doubt = |v: Vec<Galaxy>, missing: &[&str]| {
            let best = rank(P, v, missing).0.unwrap();
            assert_eq!(best.sure, best.doubt.is_none());
            best.doubt.unwrap_or_default()
        };
        let shape = Some((10.0, 1.0, 0.0));
        let good = galaxy("a", 5.0, 0.0, shape);
        assert_eq!(doubt(vec![good.clone()], &["ned"]), "");
        assert!(doubt(vec![good.clone()], &["pgc", "ned"]).contains("no answer from pgc,"));
        assert!(doubt(vec![galaxy("a", 1.0, 0.0, None)], &[]).contains("size"));
        assert!(doubt(vec![Galaxy { reliable: false, ..good.clone() }], &[]).contains("image"));
        assert!(doubt(vec![galaxy("a", 20.0, 0.0, shape)], &[]).contains("far"));
        assert!(doubt(vec![good, galaxy("b", -6.0, 0.0, shape)], &[]).contains("another"));
    }
}
