//! Bound a host ranking by the information that was actually returned.
//! Neither a cone response nor a footprint measures local limiting magnitude.
use super::{Best, LARGE};
use crate::geo::Position;
use crate::model::{Report, Status};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Inside,
    FootprintUnknown,
    Outside,
    Unavailable,
    Pending,
    NotAsked,
}

/// Ranking among the supplied entries. No variant establishes a physical association.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Geometry {
    Preferred,
    Uncertain,
    NoCandidate,
    LegacyUnverified,
}

#[derive(Debug, Serialize)]
pub struct Survey {
    pub source: &'static str,
    pub coverage: Access,
    /// Number of galaxy rows in the cone, independent of coverage at the query point.
    pub rows: Option<usize>,
    /// A contribution to the merged position, with no assertion of independence.
    pub supports_preferred: bool,
}

#[derive(Debug, Serialize)]
pub struct Evidence {
    geometry: Geometry,
    association: &'static str,
    action: &'static str,
    large_galaxy_catalogues: [Survey; 2],
    depth: &'static str,
    review: Vec<&'static str>,
}

fn access(status: Option<Status>, inside: Option<bool>) -> Access {
    match status {
        Some(Status::Match | Status::Empty) if inside == Some(false) => Access::Outside,
        Some(Status::Match | Status::Empty) if inside == Some(true) => Access::Inside,
        Some(Status::Match | Status::Empty) => Access::FootprintUnknown,
        Some(Status::NotCovered) => Access::Outside,
        Some(Status::Failed | Status::Quarantined) => Access::Unavailable,
        Some(Status::Pending) => Access::Pending,
        None => Access::NotAsked,
    }
}

fn saved_access(r: &Value) -> Access {
    let status = match r["status"].as_str() {
        Some("match") => Status::Match,
        Some("empty") => Status::Empty,
        Some("not_covered") => Status::NotCovered,
        Some("pending") => Status::Pending,
        _ => Status::Failed,
    };
    // Historically an outside MOC only changed an empty reply to not_covered.
    // A match with coverage_known alone is ambiguous, except for all-sky PGC.
    let inside = r["inside_footprint"]
        .as_bool()
        .or_else(|| (r["coverage_known"] == true && (status == Status::Empty || r["source"] == "pgc")).then_some(true));
    access(Some(status), inside)
}

fn saved_rows(o: &Value, source: &str) -> Option<usize> {
    let survey = o["host_evidence"]["large_galaxy_catalogues"].as_array()?.iter().find(|s| s["source"] == source)?;
    usize::try_from(survey["rows"].as_u64()?).ok()
}

// The ranker writes the same candidate in host and in the first position of
// possible_hosts. Older, abbreviated answers can omit fields in the list.
fn consistent_candidate(o: &Value) -> bool {
    let h = &o["host"];
    let Some(first) = o["possible_hosts"].as_array().and_then(|a| a.first()) else { return false };
    if h["name"].as_str().is_none_or(|s| s.trim().is_empty()) || first["name"] != h["name"] {
        return false;
    }
    if let Some(position) = first.get("position") {
        let (Ok(a), Ok(b)) = (point(position), point(&h["position"])) else { return false };
        if a.separation(&b) > 0.01 {
            return false;
        }
    }
    for key in ["sources", "redshift", "radii", "merged_from", "shape", "separation_arcsec"] {
        if first.get(key).is_some_and(|value| *value != h[key]) {
            return false;
        }
    }
    !h["sources"].as_array().is_some_and(|sources| {
        sources
            .iter()
            .filter_map(Value::as_str)
            .any(|source| LARGE.contains(&source) && saved_rows(o, source) == Some(0))
    })
}

