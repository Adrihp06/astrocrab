//! Which galaxy does a new light belong to? Distances are measured in radii of each galaxy, towards the
//! light (directional light radius: Sullivan et al. 2006, Gupta et al. 2016). Pure: no network, no disk.
pub mod evidence;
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
    /// Absent if the merged entries give different values. Inspect merged_from for provenance.
    pub redshift: Option<f64>,
    pub separation_arcsec: f64,
    /// Projected on the sky, at the distance given by the redshift
    pub separation_kpc: Option<f64>,
    /// Separation in radii of the galaxy; below 1, inside its disc
    pub radii: f64,
    /// When several entries were read as one galaxy by position, each of them as its own service gave it. Empty for
    /// a galaxy that one entry describes. The name and the ellipse above are those of the merged reading.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merged_from: Vec<Part>,
}

/// One catalogue entry that was read as part of a galaxy.
#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub source: String,
    pub name: String,
    /// As published. The catalogue may report an estimate without a spectrum or uncertainty.
    pub redshift: Option<f64>,
    /// From the position that this entry gives for itself to the position of the galaxy as merged
    pub from_merged_position_arcsec: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Best {
    #[serde(flatten)]
    pub host: Host,
    /// Legacy preference among the returned entries. Never a physical identification.
    pub sure: bool,
    /// Why it is not sure
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doubt: Option<String>,
    /// The other galaxies whose extent also holds the position. The host above is the one preferred by geometry (the
    /// least distance in radii); it is not a physical identification while any of these exists. Always written, empty
    /// or not: an answer saved by an earlier version has no such key and its host is not vouched for.
    pub alternatives: Vec<Alternative>,
}

