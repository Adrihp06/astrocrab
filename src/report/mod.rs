//! Reports of `identify` and `look --report`: one JSON document, and the HTML and Markdown made from it.
//! Everything here is pure: the sky answer arrives as the JSON that `look --json` writes. See docs/identify.md.
mod blocks;
mod html;
mod markdown;
pub(crate) mod values;

use crate::geo::Position;
use crate::model::clean;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "astrocrab.report";
pub const VERSION: u32 = 1;

/// Cluster radius: sources that closer than this to the first member of a group may be one object.
pub const SAME_OBJECT: f64 = 1.5;

/// Where the sky answer of a report comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sky {
    /// Services were asked now
    Asked,
    /// A saved `look --json` answer, with no network
    Replayed,
    /// Nothing was asked
    NotAsked,
}

impl Sky {
    fn word(self) -> &'static str {
        match self {
            Sky::Asked => "asked",
            Sky::Replayed => "replayed",
            Sky::NotAsked => "not_asked",
        }
    }
}

/// What the analysis has to know besides the answer itself.
pub struct Context {
    pub sky: Sky,
    /// Why nothing was asked, or where the replay comes from
    pub why: Option<String>,
    /// The Solar System services were asked with a date that belongs to the image
    pub solar_system_asked: bool,
    /// The position asked, and that of the pixel that was clicked and of the measured source, if there are
    pub query: Option<Position>,
    pub clicked: Option<Position>,
    pub measured: Option<Position>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn position(v: &Value) -> Option<Position> {
    Some(Position { ra: v["ra"].as_f64()?, dec: v["dec"].as_f64()? })
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

/// How a service came out, in words that keep "not covered", "no match" and "no answer" apart.
fn service_class(r: &Value) -> (&'static str, &'static str) {
    let known = r["coverage_known"].as_bool().unwrap_or(false);
    match text(r, "status") {
        "match" if r["inside_footprint"] == false => {
            ("match", "nearby match, but the query point is outside the footprint")
        }
        "match" => ("match", "has objects here"),
        "empty" if known => ("no_match", "covers this place and lists nothing here"),
        "empty" => ("no_match_coverage_unknown", "lists nothing here, but it does not say what it covers"),
        "not_covered" => ("not_covered", "does not cover this place"),
        "failed" => ("no_answer", "did not answer: nothing can be said from it"),
        "quarantined" => ("no_answer", "is set aside after repeated failures: it was not asked"),
        "pending" => ("pending", "had not answered when this was written"),
        _ => ("unknown", "unknown state"),
    }
}

/// Safe text for names that remote services give, for use as a link target or label.
fn safe_name(s: &str) -> Option<&str> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '+' | '-' | '.' | '_'))
        && s.chars().any(|c| c.is_ascii_alphanumeric());
    ok.then_some(s)
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Links that are made from fixed patterns and from numbers, never from text that a service sends, except names
/// that pass `safe_name` and belong to the service that the link goes to.
pub(crate) fn links(query: Option<Position>, matches: &[Value]) -> Vec<Value> {
    let mut out = vec![];
    if let Some(p) = query.filter(|p| p.ra.is_finite() && p.dec.is_finite()) {
        let sign = if p.dec < 0.0 { "-" } else { "%2B" };
        let (ra, dec) = (format!("{:.6}", p.ra), format!("{:.6}", p.dec.abs()));
        let both = format!("{ra}%20{sign}{dec}");
        out.push(json!({"label": "SIMBAD, objects around this position", "kind": "position", "basis": "numbers only",
            "url": format!("https://simbad.cds.unistra.fr/simbad/sim-coo?Coord={both}&CooFrame=ICRS&Radius=10&Radius.unit=arcsec")}));
        out.push(json!({"label": "Aladin Lite at this position", "kind": "position", "basis": "numbers only",
            "url": format!("https://aladin.cds.unistra.fr/AladinLite/?target={both}&fov=0.05")}));
        out.push(json!({"label": "Legacy Surveys viewer at this position", "kind": "position", "basis": "numbers only",
            "url": format!("https://www.legacysurvey.org/viewer?ra={ra}&dec={}{dec}&zoom=16", if p.dec < 0.0 { "-" } else { "" })}));
    }
    let mut seen = std::collections::BTreeSet::new();
    for m in matches {
        let (source, name) = (text(m, "source"), text(m, "name"));
        let Some(safe) = safe_name(name) else { continue };
        let url = match source {
            "simbad" => Some(format!("https://simbad.cds.unistra.fr/simbad/sim-id?Ident={}", encode(safe))),
            "gaia" | "gaia_vizier" if safe.starts_with("Gaia DR3 ") => {
                Some(format!("https://simbad.cds.unistra.fr/simbad/sim-id?Ident={}", encode(safe)))
            }
            "ned" => Some(format!("https://ned.ipac.caltech.edu/byname?objname={}", encode(safe))),
            "tns" => tns_name(safe).map(|n| format!("https://www.wis-tns.org/object/{n}")),
            _ => None,
        };
        if let Some(url) = url {
            if seen.insert(url.clone()) {
                out.push(json!({"label": format!("{source}: {safe}"), "kind": "object", "source": source,
                    "name": safe, "basis": "name from this service, checked against a fixed pattern", "url": url}));
            }
        } else if let Some(p) = position(&m["position"]).filter(|p| p.ra.is_finite() && p.dec.is_finite()) {
            // The service has no page for a record that we can build from its name: the position it gives is the
            // only thing that can be looked at, and the link says so.
            let sign = if p.dec < 0.0 { "-" } else { "%2B" };
            let url = format!(
                "https://aladin.cds.unistra.fr/AladinLite/?target={:.6}%20{sign}{:.6}&fov=0.01",
                p.ra,
                p.dec.abs()
            );
            if seen.insert(url.clone()) {
                out.push(json!({"label": format!("{source}: {safe}, Aladin Lite at the position that {source} gives"),
                    "kind": "entry_position", "source": source, "name": safe,
                    "basis": "the position this service gives for the entry, numbers only: it shows the sky, not the record",
                    "url": url}));
            }
        }
    }
    out
}