impl Evidence {
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }
    pub fn association(&self) -> &'static str {
        self.association
    }
    pub fn action(&self) -> &'static str {
        self.action
    }
    pub fn large_galaxy_catalogues(&self) -> &[Survey; 2] {
        &self.large_galaxy_catalogues
    }
    pub fn depth(&self) -> &'static str {
        self.depth
    }
    pub fn review(&self) -> &[&'static str] {
        &self.review
    }

    fn build(geometry: Geometry, surveys: [Survey; 2], discrepant: bool) -> Self {
        let mut review = vec![];
        if surveys.iter().any(|s| !matches!(s.coverage, Access::Inside | Access::FootprintUnknown)) {
            review.push("incomplete_search");
        }
        if surveys.iter().any(|s| s.coverage == Access::FootprintUnknown) {
            review.push("unknown_footprint");
        }
        if discrepant {
            review.push("merged_redshifts_differ");
        }
        if geometry != Geometry::NoCandidate
            && (discrepant || surveys.iter().filter(|s| s.supports_preferred).count() < 2)
        {
            review.push("limited_corroboration");
        }
        match geometry {
            Geometry::Preferred => (),
            Geometry::Uncertain => review.push("uncertain"),
            Geometry::NoCandidate => review.push("no_candidate"),
            Geometry::LegacyUnverified => review.push("legacy_unverified"),
        }
        review.extend(["local_depth_unknown", "physical_association_unconfirmed"]);
        Self {
            geometry,
            association: "unconfirmed",
            action: if geometry == Geometry::LegacyUnverified {
                "repeat_lookup"
            } else if discrepant {
                "review_catalogue_redshifts"
            } else if review.contains(&"incomplete_search") {
                "check_missing_catalogues"
            } else if geometry == Geometry::Uncertain {
                "compare_candidates"
            } else if geometry == Geometry::NoCandidate {
                "inspect_deeper_image"
            } else {
                "check_depth_and_redshifts"
            },
            large_galaxy_catalogues: surveys,
            depth: "unknown",
            review,
        }
    }

    pub fn live(preferred: Option<&Best>, services: &[Report]) -> Self {
        // Direct callers may supply a ranking made before the replies arrived.
        let unresolved = services.iter().any(|r| {
            r.status == Status::Pending
                || (LARGE.contains(&r.source.as_str()) && matches!(r.status, Status::Failed | Status::Quarantined))
        });
        let geometry = match preferred {
            Some(b) if b.sure && b.doubt.is_none() && b.alternatives.is_empty() && !unresolved => Geometry::Preferred,
            Some(_) => Geometry::Uncertain,
            None => Geometry::NoCandidate,
        };
        let surveys = LARGE.map(|source| {
            let r = services.iter().find(|r| r.source == source);
            let coverage = access(r.map(|r| r.status), r.and_then(|r| r.inside_footprint));
            let answered = matches!(coverage, Access::Inside | Access::FootprintUnknown);
            Survey {
                source,
                coverage,
                rows: r.filter(|_| answered || coverage == Access::Outside).map(|r| r.galaxies.len()),
                supports_preferred: answered
                    && r.is_some_and(|r| !r.galaxies.is_empty())
                    && preferred.is_some_and(|b| b.host.sources.iter().any(|s| s == source)),
            }
        });
        let discrepant =
            preferred.is_some_and(|b| super::redshifts_differ(b.host.merged_from.iter().filter_map(|p| p.redshift)));
        Self::build(geometry, surveys, discrepant)
    }

    // Rebuild coverage on replay instead of trusting arbitrary verdicts in a saved file.
    pub fn saved(o: &Value) -> Self {
        let h = &o["host"];
        let services = o["sources"].as_array().map_or(&[][..], Vec::as_slice);
        let unresolved = services.iter().any(|r| {
            r["status"] == "pending"
                || (LARGE.iter().any(|s| r["source"] == *s) && saved_access(r) == Access::Unavailable)
        });
        let geometry = if !h.is_object() {
            Geometry::NoCandidate
        } else if !h["alternatives"].is_array() || h["saved_answer_unverified"] == true || !consistent_candidate(o) {
            Geometry::LegacyUnverified
        } else if h["sure"] == true
            && h["alternatives"].as_array().is_some_and(Vec::is_empty)
            && h["doubt"].is_null()
            && o["complete"] == true
            && !unresolved
        {
            Geometry::Preferred
        } else {
            Geometry::Uncertain
        };
        let surveys = LARGE.map(|source| {
            let r = services.iter().find(|r| r["source"] == source);
            let coverage = r.map_or(Access::NotAsked, saved_access);
            let answered = matches!(coverage, Access::Inside | Access::FootprintUnknown);
            Survey {
                source,
                coverage,
                rows: saved_rows(o, source).filter(|_| answered || coverage == Access::Outside),
                supports_preferred: answered
                    && geometry != Geometry::LegacyUnverified
                    && h["sources"].as_array().is_some_and(|v| v.iter().any(|s| s == source)),
            }
        });
        let values = h["merged_from"].as_array().into_iter().flatten().filter_map(|p| p["redshift"].as_f64());
        Self::build(geometry, surveys, super::redshifts_differ(values))
    }

    pub fn summary(&self) -> String {
        let [a, b] = self.large_galaxy_catalogues.each_ref().map(|s| {
            let access = match s.coverage {
                Access::Inside => "in footprint",
                Access::FootprintUnknown => "answered, footprint unknown",
                Access::Outside => "outside footprint",
                Access::Unavailable => "unavailable",
                Access::Pending => "pending",
                Access::NotAsked => "not asked",
            };
            format!("{} {access}", s.source.to_uppercase())
        });
        let warning = if self.review.contains(&"merged_redshifts_differ") {
            " Merged entries give different redshifts. Check their identities and spectra."
        } else {
            ""
        };
        format!("{a} · {b}. Local depth unknown. A faint or diffuse galaxy may be missing.{warning}")
    }
}