/// A galaxy, other than the preferred one, whose extent also holds the position.
#[derive(Debug, Clone, Serialize)]
pub struct Alternative {
    pub name: String,
    pub sources: Vec<String>,
    pub separation_arcsec: f64,
    pub radii: f64,
    pub redshift: Option<f64>,
    /// False if nobody measured its size and a radius of `UNKNOWN_RADIUS` arcseconds was assumed
    pub size_measured: bool,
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

// Exact disagreement is a provenance warning. Without errors and a common frame
// these values cannot support a significance test, even when they agree.
pub(crate) fn redshifts_differ(mut zs: impl Iterator<Item = f64>) -> bool {
    zs.next().is_some_and(|first| zs.any(|z| z != first))
}

fn measured(g: &Galaxy, parts: &[Part], pos: Position) -> Host {
    let redshift = g.redshift.filter(|_| !redshifts_differ(parts.iter().filter_map(|p| p.redshift)));
    let separation = g.pos.separation(&pos);
    let shape = g.shape.unwrap_or(Shape { radius_arcsec: UNKNOWN_RADIUS, axis_ratio: 1.0, angle: None });
    Host {
        name: g.name.clone(),
        sources: g.source.split(',').map(str::to_string).collect(),
        position: g.pos,
        shape: g.shape,
        redshift,
        separation_arcsec: (separation * 100.0).round() / 100.0,
        separation_kpc: redshift.and_then(kpc_per_arcsec).map(|k| (k * separation * 100.0).round() / 100.0),
        radii: (separation / shape.towards(g.pos.direction(&pos)) * 1000.0).round() / 1000.0,
        merged_from: if parts.len() > 1 { parts.to_vec() } else { vec![] },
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

/// Keep the largest ellipse, preserving each redshift separately. The first
/// available redshift still supplies the presence flag in the fragment heuristic.
/// Two entries of the same source are never merged.
fn merge(all: Vec<Galaxy>, pos: Position) -> Vec<(Galaxy, Vec<Part>)> {
    let part = |g: &Galaxy, centre: Position| Part {
        source: g.source.clone(),
        name: g.name.clone(),
        redshift: g.redshift,
        from_merged_position_arcsec: (centre.separation(&g.pos) * 100.0).round() / 100.0,
    };
    let radius = |g: &Galaxy| g.shape.map_or(0.0, |s| s.radius_arcsec);
    let mut all = all;
    // Equal sizes: the entry nearest to the place is read first, so it is the one that joins a galaxy of another source.
    all.sort_by(|a, b| radius(b).total_cmp(&radius(a)).then(a.pos.separation(&pos).total_cmp(&b.pos.separation(&pos))));
    let mut out: Vec<(Galaxy, Vec<String>, Vec<Part>)> = vec![];
    for g in all {
        // Large galaxies have a blurred centre, and their catalogues are old.
        let home = out.iter_mut().find(|(o, sources, _)| {
            !sources.contains(&g.source) && o.pos.separation(&g.pos) <= (radius(o) * 0.2).clamp(3.0, 20.0)
        });
        match home {
            Some((o, sources, parts)) => {
                sources.push(g.source.clone());
                parts.push(part(&g, o.pos));
                o.redshift = o.redshift.or(g.redshift);
                o.reliable |= g.reliable;
                if fame(&g.name) > fame(&o.name) {
                    o.name = g.name;
                }
            }
            None => {
                let s = vec![g.source.clone()];
                let parts = vec![part(&g, g.pos)];
                out.push((g, s, parts));
            }
        }
    }
    out.into_iter().map(|(g, s, p)| (Galaxy { source: s.join(","), ..g }, p)).collect()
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
    let all = merge(all, pos);
    let whole =
        all.iter().enumerate().filter(|(i, (g, _))| !all.iter().enumerate().any(|(j, (b, _))| *i != j && piece(g, b)));
    let mut hosts: Vec<(Host, bool)> = whole.map(|(_, (g, p))| (measured(g, p, pos), g.reliable)).collect();
    hosts.retain(|(h, _)| h.radii <= REACH);
    hosts.sort_by(|(a, _), (b, _)| a.radii.total_cmp(&b.radii));
    let next = hosts.get(1).map_or(f64::INFINITY, |(h, _)| h.radii);
    let best = hosts.first().map(|(h, reliable)| {
        let lost: Vec<&str> = LARGE.into_iter().filter(|s| missing.contains(s)).collect();
        // Others that hold the position inside their own extent: a preference by distance in radii is not an answer then.
        let alternatives: Vec<Alternative> = hosts
            .iter()
            .skip(1)
            .filter(|(o, _)| o.radii < 1.0)
            .map(|(o, _)| Alternative {
                name: o.name.clone(),
                sources: o.sources.clone(),
                separation_arcsec: o.separation_arcsec,
                radii: o.radii,
                redshift: o.redshift,
                size_measured: o.shape.is_some(),
            })
            .collect();
        let doubt = if h.radii > SURE {
            Some("it is far from the galaxy".into())
        } else if next < h.radii * MARGIN {
            Some("another galaxy is about as likely".into())
        } else if !alternatives.is_empty() {
            let each: Vec<String> = alternatives
                .iter()
                .map(|a| {
                    format!(
                        "{} at {:.2}\" ({:.2} radii{}{})",
                        a.name,
                        a.separation_arcsec,
                        a.radii,
                        a.redshift.map_or(String::new(), |z| format!(", z = {z:.4}")),
                        if a.size_measured { "" } else { ", size not measured: 4\" assumed" }
                    )
                })
                .collect();
            Some(format!(
                "the position is also inside the extent of {}: {} is preferred by geometry, the least distance in radii, and \
                 that is not a physical identification",
                each.join("; "),
                h.name
            ))
        } else if h.shape.is_none() {
            Some("nobody measured the size of the galaxy".into())
        } else if !reliable {
            Some("only image surveys list it, and it may be a piece of another galaxy".into())
        } else if !lost.is_empty() {
            Some(format!("no answer from {}, which could know a larger galaxy", lost.join(" and ")))
        } else {
            None
        };
        Best { host: h.clone(), sure: doubt.is_none(), doubt, alternatives }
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

    #[test]
    fn two_entries_of_one_service_are_never_one_galaxy() {
        // d6 of the web image: NED lists two objects 1.4 arcsec apart and Legacy one in between. Each service keeps its two.
        let mut a = galaxy("ned", 0.15, 0.0, None);
        a.name = "COSMOS 1622959".into();
        let mut b = galaxy("ned", 1.42, 0.0, None);
        b.name = "COSMOS 1622958".into();
        let legacy = Galaxy { name: "10995476912415583".into(), ..galaxy("legacy", 0.08, 0.0, Some((1.4, 1.0, 0.0))) };
        // Whatever the order in which the services answered
        for v in [vec![b.clone(), a.clone(), legacy.clone()], vec![legacy.clone(), a, b]] {
            let (_, all) = rank(P, v, &[]);
            let names: Vec<&str> = all.iter().map(|h| h.name.as_str()).collect();
            assert_eq!(names.len(), 2, "{names:?}");
            assert!(names.contains(&"COSMOS 1622959") && names.contains(&"COSMOS 1622958"), "{names:?}");
            let joined = all.iter().find(|h| h.name == "COSMOS 1622959").unwrap();
            assert_eq!(joined.sources, ["legacy", "ned"]);
            assert_eq!(joined.merged_from.len(), 2);
            assert!(all.iter().find(|h| h.name == "COSMOS 1622958").unwrap().merged_from.is_empty());
        }
    }

    #[test]
    fn a_host_is_not_sure_while_another_galaxy_also_holds_the_position() {
        // d6: NED lists a galaxy at 0.15" and another at 1.42" with no size; each holds the position inside its extent.
        let mut a = galaxy("ned", 0.15, 0.0, Some((1.4, 1.0, 0.0)));
        a.name = "COSMOS 1622959".into();
        a.redshift = Some(0.913);
        let mut b = galaxy("ned", 1.42, 0.0, None);
        b.name = "COSMOS 1622958".into();
        b.redshift = Some(1.6);
        let (best, all) = rank(P, vec![a.clone(), b], &[]);
        let best = best.unwrap();
        assert_eq!(best.host.name, "COSMOS 1622959");
        assert!(!best.sure, "an alternative inside its own disc is not 'no competing galaxy'");
        assert_eq!(best.alternatives.len(), 1);
        let alt = &best.alternatives[0];
        assert_eq!((alt.name.as_str(), alt.separation_arcsec, alt.size_measured), ("COSMOS 1622958", 1.42, false));
        let doubt = best.doubt.unwrap();
        assert!(
            doubt.contains("COSMOS 1622958 at 1.42\"") && doubt.contains("not a physical identification"),
            "{doubt}"
        );
        assert_eq!(all.len(), 2);
        // The same galaxy alone, reliable and measured, is as sure as before: nothing changes for isolated hosts
        let (best, _) = rank(P, vec![a], &[]);
        let best = best.unwrap();
        assert!(best.sure && best.alternatives.is_empty() && best.doubt.is_none());
    }
}