/// `2024ana` out of `SN 2024ana` or `AT2024ana`.
fn tns_name(s: &str) -> Option<&str> {
    let s = s.trim_start_matches("SN").trim_start_matches("AT").trim_start_matches("TDE").trim();
    let (year, rest) = s.split_at_checked(4)?;
    let ok = year.starts_with("20")
        && year.chars().all(|c| c.is_ascii_digit())
        && (1..=4).contains(&rest.len())
        && rest.chars().all(|c| c.is_ascii_lowercase());
    ok.then_some(s)
}

/// The kind families that cannot be both at once.
fn family(kind: &str) -> Option<&'static str> {
    match kind {
        "star" | "variable" | "exoplanet" => Some("star"),
        "galaxy" | "active-nucleus" => Some("galaxy"),
        "supernova" | "transient" => Some("transient"),
        "solar-system" => Some("solar system"),
        _ => None,
    }
}

/// Matches that may be one object: positions within `SAME_OBJECT` of the first of the group, and by what the
/// services say, never by name alone. It is a reading aid, not an identity.
fn groups(matches: &[Value], ctx: &Context) -> Vec<Value> {
    let mut groups: Vec<Vec<usize>> = vec![];
    let places: Vec<Option<Position>> = matches.iter().map(|m| position(&m["position"])).collect();
    for (i, p) in places.iter().enumerate() {
        let home = groups.iter_mut().find(|g| match (places[g[0]], p) {
            (Some(a), Some(b)) => a.separation(b) <= SAME_OBJECT,
            _ => false,
        });
        match home {
            Some(g) => g.push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut out: Vec<Value> = groups
        .iter()
        .map(|g| {
            let members: Vec<Value> = g
                .iter()
                .map(|&i| {
                    let m = &matches[i];
                    let from = |q: Option<Position>| {
                        q.zip(places[i]).map(|(q, p)| round(q.separation(&p), 3))
                    };
                    json!({
                        "source": text(m, "source"), "name": clean(text(m, "name")),
                        "class": m["class"].as_str().map(clean), "kind": text(m, "kind"),
                        "reliable": m["reliable"], "compatible": m["compatible"],
                        "position": m["position"], "date": m["date"], "epoch": m["epoch"],
                        "separation_query_arcsec": m["separation_arcsec"],
                        "separation_sigma": m["separation_sigma"], "error_arcsec": m["error_arcsec"],
                        "chance": m["chance"], "published":m["published"],
                        "separation_clicked_arcsec": from(ctx.clicked),
                        "separation_measured_arcsec": from(ctx.measured),
                    })
                })
                .collect();
            let mut aliases: Vec<String> = members.iter().map(|m| text(m, "name").to_string()).collect();
            aliases.sort();
            aliases.dedup();
            let spread = g
                .iter()
                .flat_map(|&i| g.iter().map(move |&j| (i, j)))
                .filter_map(|(i, j)| Some(places[i]?.separation(&places[j]?)))
                .fold(0.0, f64::max);
            let families: std::collections::BTreeSet<&str> = g
                .iter()
                .filter(|&&i| matches[i]["reliable"].as_bool().unwrap_or(false))
                .filter_map(|&i| family(text(&matches[i], "kind")))
                .collect();
            let nearest = members.iter().filter_map(|m| m["separation_query_arcsec"].as_f64()).fold(f64::MAX, f64::min);
            let disagree = (families.len() > 1).then(|| {
                let which: Vec<&str> = families.iter().copied().collect();
                format!("services disagree about what it is: {}", which.join(" and "))
            });
            // A service that lists several different objects here says they are different, whatever their positions.
            let mut by_service: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
            for m in &members {
                let names = by_service.entry(text(m, "source")).or_default();
                if !names.contains(&text(m, "name")) {
                    names.push(text(m, "name"));
                }
            }
            let several: Vec<Value> = by_service
                .iter()
                .filter(|(_, n)| n.len() > 1)
                .map(|(service, names)| json!({"source": service, "names": names}))
                .collect();
            let reading = if several.is_empty() {
                "positions agree within the group radius; names of different services may or may not be one object, \
                 which only a cross-identification published by a catalogue can say"
                    .to_string()
            } else {
                let who: Vec<String> = several
                    .iter()
                    .map(|v| format!("{} lists {} different objects ({})", text(v, "source"), v["names"].as_array().map_or(0, Vec::len),
                        v["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")))
                    .collect();
                format!(
                    "positions agree within the group radius, but {}: they are different objects for that service and are \
                     not aliases of each other. Which of them, if any, the entries of the other services describe is not \
                     decided here",
                    who.join("; ")
                )
            };
            json!({"members": members, "aliases": aliases, "max_member_separation_arcsec": round(spread, 3),
                "nearest_to_query_arcsec": if nearest == f64::MAX { Value::Null } else { json!(nearest) },
                "disagreement": disagree, "same_service_distinct": several,
                "reading": reading})
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |v: &Value| v["nearest_to_query_arcsec"].as_f64().unwrap_or(f64::MAX);
        key(a).total_cmp(&key(b))
    });
    out
}

fn limits(verdict: &str, ctx: &Context) -> Vec<String> {
    let mut out = vec![
        "Catalogues are incomplete: they have depth limits, footprints and epochs. A position that no service \
         lists is not evidence of a new object."
            .to_string(),
        "Separations are on the sky at the date of the image where proper motion is known, and use each catalogue's \
         own error. Matches beyond 5 sigma are not listed."
            .to_string(),
    ];
    if verdict == "not_found" || verdict == "inconclusive" {
        out.push(
            "Nothing found does not make a discovery: it may be a faint, moving, variable or out-of-footprint object."
                .into(),
        );
    }
    if !ctx.solar_system_asked && ctx.sky != Sky::NotAsked {
        out.push("Solar System services were not asked, so asteroids and comets are not excluded.".into());
    }
    out
}

/// Words for people for each verdict. None of them says that something is new.
fn meaning(verdict: &str) -> &'static str {
    match verdict {
        "identified" => "A reliable classification of a compatible object exists in at least one catalogue.",
        "listed" => "An object is listed here, but no catalogue says what it is.",
        "uncertain" => "The evidence is mixed: see the disagreements and the nearby objects.",
        "not_found" => {
            "Every essential service that was asked answered and none lists an object at this position. This is not a discovery: catalogues are incomplete."
        }
        "inconclusive" => "Too many services gave no answer or were not asked: nothing can be concluded.",
        "not_asked" => {
            "No service was asked, so there is nothing to say about the sky. The query position below was not sent."
        }
        _ => "",
    }
}

/// Everything derived from the answer. `outcome` is what `look --json` writes, or `None` if nothing was asked.
pub fn analyse(outcome: Option<&Value>, ctx: &Context) -> Value {
    let Some(o) = outcome else {
        let why = ctx.why.clone().unwrap_or_default();
        return json!({
            "verdict": {"value": "not_asked", "reason": why, "meaning": meaning("not_asked"), "engine_value": null,
                "adjusted": false},
            "services": [], "groups": [], "disagreements": [], "links": links(ctx.query, &[]),
            "host": null, "possible_hosts": [], "limits": limits("not_asked", ctx), "warnings": [],
        });
    };
    let all_matches: Vec<Value> = o["matches"].as_array().cloned().unwrap_or_default();
    // Matches of the Solar System belong to one night: if it is not the night of this image they are not used.
    let (other_night, matches): (Vec<Value>, Vec<Value>) =
        all_matches.into_iter().partition(|m| !ctx.solar_system_asked && text(m, "kind") == "solar-system");
    let engine = text(o, "verdict").to_string();
    let mut reason = text(o, "reason").to_string();
    let (mut value, mut adjusted) = (engine.clone(), false);
    if engine == "not_found" && !ctx.solar_system_asked {
        value = "inconclusive".into();
        reason = "no catalogue lists it, but the Solar System services were not asked because the image has no \
                  usable date"
            .into();
        adjusted = true;
    }
    if !other_night.is_empty() && value != "inconclusive" {
        value = "inconclusive".into();
        reason = "the answer has Solar System matches for another date than that of this image: ask again with the date of the image"
            .into();
        adjusted = true;
    }
    let services: Vec<Value> = o["sources"]
        .as_array()
        .map(|v| {
            v.iter()
                .map(|r| {
                    let (mut class, mut said) = service_class(r);
                    if !ctx.solar_system_asked && matches!(text(r, "source"), "skybot" | "jpl") {
                        (class, said) = ("other_date", "answered for another date than that of this image: not used");
                    }
                    let failure = &r["failure"];
                    json!({
                        "source": text(r, "source"), "title": clean(text(r, "title")), "country": clean(text(r, "country")),
                        "status": text(r, "status"), "class": class, "reading": said, "essential": r["essential"],
                        "ms": r["ms"], "coverage_known": r["coverage_known"], "inside_footprint": r["inside_footprint"],
                        "detail": r["detail"].as_str().map(clean),
                        "failure": failure.as_object().map(|_| json!({
                            "explanation": clean(text(failure, "explanation")), "advice": clean(text(failure, "advice")),
                            "consequence": clean(text(failure, "consequence")),
                        })),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let groups = groups(&matches, ctx);
    let mut disagreements: Vec<Value> = groups
        .iter()
        .filter_map(|g| g["disagreement"].as_str().map(|d| json!({"between": g["aliases"], "what": d})))
        .collect();
    if text(o, "reason").contains("star and others say galaxy") && disagreements.is_empty() {
        disagreements.push(json!({"between": [], "what": clean(text(o, "reason"))}));
    }
    let mut warnings: Vec<String> = vec![];
    if let Some(extra) = o.get("sweep").filter(|s| s.is_object()) {
        let n = extra["failed"].as_u64().unwrap_or_default();
        let gaps = extra["missing_parts"].as_array().map_or(0, Vec::len);
        if n > 0 || gaps > 0 {
            warnings.push(format!("Extended search incomplete. {n} failed, {gaps} coverage gaps."));
            if value == "not_found" {
                value = "inconclusive".into();
                reason = "The extended search is incomplete. Check individual service results.".into();
                adjusted = true;
            }
        }
        if extra["records"].as_array().is_some_and(|v| !v.is_empty()) {
            warnings.push(
                "Additional catalogue records are positional candidates only. Check them against the image.".into(),
            );
        }
    }
    if let Some(w) = o["warning"].as_str() {
        warnings.push(clean(w));
    }
    if let Some(a) = o["essential_unanswered"].as_array().filter(|a| !a.is_empty()) {
        let names: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
        warnings.push(format!("no answer from essential services: {}", names.join(", ")));
    }
    if o["complete"] == false {
        warnings.push("some services had not answered when this was written: the verdict may change".into());
    }
    let counts = |c: &str| services.iter().filter(|s| text(s, "class") == c).count();
    let evidence = crate::host::evidence::Evidence::saved(o);
    let (host, possible_hosts) = hosts_for_report(o, ctx.sky == Sky::Replayed, evidence.geometry());
    json!({
        "verdict": {"value": value, "reason": reason, "meaning": meaning(&value), "engine_value": engine,
            "adjusted": adjusted},
        "coverage": {"match": counts("match"), "no_match": counts("no_match"),
            "no_match_coverage_unknown": counts("no_match_coverage_unknown"), "not_covered": counts("not_covered"),
            "no_answer": counts("no_answer"), "pending": counts("pending"), "other_date": counts("other_date")},
        "services": services, "groups": groups, "disagreements": disagreements,
        "solar_system_other_date": other_night,
        "links": links(ctx.query, &matches),
        "host": host, "possible_hosts": possible_hosts,
        "host_evidence": evidence, "host_coverage": evidence.summary(),
        "limits": limits(&value, ctx), "warnings": warnings,
    })
}

/// The host galaxy and the candidates, as the report says them. An answer saved by an earlier version has a host with no
/// `alternatives` key: that version read entries of one service as one galaxy by position and did not keep them apart,
/// so what it paired (names, place, redshift, "no competing galaxy") cannot be rebuilt here without inventing it. It is
/// kept as it was saved, said to be an association of the saved query that this version has not verified, and not vouched for.
fn hosts_for_report(o: &Value, replayed: bool, geometry: crate::host::evidence::Geometry) -> (Value, Value) {
    let (mut host, mut candidates) = (o["host"].clone(), o["possible_hosts"].clone());
    if !replayed {
        return (host, candidates);
    }
    // A replay can still contain an older single redshift and projected
    // distance alongside discordant input values. Keep the original in
    // sky.outcome and withhold these measurements only in the analysis.
    let check_z = |g: &mut Value| {
        let inputs = g["merged_from"].as_array().into_iter().flatten().filter_map(|p| p["redshift"].as_f64());
        if crate::host::redshifts_differ(inputs) {
            g["redshift"] = Value::Null;
            g["separation_kpc"] = Value::Null;
        }
    };
    check_z(&mut host);
    if let Some(list) = candidates.as_array_mut() {
        list.iter_mut().for_each(check_z);
    }
    let saved = |h: &Value| h.is_object() && h.get("alternatives").is_none();
    if saved(&host) {
        host["sure"] = json!(false);
        host["saved_answer_unverified"] = json!(true);
        host["doubt"] = json!(
            "this host is an association from the saved query, made by an earlier version of astrocrab that paired catalogue \
             entries by position without keeping them apart. The pairing (which entry gives its name, place and redshift) is \
             not verified in this version and is not vouched for; the other galaxies of the saved answer are listed below with \
             their own separations"
        );
    } else if geometry == crate::host::evidence::Geometry::LegacyUnverified {
        host["sure"] = json!(false);
        host["saved_answer_unverified"] = json!(true);
        host["doubt"] =
            json!("the saved pairing could not be verified against its candidate list and counts. Repeat the lookup");
    } else if host["sure"] == true && geometry == crate::host::evidence::Geometry::Uncertain {
        host["sure"] = json!(false);
        if host["doubt"].is_null() {
            host["doubt"] = json!("the saved search is incomplete or has competing candidates");
        }
    }
    if let Some(list) = candidates.as_array_mut() {
        for c in list.iter_mut().filter(|c| c.get("merged_from").is_none()) {
            if c["sources"].as_array().is_some_and(|s| s.len() > 1) {
                c["pairing_unverified"] = json!(true);
            }
        }
    }
    (host, candidates)
}

/// The whole document.
pub fn document(command: &str, parts: Vec<(&str, Value)>, outcome: Option<Value>, ctx: &Context) -> Value {
    let analysis = analyse(outcome.as_ref(), ctx);
    let mut doc = json!({
        "schema": SCHEMA, "version": VERSION, "command": command,
        "astrocrab_version": env!("CARGO_PKG_VERSION"),
        "generated_utc": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    });
    for (k, v) in parts {
        doc[k] = v;
    }
    doc["sky"] = json!({"status": ctx.sky.word(), "why": ctx.why, "asked_now": ctx.sky == Sky::Asked,
        "answer_date": outcome.as_ref().and_then(|o| o["date"].as_str()), "outcome": outcome});
    doc["analysis"] = analysis;
    doc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Html,
    Markdown,
    Json,
}

pub fn format_of(path: &Path) -> Result<Format, String> {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => Ok(Format::Html),
        Some("md" | "markdown") => Ok(Format::Markdown),
        Some("json") => Ok(Format::Json),
        _ => Err(format!("{}: a report is .html, .md or .json: its name has to end in one of them", path.display())),
    }
}

/// Fails before any work if a name is not a report.
pub fn check_paths(paths: &[PathBuf]) -> Result<(), String> {
    for p in paths {
        format_of(p)?;
        if p.is_dir() {
            return Err(format!("{}: is a folder", p.display()));
        }
        // A link or a hard link named like a report must not lead to an image (or to anything that begins as one).
        crate::fits::refuse_over_image("report", "", p)?;
    }
    Ok(())
}

pub fn render(doc: &Value, format: Format) -> String {
    match format {
        Format::Html => html::render(doc),
        Format::Markdown => markdown::render(doc),
        Format::Json => serde_json::to_string_pretty(doc).unwrap_or_default() + "\n",
    }
}

pub fn write(doc: &Value, paths: &[PathBuf]) -> Result<(), String> {
    for p in paths {
        let text = render(doc, format_of(p)?);
        std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(())
}

/// For HTML and Markdown: control and direction characters out, and a limit of length.
pub(crate) fn plain(s: &str) -> String {
    let bad = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    s.chars().filter(|c| !bad(*c)).take(400).collect::<String>().trim().to_string()
}

/// The verdict as a title.
pub fn title(value: &str) -> String {
    match value {
        "not_asked" => "SKY NOT ASKED".into(),
        v => v.replace('_', " ").to_uppercase(),
    }
}

/// A number from the document, for people.
pub(crate) fn num(v: &Value, places: usize) -> String {
    match v.as_f64() {
        Some(x) => format!("{x:.places$}"),
        None => "-".into(),
    }
}

/// Words for the kind of match that a source can give.
pub(crate) fn chance(v: &Value) -> String {
    match v.as_f64().map(|p| p * 100.0) {
        None => "-".into(),
        Some(p) if p < 0.1 => "<0.1%".into(),
        Some(p) if p < 10.0 => format!("{p:.1}%"),
        Some(p) => format!("{p:.0}%"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_come_from_patterns() {
        let m = |s: &str, n: &str| json!({"source": s, "name": n});
        let l = links(
            Some(Position { ra: 10.0, dec: -2.5 }),
            &[
                m("simbad", "M 31"),
                m("simbad", "x\"><script>"),
                m("tns", "SN 2024ana"),
                m("vsx", "abc"),
                m("ned", "NGC 1"),
            ],
        );
        let urls: Vec<&str> = l.iter().filter_map(|v| v["url"].as_str()).collect();
        assert!(urls.iter().all(|u| u.starts_with("https://") && !u.contains('"') && !u.contains('<')));
        assert!(urls.contains(&"https://simbad.cds.unistra.fr/simbad/sim-id?Ident=M%2031"));
        assert!(urls.contains(&"https://www.wis-tns.org/object/2024ana"));
        assert!(urls.iter().any(|u| u.contains("sim-coo?Coord=10.000000%20-2.500000")));
        assert_eq!(urls.iter().filter(|u| u.contains("ned.ipac")).count(), 1);
        assert!(!urls.iter().any(|u| u.contains("abc") || u.contains("script")));
    }

    #[test]
    fn a_missing_date_is_never_not_found() {
        let o = json!({"verdict": "not_found", "reason": "r", "matches": [], "sources": [], "complete": true});
        let ctx = Context {
            sky: Sky::Asked,
            why: None,
            solar_system_asked: false,
            query: None,
            clicked: None,
            measured: None,
        };
        let a = analyse(Some(&o), &ctx);
        assert_eq!(a["verdict"]["value"], "inconclusive");
        assert_eq!(a["verdict"]["engine_value"], "not_found");
        assert_eq!(a["verdict"]["adjusted"], true);
    }
}