#[derive(clap::Args, Debug)]
pub struct Options {
    /// A saved look or find answer, or a JSON report from look or identify
    pub answer: PathBuf,
    /// Optional local completeness tests and spectra tied to this position (JSON)
    #[arg(long)]
    pub context: Option<PathBuf>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    ra: f64,
    dec: f64,
    #[serde(default)]
    limits: Vec<Limit>,
    spectra: Option<Spectra>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    source: String,
    band: String,
    population: String,
    limit_mag: f64,
    completeness: f64,
    target_mag: f64,
    reference: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Spectra {
    galaxy: String,
    galaxy_ra: f64,
    galaxy_dec: f64,
    frame: String,
    transient_z: f64,
    transient_sigma: f64,
    transient_reference: String,
    galaxy_z: f64,
    galaxy_sigma: f64,
    galaxy_reference: String,
    /// Extra 1-sigma scatter, in the same redshift units as both quoted errors.
    velocity_scatter_z: f64,
}

fn point(v: &Value) -> Result<Position, String> {
    let a = |k: &str| v[k].as_f64().ok_or_else(|| format!("missing {k} in the saved position"));
    Position::new(a("ra")?, a("dec")?)
}

fn assess(o: &Value, extra: Option<Context>) -> Result<Value, String> {
    if !o["sources"].is_array() || !o["possible_hosts"].is_array() {
        return Err("expected one complete lookup document with a source list and galaxy candidates".into());
    }
    let position = point(&o["position"])?;
    let selection = Evidence::saved(o);
    let mut review = selection.review.clone();
    let mut limits = vec![];
    let mut spectra = Value::Null;
    let h = &o["host"];
    if let Some(extra) = extra {
        if position.separation(&Position::new(extra.ra, extra.dec)?) > 0.01 {
            return Err("the context is for a different position (more than 0.01 arcsec away)".into());
        }
        let blank = |v: &str| v.trim().is_empty() || v.chars().any(char::is_control);
        for l in extra.limits {
            let r = o["sources"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["source"] == l.source)
                .ok_or_else(|| format!("{} was not asked", l.source))?;
            if !(0.0 < l.completeness && l.completeness <= 1.0)
                || [&l.band, &l.population, &l.reference].iter().any(|v| blank(v))
            {
                return Err("supply a band, population, reference and completeness in (0, 1]".into());
            }
            if limits.iter().any(|item: &Value| {
                item["test"]["source"] == l.source
                    && item["test"]["band"] == l.band
                    && item["test"]["population"] == l.population
            }) {
                return Err("duplicate catalogue, band and population in depth tests".into());
            }
            let state = match saved_access(r) {
                Access::Outside => "outside_footprint",
                Access::FootprintUnknown => "footprint_unknown",
                Access::Inside if l.target_mag > l.limit_mag => "too_shallow",
                Access::Inside => "within_reported_limit",
                _ => "no_answer",
            };
            if state != "within_reported_limit" && !review.contains(&state) {
                review.push(state);
            }
            limits.push(json!({"state":state,"test":l}));
        }
        if let Some(c) = extra.spectra {
            if matches!(selection.geometry, Geometry::LegacyUnverified | Geometry::NoCandidate)
                || h["name"] != c.galaxy
                || blank(&c.galaxy)
                || point(&h["position"])?.separation(&Position::new(c.galaxy_ra, c.galaxy_dec)?) > 0.01
            {
                return Err("spectra must refer to the displayed candidate by name and position".into());
            }
            if c.transient_sigma <= 0.0
                || c.galaxy_sigma <= 0.0
                || c.velocity_scatter_z < 0.0
                || c.galaxy_z <= -1.0
                || c.transient_z <= -1.0
                || [&c.frame, &c.galaxy_reference, &c.transient_reference].iter().any(|v| blank(v))
            {
                return Err(
                    "give the common redshift frame, both references, positive uncertainties and nonnegative scatter"
                        .into(),
                );
            }
            let sigma = c.transient_sigma.hypot(c.galaxy_sigma).hypot(c.velocity_scatter_z);
            let distance = (c.transient_z - c.galaxy_z).abs() / sigma;
            if !distance.is_finite() || !sigma.is_finite() {
                return Err("redshift comparison is outside the numerical range".into());
            }
            let state = if distance > 3.0 {
                review.push("redshift_tension");
                "tension"
            } else {
                "consistent"
            };
            spectra = json!({"measurements":c,"separation_sigma":distance,"state":state});
        }
    }
    // Keep the catalogue-only assessment reproducible, while giving a caller
    // one next step that accounts for all supplied evidence.
    let action = if selection.geometry == Geometry::LegacyUnverified {
        "repeat_lookup"
    } else if review.contains(&"redshift_tension") {
        "review_redshift_tension"
    } else if review.contains(&"merged_redshifts_differ") {
        "review_catalogue_redshifts"
    } else if review.contains(&"too_shallow") {
        "inspect_deeper_image"
    } else if review.contains(&"no_answer")
        || review.contains(&"outside_footprint")
        || review.contains(&"incomplete_search")
    {
        "check_missing_catalogues"
    } else if review.contains(&"footprint_unknown") || review.contains(&"unknown_footprint") {
        "check_footprint"
    } else {
        selection.action
    };
    Ok(json!({"schema":"astrocrab.host","version":1,"position":position,"candidate":h["name"],
        "catalogue_evidence":selection,"context_limits":limits,"spectra":spectra,
        "association":"unconfirmed","review_required":true,"action":action,"review":review}))
}

pub fn run(o: &Options) -> Result<ExitCode, String> {
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let answer: Value = serde_json::from_slice(&read(&o.answer)?).map_err(|e| e.to_string())?;
    let raw = answer.pointer("/sky/outcome").or_else(|| answer.get("outcome")).unwrap_or(&answer);
    let extra = o
        .context
        .as_deref()
        .map(|p| serde_json::from_slice::<Context>(&read(p)?).map_err(|e| format!("{}: {e}", p.display())))
        .transpose()?;
    let result = assess(raw, extra)?;
    if o.json {
        println!("{result}");
    } else {
        println!(
            "{} · {} geometry · physical association unconfirmed",
            crate::model::clean(result["candidate"].as_str().unwrap_or("No candidate")),
            match result["catalogue_evidence"]["geometry"].as_str() {
                Some("legacy_unverified") => "unverified historical",
                Some("preferred") => "preferred by",
                Some("uncertain") => "uncertain",
                _ => "no usable",
            }
        );
        println!("{}", Evidence::saved(raw).summary());
        println!(
            "Next step: {}",
            match result["action"].as_str() {
                Some("review_redshift_tension") => "review the discrepant spectra and alternative candidates.",
                Some("review_catalogue_redshifts") => "verify the entries and redshifts merged by position.",
                Some("check_footprint") => "verify coverage of the query point before using depth limits.",
                Some("repeat_lookup") => "repeat the lookup before using this pairing.",
                Some("check_missing_catalogues") => "inspect gaps in catalogue coverage.",
                Some("compare_candidates") => "compare the alternative candidates.",
                Some("inspect_deeper_image") => "inspect a deeper image.",
                _ => "check local depth and independent redshifts.",
            }
        );
        for v in result["context_limits"].as_array().unwrap() {
            let t = &v["test"];
            println!(
                "{} {} · {} · {} · declared completeness {:.1}%",
                crate::model::clean(t["source"].as_str().unwrap()),
                crate::model::clean(t["band"].as_str().unwrap()),
                crate::model::clean(t["population"].as_str().unwrap()),
                v["state"].as_str().unwrap(),
                100.0 * t["completeness"].as_f64().unwrap()
            );
        }
        if let Some(v) = result["spectra"]["separation_sigma"].as_f64() {
            println!("Redshifts {:.2} sigma apart ({})", v, result["spectra"]["state"].as_str().unwrap());
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        json!({"position":{"ra":10.0,"dec":2.0},"complete":true,
            "sources":[{"source":"pgc","status":"match","coverage_known":true},
                       {"source":"sga","status":"empty","coverage_known":true}],
            "host":{"name":"A","sources":["pgc"],"position":{"ra":10.001,"dec":2.0},
                "alternatives":[],"sure":true},"possible_hosts":[{"name":"A"}]})
    }
    fn context() -> Value {
        json!({"ra":10.0,"dec":2.0,"limits":[{"source":"sga","band":"r","limit_mag":20.0,"target_mag":22.0,
                 "population":"compact","completeness":0.8,"reference":"injection test"}],
            "spectra":{"galaxy":"A","galaxy_ra":10.001,"galaxy_dec":2.0,"frame":"barycentric",
                 "transient_z":0.03,"transient_sigma":0.001,"transient_reference":"test 1",
                 "galaxy_z":0.04,"galaxy_sigma":0.001,"galaxy_reference":"test 2","velocity_scatter_z":0.001}})
    }
    fn review(o: &Value, c: Value) -> Result<Value, String> {
        assess(o, Some(serde_json::from_value(c).map_err(|e| e.to_string())?))
    }

    #[test]
    fn separate_redshift_tests_from_position_and_catalogue_limits() {
        let o = answer();
        let mut c = context();
        let r = review(&o, c.clone()).unwrap();
        assert_eq!(r["spectra"]["state"], "tension");
        assert!((r["spectra"]["separation_sigma"].as_f64().unwrap() - 10.0_f64 / 3.0_f64.sqrt()).abs() < 1e-10);
        assert_eq!(r["catalogue_evidence"]["geometry"], "preferred");
        assert_eq!(r["context_limits"][0]["state"], "too_shallow");
        assert_eq!(r["action"], "review_redshift_tension");
        assert!(r["review"].as_array().unwrap().contains(&json!("redshift_tension")));
        assert!(r["review"].as_array().unwrap().contains(&json!("too_shallow")));
        c["spectra"]["transient_z"] = json!(0.04);
        let shallow = review(&o, c.clone()).unwrap();
        assert_eq!(shallow["action"], "inspect_deeper_image");
        c["limits"][0]["target_mag"] = json!(20.0);
        let same = review(&o, c).unwrap();
        assert_eq!(same["context_limits"][0]["state"], "within_reported_limit");
        assert_eq!(same["spectra"]["state"], "consistent");
        assert_eq!(same["catalogue_evidence"], r["catalogue_evidence"]);
        assert_eq!(same["action"], "check_depth_and_redshifts");
        assert_eq!(same["review"], same["catalogue_evidence"]["review"]);
        assert_eq!(same["association"], "unconfirmed");
        assert_eq!(same["catalogue_evidence"]["depth"], "unknown");
    }
    #[test]
    fn a_consistent_spectrum_does_not_resolve_a_catalogue_discrepancy() {
        let mut o = answer();
        o["host"]["sources"] = json!(["pgc", "sga"]);
        o["host"]["merged_from"] = json!([
            {"source":"pgc","name":"A","redshift":0.04},
            {"source":"sga","name":"B","redshift":0.15}
        ]);
        let mut c = context();
        c["spectra"]["transient_z"] = json!(0.04);
        let result = review(&o, c).unwrap();
        assert_eq!(result["spectra"]["state"], "consistent");
        assert_eq!(result["association"], "unconfirmed");
        assert_eq!(result["action"], "review_catalogue_redshifts");
        assert!(result["review"].as_array().unwrap().contains(&json!("merged_redshifts_differ")));
    }

    #[test]
    fn unknown_footprint_absence_and_failed_search_are_different() {
        for (status, known, state, access) in [
            ("empty", false, "footprint_unknown", "footprint_unknown"),
            ("not_covered", true, "outside_footprint", "outside"),
            ("pending", true, "no_answer", "pending"),
            ("quarantined", true, "no_answer", "unavailable"),
            ("failed", true, "no_answer", "unavailable"),
            ("empty", true, "too_shallow", "inside"),
        ] {
            let mut o = answer();
            o["sources"][1]["status"] = json!(status);
            o["sources"][1]["coverage_known"] = json!(known);
            let result = review(&o, context()).unwrap();
            assert_eq!(result["context_limits"][0]["state"], state);
            assert_eq!(result["catalogue_evidence"]["large_galaxy_catalogues"][1]["coverage"], access);
        }
    }
    #[test]
    fn cone_match_cannot_establish_local_depth_outside_or_without_a_footprint() {
        let mut o = answer();
        o["sources"][1]["status"] = json!("match");
        let mut c = context();
        c["limits"][0]["target_mag"] = json!(19.0);
        for (inside, expected) in
            [(None, "footprint_unknown"), (Some(false), "outside_footprint"), (Some(true), "within_reported_limit")]
        {
            if let Some(inside) = inside {
                o["sources"][1]["inside_footprint"] = json!(inside);
            }
            c["spectra"] = Value::Null;
            let result = review(&o, c.clone()).unwrap();
            assert_eq!(result["context_limits"][0]["state"], expected);
            let action = match inside {
                None => "check_footprint",
                Some(false) => "check_missing_catalogues",
                Some(true) => "check_depth_and_redshifts",
            };
            assert_eq!(result["action"], action);
        }
    }

    #[test]
    fn legacy_claims_inconsistent_or_pending_answers_stay_unresolved() {
        let mut o = answer();
        o["host_evidence"] = json!({"association":"confirmed"});
        o["host"]["alternatives"] = json!([{"name":"B"}]);
        assert_eq!(Evidence::saved(&o).geometry, Geometry::Uncertain);
        o["host"]["alternatives"] = json!([]);
        o["complete"] = false.into();
        assert_eq!(Evidence::saved(&o).geometry, Geometry::Uncertain);
        o["host"].as_object_mut().unwrap().remove("alternatives");
        assert!(review(&o, context()).is_err());
        assert_eq!(Evidence::saved(&o).geometry, Geometry::LegacyUnverified);
        o["host"] = Value::Null;
        let result = assess(&o, None).unwrap();
        assert_eq!(result["catalogue_evidence"]["geometry"], "no_candidate");
        assert_eq!(result["association"], "unconfirmed");
    }
    #[test]
    fn saved_preference_must_agree_with_the_candidates_and_available_counts() {
        for candidates in [
            json!([]),
            json!([{"name":"B"}]),
            json!([{"name":"A","position":{"ra":11.0,"dec":2.0}}]),
            json!([{"name":"A","sources":["sga"]}]),
        ] {
            let mut o = answer();
            o["possible_hosts"] = candidates;
            assert_eq!(Evidence::saved(&o).geometry, Geometry::LegacyUnverified);
            assert!(review(&o, context()).is_err());
        }
        let mut o = answer();
        o["sources"][0]["status"] = json!("empty");
        assert_eq!(Evidence::saved(&o).geometry, Geometry::Preferred, "empty is not a cone row count");
        o["host_evidence"] = json!({"large_galaxy_catalogues":[{"source":"pgc","rows":0}]});
        let e = Evidence::saved(&o);
        assert_eq!(e.geometry, Geometry::LegacyUnverified);
        assert!(!e.large_galaxy_catalogues[0].supports_preferred);
        assert_eq!(e.action, "repeat_lookup");
        assert!(review(&o, context()).is_err());
        o["host_evidence"]["large_galaxy_catalogues"][0]["rows"] = json!(1);
        o["sources"][1]["status"] = json!("pending");
        assert_eq!(Evidence::saved(&o).geometry, Geometry::Uncertain);
    }

    #[test]
    fn reject_misattributed_limits_and_spectra() {
        let o = answer();
        for (path, v) in [
            ("/ra", json!(10.1)),
            ("/limits/0/completeness", json!(1.1)),
            ("/spectra/galaxy", json!("B")),
            ("/spectra/galaxy_dec", json!(2.01)),
            ("/spectra/transient_sigma", json!(0)),
            ("/spectra/velocity_scatter_z", json!(-1)),
            ("/spectra/galaxy_reference", json!(" ")),
            ("/limits/0/source", json!("other")),
        ] {
            let mut c = context();
            *c.pointer_mut(path).unwrap() = v;
            assert!(review(&o, c).is_err(), "{path}");
        }
        let mut c = context();
        let first = c["limits"][0].clone();
        c["limits"].as_array_mut().unwrap().push(first);
        assert!(review(&o, c).is_err());
    }
    #[test]
    fn withheld_centres_never_become_physical_identifications() {
        // Replay the recorded *decisions*, not the unredistributed coordinates.
        let mut stats = std::collections::BTreeMap::new();
        let mut o = answer();
        let candidate = o["host"].clone();
        let sample = include_str!("../../docs/science-data/test/hosts.csv");
        for line in sample.lines().skip(1) {
            let col: Vec<&str> = line.split(',').collect();
            let totals = stats.entry(col[3]).or_insert([0usize; 4]);
            totals[0] += 1;
            let answered = col[8] == "1";
            let preferred = col[9] == "1";
            o["host"] = if answered { candidate.clone() } else { Value::Null };
            if answered {
                o["host"]["sure"] = json!(preferred);
            }
            o["sources"][0]["status"] = json!(if col[3] == "outage" { "failed" } else { "match" });
            o["sources"][1]["status"] = json!(if matches!(col[3], "outage" | "no_sga") { "failed" } else { "match" });
            let r = Evidence::saved(&o);
            totals[1] += usize::from(r.geometry != Geometry::NoCandidate);
            totals[2] += usize::from(r.geometry == Geometry::Preferred);
            totals[3] += usize::from(r.geometry == Geometry::Preferred && col[10] == "0");
            assert_eq!(r.association, "unconfirmed");
            assert!(r.review.contains(&"local_depth_unknown"));
        }
        assert_eq!(stats["pair"], [2203, 1989, 1878, 123]);
        assert_eq!(stats["withheld"], [2203, 329, 191, 191]);
        assert_eq!(stats["no_sga"], [2203, 1939, 0, 0]);
        assert_eq!(stats["outage"], [2203, 0, 0, 0]);
    }
}
