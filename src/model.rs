//! Statuses, matches and the verdict. Pure: no network, no disk.
use crate::geo::Position;
use crate::host::{self, Best, Galaxy, Host, Shape};
use crate::sweep::Sweep;
use crate::trace::{self, Attempt, Failure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA_VERSION: u32 = 4;
pub const SIGMA_COMPATIBLE: f64 = 3.0;
pub const SIGMA_MARGINAL: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Supernova,
    /// Any transient, supernovae included when used as a filter
    Transient,
    /// Any star, variables included when used as a filter
    Star,
    Variable,
    /// Any galaxy, active nuclei included when used as a filter
    Galaxy,
    ActiveNucleus,
    Exoplanet,
    /// Asteroids, comets and planets of the Solar System
    SolarSystem,
    Other,
    Unknown,
}

impl Kind {
    /// Whether an object of kind `k` passes this filter.
    pub fn accepts(self, k: Kind) -> bool {
        self == k
            || matches!(
                (self, k),
                (Kind::Transient, Kind::Supernova) | (Kind::Star, Kind::Variable) | (Kind::Galaxy, Kind::ActiveNucleus)
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Match,
    Empty,
    NotCovered,
    Failed,
    Quarantined,
    /// It has not answered yet
    Pending,
}

/// Outage: it will come back by itself. Contract: it answers, but not what we expect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Outage(String),
    Contract(String),
    Truncated(String),
}

impl Error {
    /// Without saying of which kind it is.
    pub fn message(&self) -> &str {
        let (Self::Outage(m) | Self::Contract(m) | Self::Truncated(m)) = self;
        m
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Outage(m) => write!(f, "outage: {m}"),
            Self::Contract(m) => write!(f, "unexpected answer: {m}"),
            Self::Truncated(m) => write!(f, "truncated answer: {m}"),
        }
    }
}

/// A row from any catalogue, already normalised.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub pos: Position,
    /// Catalogue position error in arcseconds, when given.
    pub error: Option<f64>,
    pub class: Option<String>,
    pub kind: Kind,
    /// The class says what it is (not a mere star/galaxy split by image shape).
    pub reliable: bool,
    /// (mas/yr in RA·cos dec, mas/yr in Dec)
    pub pm: Option<(f64, f64)>,
    pub epoch: Option<f64>,
    pub date: Option<String>,
    /// Apparent ellipse, for galaxies.
    pub shape: Option<Shape>,
    pub redshift: Option<f64>,
    /// What the catalogue publishes about the size and shape, with nothing filled in
    pub outline: Option<Outline>,
    /// The brightness that a catalogue publishes, in the one band that its configuration names
    pub magnitude: Option<Magnitude>,
}

/// A magnitude as a catalogue publishes it. The band is the one of the column that was read, never a guess.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Magnitude {
    pub value: f64,
    pub band: String,
}

/// Size and shape as a catalogue publishes them. A value that it does not give is `None`, never a default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Outline {
    /// Major axis, in arcminutes (D25, D26...)
    pub diameter_arcmin: Option<f64>,
    /// Minor axis over major axis
    pub axis_ratio: Option<f64>,
    /// Degrees from north to east
    pub angle: Option<f64>,
}

impl Row {
    pub fn new(name: String, pos: Position) -> Self {
        Self {
            name,
            pos,
            error: None,
            class: None,
            kind: Kind::Unknown,
            reliable: false,
            pm: None,
            epoch: None,
            date: None,
            shape: None,
            redshift: None,
            outline: None,
            magnitude: None,
        }
    }
}

/// Measurements as supplied for one row, distinct from the position
/// propagated for a query and the flux from the currently displayed FITS.
#[derive(Debug, Clone, Serialize)]
pub struct Published {
    pub position: Position,
    pub error_arcsec: Option<f64>,
    pub pm_ra_cosdec_mas_yr: Option<f64>,
    pub pm_dec_mas_yr: Option<f64>,
    /// Year used to propagate position, only if a motion and epoch were supplied.
    pub propagated_to_year: Option<f64>,
    pub magnitude: Option<Magnitude>,
    pub redshift: Option<f64>,
    pub outline: Option<Outline>,
}

impl Published {
    fn from_row(r: &Row, year: f64) -> Option<Box<Self>> {
        (r.error.is_some() || r.pm.is_some() || r.magnitude.is_some() || r.redshift.is_some() || r.outline.is_some())
            .then(|| {
                Box::new(Self {
                    position: r.pos,
                    error_arcsec: r.error,
                    pm_ra_cosdec_mas_yr: r.pm.map(|(x, _)| x),
                    pm_dec_mas_yr: r.pm.map(|(_, y)| y),
                    propagated_to_year: r.pm.and(r.epoch).map(|_| year),
                    magnitude: r.magnitude.clone(),
                    redshift: r.redshift,
                    outline: r.outline,
                })
            })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Match {
    pub source: String,
    pub name: String,
    pub class: Option<String>,
    pub kind: Kind,
    pub reliable: bool,
    pub position: Position,
    pub epoch: Option<f64>,
    pub date: Option<String>,
    pub separation_arcsec: f64,
    pub separation_sigma: f64,
    pub compatible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<Box<Published>>,
    /// Position errors of both, together (1 sigma)
    pub error_arcsec: f64,
    /// Probability that something of this source and kind (any kind, if this one is not reliable) is this close with
    /// no relation at all, judging by how many it has around. `None` if that is not known.
    pub chance: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub source: String,
    pub title: String,
    pub country: String,
    pub essential: Option<String>,
    pub status: Status,
    pub detail: Option<String>,
    pub coverage_known: bool,
    /// Coverage of the query point, independent of any nearby rows in the cone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside_footprint: Option<bool>,
    pub last_good_check: Option<String>,
    pub ms: u64,
    /// Present only if it failed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// Every request made for it, present only if some went wrong, even if another one worked in the end
    #[serde(skip_serializing_if = "quiet")]
    pub attempts: Vec<Attempt>,
    #[serde(skip)]
    pub matches: Vec<Match>,
    #[serde(skip)]
    pub galaxies: Vec<Galaxy>,
}

fn quiet(v: &[Attempt]) -> bool {
    !v.iter().any(Attempt::failed)
}

impl Report {
    /// It answered, but not at the first try.
    pub fn rescued(&self) -> bool {
        !matches!(self.status, Status::Failed | Status::Pending) && !quiet(&self.attempts)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Identified,
    Listed,
    Uncertain,
    NotFound,
    Inconclusive,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub schema_version: u32,
    pub position: Position,
    pub error_arcsec: f64,
    pub date: String,
    pub verdict: Verdict,
    pub reason: String,
    /// What could explain a new detection here. A galaxy never enters this list.
    pub explanations: BTreeSet<Kind>,
    pub counts: BTreeMap<Status, usize>,
    pub essential_unanswered: Vec<String>,
    /// Something that is wrong with the whole lookup, not with one source
    pub warning: Option<String>,
    /// False while some sources are still being asked: the verdict may change.
    pub complete: bool,
    pub pending: Vec<String>,
    pub filter: Vec<Kind>,
    pub matches: Vec<Match>,
    /// First entry in the geometric ranking. Consult host_evidence before using the ranking.
    pub host: Option<Best>,
    /// What the catalogues actually cover, separate from a geometric preference.
    pub host_evidence: host::evidence::Evidence,
    /// Up to ten candidates, ordered by offset in directional light radii.
    pub possible_hosts: Vec<Host>,
    pub sources: Vec<Report>,
    /// Present only with `--all`.
    pub sweep: Option<Sweep>,
}

/// Compares a row with the position asked for. The flag says whether it is worth reporting.
pub fn cross(source: &str, r: &Row, pos: Position, error: f64, floor: f64, year: f64) -> (Match, bool) {
    let now = match (r.pm, r.epoch) {
        (Some((a, d)), Some(e)) => r.pos.moved(a, d, year - e),
        _ => r.pos,
    };
    let sep = pos.separation(&now);
    let sigma = (error.powi(2) + floor.powi(2) + r.error.unwrap_or(0.0).powi(2)).sqrt();
    let n = sep / sigma;
    let m = Match {
        source: source.into(),
        name: r.name.clone(),
        class: r.class.clone(),
        kind: r.kind,
        reliable: r.reliable,
        position: now,
        epoch: r.epoch,
        date: r.date.clone(),
        separation_arcsec: (sep * 1000.0).round() / 1000.0,
        separation_sigma: (n * 100.0).round() / 100.0,
        compatible: n <= SIGMA_COMPATIBLE,
        published: if n <= SIGMA_MARGINAL { Published::from_row(r, year) } else { None },
        error_arcsec: (sigma * 1000.0).round() / 1000.0,
        chance: None,
    };
    (m, n <= SIGMA_MARGINAL)
}

/// Distinct objects among the rows within `radius`: some catalogues have a row for each observation.
pub fn crowd<'a>(rows: impl IntoIterator<Item = &'a Row>, pos: Position, radius: f64) -> usize {
    let mut seen: Vec<Position> = vec![];
    for r in rows.into_iter().filter(|r| pos.separation(&r.pos) <= radius) {
        if !seen.iter().any(|p| p.separation(&r.pos) < 0.5) {
            seen.push(r.pos);
        }
    }
    seen.len()
}

/// Probability that at least one of `crowd` unrelated objects, scattered over a circle of `radius`, falls as
/// close as this match, or within the error if that is larger. The match itself is in the crowd: with a single
/// object there is no way to know how rare it is, so the result is rather too high than too low.
pub fn chance(m: &Match, crowd: usize, radius: f64) -> f64 {
    let reach = m.separation_arcsec.max(m.error_arcsec) / radius;
    -(-(crowd.max(1) as f64) * reach * reach).exp_m1()
}

pub fn decide(pos: Position, error: f64, date: String, mut sources: Vec<Report>, sweep: Option<Sweep>) -> Outcome {
    let mut matches: Vec<_> = sources.iter().flat_map(|f| f.matches.clone()).collect();
    let silent = sources.iter().filter(|f| matches!(f.status, Status::Failed | Status::Quarantined));
    let silent: Vec<&str> = silent.map(|f| f.source.as_str()).collect();
    let (mut best, hosts) = host::rank(pos, sources.iter().flat_map(|f| f.galaxies.clone()).collect(), &silent);
    matches.sort_by(|a, b| {
        (b.compatible && b.reliable)
            .cmp(&(a.compatible && a.reliable))
            .then(a.separation_sigma.total_cmp(&b.separation_sigma))
    });
    let mut counts = BTreeMap::new();
    for f in &sources {
        *counts.entry(f.status).or_insert(0) += 1;
    }
    // An essential group is covered when any of its sources answers (Gaia has two routes, for instance).
    let groups: BTreeSet<&String> = sources.iter().filter_map(|f| f.essential.as_ref()).collect();
    let answered = |g: &String| {
        sources.iter().any(|f| {
            f.essential.as_ref() == Some(g) && matches!(f.status, Status::Match | Status::Empty | Status::NotCovered)
        })
    };
    let stand_in = |r: &Report| {
        let same = |f: &&Report| f.essential.is_some() && f.essential == r.essential && f.source != r.source;
        let good = |f: &&Report| matches!(f.status, Status::Match | Status::Empty | Status::NotCovered);
        sources.iter().filter(same).find(good).map(|f| f.source.clone())
    };
    let covered: Vec<Option<String>> = sources.iter().map(stand_in).collect();
    let (waiting, missing): (Vec<String>, Vec<String>) = groups
        .into_iter()
        .filter(|g| !answered(g))
        .cloned()
        .partition(|g| sources.iter().any(|f| f.essential.as_ref() == Some(g) && f.status == Status::Pending));
    let pending: Vec<String> =
        sources.iter().filter(|f| f.status == Status::Pending).map(|f| f.source.clone()).collect();
    let mut without = vec![];
    if !missing.is_empty() {
        without.push(format!("no answer from: {}", missing.join(", ")));
    }
    if !waiting.is_empty() {
        without.push(format!("still waiting for: {}", waiting.join(", ")));
    }
    let without = without.join("; ");

    let firm: Vec<_> = matches.iter().filter(|c| c.compatible).collect();
    let reliable: Vec<_> = firm.iter().filter(|c| c.reliable).collect();
    let has = |ks: &[Kind]| reliable.iter().any(|c| ks.contains(&c.kind));
    let clash = has(&[Kind::Star, Kind::Variable, Kind::Exoplanet]) && has(&[Kind::Galaxy, Kind::ActiveNucleus]);
    let mut per_source = BTreeMap::new();
    for c in &firm {
        *per_source.entry(&c.source).or_insert(0) += 1;
    }
    let several = per_source.values().any(|n| *n > 1);
    let swept = sweep.as_ref().map_or(0, |s| s.records.iter().filter(|r| r.compatible).count());

    let (verdict, reason) = if clash {
        (Verdict::Uncertain, "some sources say star and others say galaxy or active nucleus".into())
    } else if let Some(c) = reliable.first() {
        (Verdict::Identified, format!("{} lists it as {}", c.source, c.class.as_deref().unwrap_or("a known object")))
    } else if !firm.is_empty() && several {
        (Verdict::Uncertain, "several compatible objects and none is classified".into())
    } else if !firm.is_empty() {
        (Verdict::Listed, "it is in catalogues, but none says what it is".into())
    } else if !matches.is_empty() {
        if without.is_empty() {
            (Verdict::Uncertain, "only marginal matches".into())
        } else {
            (Verdict::Inconclusive, format!("only marginal matches, and {without}"))
        }
    } else if swept > 0 {
        (Verdict::Uncertain, format!("only {swept} minor catalogue records match; check them by hand"))
    } else if !without.is_empty() {
        (Verdict::Inconclusive, format!("nothing so far, but {without}"))
    } else {
        (Verdict::NotFound, "every essential source answered and none has it".into())
    };
    let explanations = firm
        .iter()
        .map(|c| c.kind)
        .filter(|k| {
            matches!(k, Kind::Supernova | Kind::Transient | Kind::Variable | Kind::ActiveNucleus | Kind::SolarSystem)
        })
        .collect();
    for (r, other) in sources.iter_mut().zip(covered) {
        if let (Some(f), Some(other)) = (&mut r.failure, other) {
            f.consequence = format!("nothing is missing: {other} has the same data, and it answered");
        }
    }
    let warning = trace::nothing_works(sources.iter().map(|f| (f.status, f.attempts.as_slice())))
        .then(|| "not a single server could be reached: check the internet connection of this computer".to_string());
    if let (false, Some(b)) = (pending.is_empty(), &mut best) {
        // A better one may still arrive.
        b.doubt("some sources have not answered yet".into());
    }
    Outcome {
        schema_version: SCHEMA_VERSION,
        position: pos,
        error_arcsec: error,
        date,
        verdict,
        reason,
        explanations,
        counts,
        essential_unanswered: missing,
        warning,
        complete: pending.is_empty(),
        pending,
        filter: vec![],
        matches,
        host_evidence: host::evidence::Evidence::live(best.as_ref(), &sources),
        host: best,
        possible_hosts: hosts,
        sources,
        sweep,
    }
}

impl Outcome {
    /// Hides other kinds. The verdict still rests on everything that was found.
    pub fn filtered(mut self, kinds: &[Kind]) -> Self {
        if !kinds.is_empty() {
            let keep = |m: &Match| kinds.iter().any(|k| k.accepts(m.kind));
            self.matches.retain(keep);
            self.filter = kinds.to_vec();
        }
        self
    }
}

/// Drops control and direction characters so remote text cannot alter the terminal.
pub fn clean(s: &str) -> String {
    let bad = |c: char| {
        c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    s.chars().filter(|c| !bad(*c)).take(200).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: Position = Position { ra: 10.0, dec: 0.0 };

    fn row(sep: f64, kind: Kind, reliable: bool) -> Row {
        Row {
            class: Some("c".into()),
            kind,
            reliable,
            ..Row::new("x".into(), Position { ra: 10.0, dec: sep / 3600.0 })
        }
    }
    fn report(id: &str, essential: Option<&str>, status: Status, rows: &[Row]) -> Report {
        Report {
            source: id.into(),
            title: id.into(),
            country: "x".into(),
            essential: essential.map(Into::into),
            status,
            detail: None,
            coverage_known: true,
            inside_footprint: Some(true),
            last_good_check: None,
            ms: 0,
            failure: None,
            attempts: vec![],
            matches: rows.iter().map(|f| cross(id, f, P, 1.0, 0.0, 2026.0)).filter(|c| c.1).map(|c| c.0).collect(),
            galaxies: vec![],
        }
    }
    fn see(f: Vec<Report>) -> Outcome {
        decide(P, 1.0, String::new(), f, None)
    }

    #[test]
    fn a_failure_says_what_it_costs() {
        let fail = |id: &str| Report {
            failure: Some(trace::failure(trace::Problem::ServerError, Some("gaia"))),
            ..report(id, Some("gaia"), Status::Failed, &[])
        };
        let cost = |v: Vec<Report>| see(v).sources[0].failure.clone().unwrap().consequence;
        assert!(cost(vec![fail("gaia")]).contains("essential"));
        assert!(cost(vec![fail("gaia"), fail("gaia_vizier")]).contains("essential"));
        let both = vec![fail("gaia"), report("gaia_vizier", Some("gaia"), Status::Empty, &[])];
        assert!(cost(both).contains("gaia_vizier has the same data"));
    }

    #[test]
    fn an_outage_is_never_not_found() {
        for bad in [Status::Failed, Status::Quarantined] {
            let r = see(vec![report("a", Some("a"), Status::Empty, &[]), report("b", Some("b"), bad, &[])]);
            assert_eq!(r.verdict, Verdict::Inconclusive);
            assert_eq!(r.essential_unanswered, ["b"]);
        }
        let r = see(vec![report("a", Some("a"), Status::Empty, &[]), report("c", None, Status::Failed, &[])]);
        assert_eq!(r.verdict, Verdict::NotFound);
        let r = see(vec![report("a", Some("g"), Status::Failed, &[]), report("b", Some("g"), Status::Empty, &[])]);
        assert_eq!(r.verdict, Verdict::NotFound, "the second route covers the group");
        let near = [row(4.0, Kind::Variable, true)];
        let r = see(vec![report("a", None, Status::Match, &near), report("b", Some("b"), Status::Failed, &[])]);
        assert_eq!(r.verdict, Verdict::Inconclusive, "a marginal match does not make up for a missing source");
    }

    #[test]
    fn a_source_still_running_is_neither_empty_nor_failed() {
        let r = see(vec![report("a", Some("a"), Status::Empty, &[]), report("b", Some("b"), Status::Pending, &[])]);
        assert_eq!((r.verdict, r.complete), (Verdict::Inconclusive, false));
        assert!(r.essential_unanswered.is_empty() && r.pending == ["b"] && r.reason.contains("waiting for: b"));
        let found = report("a", None, Status::Match, &[row(1.0, Kind::Star, true)]);
        let r = see(vec![found, report("b", None, Status::Pending, &[])]);
        assert_eq!((r.verdict, r.complete), (Verdict::Identified, false));
        // Its backup answered meanwhile.
        let r = see(vec![report("a", Some("g"), Status::Pending, &[]), report("b", Some("g"), Status::Empty, &[])]);
        assert_eq!((r.verdict, r.complete), (Verdict::NotFound, false));
    }

    #[test]
    fn verdicts_with_matches() {
        let one = |f: &[Row]| see(vec![report("a", None, Status::Match, f)]).verdict;
        assert_eq!(one(&[row(1.0, Kind::Variable, true)]), Verdict::Identified);
        assert_eq!(one(&[row(1.0, Kind::Unknown, false)]), Verdict::Listed);
        assert_eq!(one(&[row(4.0, Kind::Variable, true)]), Verdict::Uncertain);
        assert_eq!(one(&[row(1.0, Kind::Unknown, false), row(2.0, Kind::Unknown, false)]), Verdict::Uncertain);
        assert_eq!(one(&[row(1.0, Kind::Star, true), row(1.0, Kind::Galaxy, true)]), Verdict::Uncertain);
    }

    #[test]
    fn chance_means_what_it_says() {
        // Places with nothing to do with a made-up catalogue: a chance of 5 % must happen 5 % of the times.
        let mut seed = 7u64;
        let mut any = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        const RADIUS: f64 = 30.0;
        for objects in [2, 12, 60] {
            let (mut rare, mut even) = (0, 0);
            for _ in 0..4000 {
                let mut rows = vec![];
                for _ in 0..objects {
                    let (x, y) = (any() * 80.0 - 40.0, any() * 80.0 - 40.0);
                    let pos = Position { ra: 10.0 + x / 3600.0, dec: y / 3600.0 };
                    rows.push(Row::new("x".into(), pos));
                }
                let n = crowd(&rows, P, RADIUS);
                let nearest = rows
                    .iter()
                    .filter(|r| P.separation(&r.pos) <= RADIUS)
                    .map(|r| chance(&cross("a", r, P, 0.01, 0.0, 2026.0).0, n, RADIUS))
                    .fold(1.0, f64::min);
                rare += (nearest < 0.05) as u32;
                even += (nearest < 0.5) as u32;
            }
            let (rare, even) = (rare as f64 / 4000.0, even as f64 / 4000.0);
            assert!(rare < 0.065 && even < 0.55, "{objects}: {rare} {even}");
            // With enough objects around it is not just a limit.
            assert!(objects < 60 || (rare > 0.035 && even > 0.45), "{objects}: {rare} {even}");
        }
    }

    #[test]
    fn repeated_observations_are_one_object_and_the_error_counts() {
        let rows = [row(1.0, Kind::Star, true), row(1.1, Kind::Star, true), row(20.0, Kind::Star, true)];
        assert_eq!((crowd(&rows, P, 30.0), crowd(&rows, P, 10.0)), (2, 1));
        let near = cross("a", &rows[0], P, 5.0, 0.0, 2026.0).0;
        let far = cross("a", &row(5.0, Kind::Star, true), P, 5.0, 0.0, 2026.0).0;
        assert_eq!(chance(&near, 2, 30.0), chance(&far, 2, 30.0), "closer than the error says nothing more");
        assert!(chance(&near, 0, 30.0) > 0.0 && chance(&near, 100_000, 30.0) <= 1.0);
    }

    #[test]
    fn a_galaxy_does_not_explain_a_transient() {
        let r = see(vec![report("a", None, Status::Match, &[row(0.5, Kind::Galaxy, true)])]);
        assert!(r.explanations.is_empty());
    }

    #[test]
    fn published_values_follow_one_record_even_when_the_position_moves() {
        let mut star = Row::new("Star 7".into(), P);
        star.pm = Some((11., -7.));
        star.epoch = Some(2000.);
        star.error = Some(0.004);
        star.magnitude = Some(Magnitude { value: 11.924, band: "G".into() });
        let (m, near) = cross("stars", &star, P, 0.4, 0.2, 2026.);
        assert!(near && m.compatible);
        let doc = serde_json::to_value(&m).unwrap();
        let data = &doc["published"];
        assert_ne!(data["position"], doc["position"]);
        assert_eq!(data["propagated_to_year"], 2026.);
        assert_eq!(data["pm_ra_cosdec_mas_yr"], 11.);
        assert_eq!(data["pm_dec_mas_yr"], -7.);
        assert_eq!(data["error_arcsec"], 0.004);
        assert!(m.error_arcsec > 0.4);
        assert_eq!(data["magnitude"]["band"], "G");
        assert!(data["redshift"].is_null());
        let other = cross("other", &Row::new("Star 7".into(), P), P, 0.4, 0.2, 2026.).0;
        assert!(serde_json::to_value(other).unwrap().get("published").is_none());
    }

    #[test]
    fn filtering_hides_matches_but_keeps_the_verdict() {
        let rows = [row(0.5, Kind::Variable, true), row(1.0, Kind::Supernova, true)];
        let r = see(vec![report("a", None, Status::Match, &rows)]).filtered(&[Kind::Transient]);
        assert_eq!((r.matches.len(), r.matches[0].kind), (1, Kind::Supernova));
        assert_eq!(r.verdict, Verdict::Identified);
        assert!(r.explanations.contains(&Kind::Variable));
    }

    #[test]
    fn terminal_sequences_are_removed() {
        assert_eq!(clean("a\x1b[31mb\u{202e}\n"), "a[31mb");
    }
}
