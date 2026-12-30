//! `--all`: every VizieR catalogue covering the point and every service in the registry.
use crate::engine::{Engine, MAX_BYTES, Question, inside, number, vizier_position};
use crate::geo::Position;
use crate::model::{Error, Kind, Match, Row, SIGMA_COMPATIBLE, SIGMA_MARGINAL, clean, cross};
use crate::net::{check_status, per_host};
use crate::registry::{self, Service};
use crate::sources::Source;
use crate::trace;
use crate::votable::{self, Column, Table};
use reqwest::Url;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

pub(crate) const VIZIER: [&str; 3] = [
    "https://vizier.cds.unistra.fr/viz-bin/votable",
    "https://vizier.cfa.harvard.edu/viz-bin/votable",
    "https://vizier.idia.ac.za/viz-bin/votable",
];
/// After this many failures in a row a server is left alone for the rest of the sweep.
const GIVE_UP: u32 = 6;
const VIZIER_LIMIT: usize = 200;
/// These catalogues are not vetted one by one, so their positions are trusted less.
const FLOOR: f64 = 1.0;

#[derive(Debug, Clone, Serialize)]
pub struct Failure {
    pub service: String,
    pub reason: String,
    pub problem: Option<trace::Problem>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Sweep {
    pub asked: usize,
    pub with_records: usize,
    pub empty: usize,
    /// It did not answer, or not in a way we can read. These say nothing about the object.
    pub failed: usize,
    pub seconds: u64,
    /// Discovery gaps and incomplete replies that still supplied a candidate.
    pub missing_parts: Vec<String>,
    pub records: Vec<Match>,
    pub failures: Vec<Failure>,
}

/// A saved extended search can be embedded either in a look outcome
/// or in an identify report. Validate it against the original question,
/// never a rounded display coordinate or a different click in the FITS.
pub(crate) fn validate_saved(outcome: &Value) -> Result<(), String> {
    let Some(s) = outcome.get("sweep").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let count = |k: &str| s.get(k).and_then(Value::as_u64).ok_or_else(|| format!("Invalid sweep count {k}"));
    let records = s["records"].as_array().ok_or("Missing sweep records")?;
    let failed = count("failed")?;
    let hits = count("with_records")?;
    let total = hits.checked_add(count("empty")?).and_then(|n| n.checked_add(failed));
    // A task can fail before supplying its diagnostic. Such failures still
    // count, so there may be fewer explanations than failed services.
    if total != Some(count("asked")?)
        || hits != records.len() as u64
        || s["failures"].as_array().is_none_or(|v| v.len() as u64 > failed)
        || s["missing_parts"].as_array().is_none_or(|v| v.iter().any(|m| !m.is_string()))
    {
        return Err("Inconsistent saved sweep counts or coverage".into());
    }
    let position = |v: &Value| {
        let p = &v["position"];
        Position::new(p["ra"].as_f64()?, p["dec"].as_f64()?).ok()
    };
    let centre = position(outcome).ok_or("Missing or invalid sweep centre")?;
    let error = outcome["error_arcsec"].as_f64().filter(|v| *v >= 0.).ok_or("Invalid sweep positional error")?;
    let sigma = error.hypot(FLOOR);
    for (i, row) in records.iter().enumerate() {
        let invalid = || format!("Position, offset or compatibility disagrees for saved sweep record {}", i + 1);
        let distance = centre.separation(&position(row).ok_or_else(invalid)?);
        let offset = row["separation_arcsec"].as_f64().ok_or_else(invalid)?;
        let compatible = row["compatible"].as_bool().ok_or_else(invalid)?;
        // cross writes offsets to the nearest milliarcsecond. The sigma
        // thresholds use full precision, allowing only for numeric noise.
        let boundary = SIGMA_COMPATIBLE * sigma;
        if offset < 0.
            || (distance - offset).abs() > 0.000501
            || distance > SIGMA_MARGINAL * sigma + 1e-6
            || (compatible != (distance <= boundary) && (distance - boundary).abs() > 1e-6)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) enum Target {
    Vizier(String),
    Cone(Service),
}

/// VO registry titles are not unique. Use the same non-URL identifier for
/// field and point evidence, even when two endpoints have the same title.
pub(crate) fn vo_id(url: &str) -> String {
    use aws_lc_rs::digest::{SHA256, digest};
    let hash = digest(&SHA256, url.as_bytes());
    format!("vo:{}", hash.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Column by meaning (UCD), since each service names its columns its own way.
fn by_ucd(t: &Table, main: &[&str], other: &str) -> Option<usize> {
    let find = |f: &dyn Fn(&Column) -> bool| t.columns.iter().position(f);
    find(&|c| main.contains(&c.ucd.trim())).or_else(|| find(&|c| c.ucd.trim() == other))
}

pub fn read_cone(t: &Table) -> Result<Vec<Row>, Error> {
    read_cone_at(t, |_| {})
}

/// Keep an index into the unmodified VOTable for each usable position.
/// Missing sky coordinates can leave gaps in the row numbers.
pub(crate) fn read_cone_at(t: &Table, mut keep: impl FnMut(usize)) -> Result<Vec<Row>, Error> {
    let bad = |m: &str| Error::Contract(m.into());
    let ra = by_ucd(t, &["pos.eq.ra;meta.main", "pos_eq_ra_main"], "pos.eq.ra").ok_or_else(|| bad("no RA column"))?;
    let dec =
        by_ucd(t, &["pos.eq.dec;meta.main", "pos_eq_dec_main"], "pos.eq.dec").ok_or_else(|| bad("no Dec column"))?;
    let degrees = |i: usize| {
        let u = t.columns[i].unit.trim().to_lowercase();
        // Potsdam writes "Angle[deg]".
        let u = u.strip_prefix("angle[").and_then(|x| x.strip_suffix(']')).unwrap_or(&u);
        matches!(u, "" | "deg" | "degree" | "degrees" | "d")
    };
    if !degrees(ra) || !degrees(dec) {
        return Err(bad("position not in degrees"));
    }
    let name = by_ucd(t, &["meta.id;meta.main", "id_main"], "meta.id");
    let class = t.columns.iter().position(|c| c.ucd.starts_with("src.class") || c.ucd == "class_object");
    let mut rows = vec![];
    for (index, r) in t.rows.iter().enumerate() {
        let (Some(a), Some(d)) = (number(&r[ra], "RA")?, number(&r[dec], "Dec")?) else {
            // Some lists carry entries without coordinates: they cannot be the object asked for.
            continue;
        };
        let text = |i: Option<usize>| i.map(|i| clean(&r[i])).filter(|s| !s.is_empty());
        // Allow signed longitudes, but never wrap sentinels or many turns
        // into plausible positions.
        if a.abs() > 360. {
            return Err(bad("RA outside a single turn"));
        }
        let pos = Position::new(a.rem_euclid(360.0), d).map_err(Error::Contract)?;
        keep(index);
        rows.push(Row { class: text(class), ..Row::new(text(name).unwrap_or_else(|| "(unnamed)".into()), pos) });
    }
    if rows.is_empty() && !t.rows.is_empty() {
        return Err(bad("rows without positions"));
    }
    Ok(rows)
}

/// Use only the requested J2000 pair. Native columns may carry the
/// same UCD in either the current or legacy spelling, at a different epoch.
pub(crate) fn vizier_columns(t: &mut Table) -> Result<(), Error> {
    let unique = |name| {
        let i = t.column(name)?;
        if t.columns[i + 1..].iter().any(|c| c.name == name) {
            return Err(Error::Contract(format!("duplicate column {name}")));
        }
        Ok(i)
    };
    let (ra, dec) = (unique("_RAJ2000")?, unique("_DEJ2000")?);
    for (i, c) in t.columns.iter_mut().enumerate() {
        if i == ra {
            c.ucd = "pos.eq.ra;meta.main".into();
        } else if i == dec {
            c.ucd = "pos.eq.dec;meta.main".into();
        } else if c.ucd.trim().starts_with("pos.eq") || c.ucd.trim().starts_with("pos_eq_") {
            c.ucd.clear();
        }
    }
    Ok(())
}

fn point_rows(body: &str, vizier: Option<&str>, p: Position, radius: f64) -> Result<(Vec<Row>, bool), Error> {
    let (mut table, overflow) = votable::read_for(body, false, vizier)?;
    if vizier.is_some() {
        vizier_columns(&mut table)?;
    }
    let rows = read_cone(&table)?;
    inside(&rows, p, radius)?;
    // Some services honour a limit without reporting OVERFLOW.
    let received = table.rows.len();
    let incomplete = overflow || received != rows.len() || (vizier.is_some() && received >= VIZIER_LIMIT);
    Ok((rows, incomplete))
}

impl Sweep {
    fn retain(&mut self, label: &str, rows: &[Row], incomplete: bool, q: Question, year: f64) {
        let service = clean(label);
        // All these positions have the same error floor and no motion.
        // Compare before cross rounds the displayed distance to milliarcseconds.
        let candidate = rows
            .iter()
            .min_by(|a, b| q.pos.separation(&a.pos).total_cmp(&q.pos.separation(&b.pos)))
            .map(|r| cross(&service, r, q.pos, q.error, FLOOR, year));
        if let Some((m, true)) = candidate {
            self.with_records += 1;
            self.records.push(Match { kind: Kind::Unknown, ..m });
            if incomplete {
                self.missing_parts.push(format!("{service}: incomplete response. A closer candidate may be missing."));
            }
        } else if incomplete {
            self.failed += 1;
            self.failures.push(Failure {
                service,
                reason: "Incomplete response (row limit or missing positions). No usable nearby candidate.".into(),
                problem: None,
            });
        } else {
            self.empty += 1;
        }
    }
}

/// The standard leaves the base address ending in `?` or `&`, but not all of them do.
pub fn cone_address(base: &str, p: Position, radius: f64) -> Result<Url, Error> {
    let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !k.is_empty() && !["ra", "dec", "sr"].contains(&k.to_lowercase().as_str()))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    u.query_pairs_mut().clear().extend_pairs(kept).extend_pairs([
        ("RA", format!("{:.7}", p.ra)),
        ("DEC", format!("{:.7}", p.dec)),
        ("SR", format!("{:.7}", radius / 3600.0)),
    ]);
    Ok(u)
}

/// The broad footprint lookup includes all-sky catalogues. A blank
/// HTTP 200, or a reply listing only image surveys, cannot establish
/// that there are no extra tables. Check before excluding core sources.
fn discovered_tables<'a>(ids: impl IntoIterator<Item = &'a str>, core: &[Source]) -> Result<Vec<Target>, String> {
    let mut names: Vec<_> = ids
        .into_iter()
        .filter_map(|i| i.strip_prefix("CDS/"))
        .filter(|t| t.contains('/') && !t.starts_with("P/") && !t.starts_with("C/"))
        .collect();
    if names.is_empty() {
        return Err("VizieR: footprint lookup returned no catalogue identifiers".into());
    }
    names.sort_unstable();
    names.dedup();
    Ok(names
        .into_iter()
        .filter(|t| !core.iter().any(|f| f.table == *t))
        .map(|t| Target::Vizier(t.to_string()))
        .collect())
}

impl Engine {
    /// The flag tells whether rows or positions may be missing.
    pub async fn ask_cone(&self, url: &str, p: Position, radius: f64) -> Result<(Vec<Row>, bool), Error> {
        let r = self.net.get(cone_address(url, p, radius)?, MAX_BYTES, 30, false).await?;
        check_status(&r)?;
        let read = point_rows(&String::from_utf8_lossy(&r.body), None, p, radius);
        if let Err(e) = &read {
            trace::spoiled(r.page, e);
        }
        read
    }

    pub async fn ask_vizier(&self, table: &str, p: Position, radius: f64) -> Result<(Vec<Row>, bool), Error> {
        let mut last = Error::Outage("no address".into());
        for base in self.net.order(&VIZIER) {
            let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
            u.query_pairs_mut().extend_pairs([
                ("-source", table),
                ("-c", &vizier_position(p)),
                ("-c.rs", &format!("{radius:.3}")),
                ("-out.max", &VIZIER_LIMIT.to_string()),
                ("-out", "_RAJ2000,_DEJ2000"),
                ("-out", "*meta.id;meta.main"),
                ("-out", "*src.class"),
            ]);
            let r = async {
                let r = self.net.get(u, MAX_BYTES, 40, true).await?;
                check_status(&r)?;
                let read = point_rows(r.text()?, Some(table), p, radius);
                if let Err(e) = &read {
                    trace::spoiled(r.page, e);
                }
                read
            };
            match r.await {
                Ok(v) => return Ok(v),
                // A mirror may lack a table that another one has.
                Err(e) if !matches!(last, Error::Contract(_)) => last = e,
                Err(_) => {}
            }
        }
        Err(last)
    }

    /// Discover the additional tables once per position or field. Never
    /// turn a missing registry or an unsuccessful footprint lookup into
    /// an empty catalogue result.
    pub(crate) async fn discover(&self, core: &[Source], pos: Position) -> (Vec<Target>, Vec<String>) {
        let mut missing = vec![];
        let mut targets = vec![];
        match self.covering("ID=CDS/*", pos).await {
            Ok(ids) => match discovered_tables(ids.iter().map(String::as_str), core) {
                Ok(found) => targets.extend(found),
                Err(message) => missing.push(message),
            },
            Err(e) => missing.push(format!("VizieR: {}", clean(&e.to_string()))),
        }
        if let Err(e) = registry::refresh(self, false).await {
            missing.push(format!("registry update: {}", clean(&e.to_string())));
        }
        let services = registry::services(self, usize::MAX >> 1);
        if services.is_empty() {
            missing.push("registry: no list of services".into());
        }
        targets.extend(services.into_iter().map(Target::Cone));
        (targets, missing)
    }

    pub async fn sweep(self: Arc<Self>, core: &[Source], q: Question, year: f64) -> Sweep {
        let start = Instant::now();
        let (targets, missing_parts) = self.discover(core, q.pos).await;
        let mut s = Sweep { asked: targets.len(), missing_parts, ..Sweep::default() };

        let radius = (SIGMA_MARGINAL * q.error.hypot(FLOOR) + 1.0).max(5.0);
        let streak: Arc<Mutex<HashMap<String, u32>>> = Arc::default();
        let queues: Arc<Mutex<HashMap<String, Arc<Semaphore>>>> = Arc::default();
        let mut tasks = JoinSet::new();
        for t in targets {
            let (me, streak, queues) = (self.clone(), streak.clone(), queues.clone());
            tasks.spawn(async move {
                let (label, host) = match &t {
                    Target::Vizier(n) => (format!("vizier:{n}"), "vizier".to_string()),
                    Target::Cone(c) => {
                        let h = Url::parse(&c.url).ok().and_then(|u| u.host_str().map(str::to_string));
                        (format!("{} · {}", vo_id(&c.url), c.title), h.unwrap_or_default())
                    }
                };
                let count = |f: &dyn Fn(u32) -> u32| {
                    let mut m = streak.lock().unwrap_or_else(|e| e.into_inner());
                    let v = m.entry(host.clone()).or_default();
                    *v = f(*v);
                    *v
                };
                let queue = {
                    let mut m = queues.lock().unwrap_or_else(|e| e.into_inner());
                    m.entry(host.clone()).or_insert_with(|| Arc::new(Semaphore::new(per_host(&host)))).clone()
                };
                let turn = queue.acquire().await;
                let mut problem = trace::Problem::LeftAlone;
                let r = if count(&|n| n) >= GIVE_UP {
                    Err(Error::Outage(format!("{host}: too many failures in a row, left alone")))
                } else {
                    let ask = async {
                        match &t {
                            Target::Vizier(n) => me.ask_vizier(n, q.pos, radius).await,
                            Target::Cone(c) => me.ask_cone(&c.url, q.pos, radius).await,
                        }
                    };
                    let (r, attempts) = trace::follow(&label, ask).await;
                    if let Err(e) = &r {
                        problem = trace::main_problem(&attempts, Some(e));
                    }
                    r
                };
                drop(turn);
                count(&|n| if matches!(r, Err(Error::Outage(_))) { n + 1 } else { 0 });
                (label, r, problem)
            });
        }
        let mut told = Instant::now();
        let mut done = 0;
        while let Some(x) = tasks.join_next().await {
            done += 1;
            if told.elapsed() > Duration::from_secs(5) && std::io::stderr().is_terminal() {
                let _ = write!(std::io::stderr(), "\rsweep: {done}/{} ({} s) ", s.asked, start.elapsed().as_secs());
                told = Instant::now();
            }
            let Ok((label, r, problem)) = x else {
                s.failed += 1;
                continue;
            };
            match r {
                Err(e) => {
                    s.failed += 1;
                    s.failures.push(Failure {
                        service: clean(&label),
                        reason: clean(&e.to_string()),
                        problem: Some(problem),
                    });
                }
                Ok((rows, incomplete)) => s.retain(&label, &rows, incomplete, q, year),
            }
        }
        if std::io::stderr().is_terminal() {
            let _ = writeln!(std::io::stderr());
        }
        s.records.sort_by(|a, b| a.separation_arcsec.total_cmp(&b.separation_arcsec));
        s.missing_parts.sort();
        s.failures.sort_by(|a, b| a.service.cmp(&b.service));
        s.seconds = start.elapsed().as_secs();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Observatory;

    const P: Position = Position { ra: 10., dec: 0. };
    const ROW: &str = "<TR><TD>10</TD><TD>0</TD></TR>";

    fn xml(rows: &str, status: &str) -> String {
        format!(
            r#"<VOTABLE><RESOURCE><TABLE name="A/Example">
        <FIELD name="_RAJ2000" datatype="double" unit="deg" ucd="pos.eq.ra;meta.main"/>
        <FIELD name="_DEJ2000" datatype="double" unit="deg" ucd="pos.eq.dec;meta.main"/>
        <DATA><TABLEDATA>{rows}</TABLEDATA></DATA>
        </TABLE><INFO name="QUERY_STATUS" value="{status}"/></RESOURCE></VOTABLE>"#
        )
    }

    fn keep(s: &mut Sweep, xml: &str, vizier: Option<&str>) {
        let q = Question { pos: P, error: 0.1, date: chrono::Utc::now(), observatory: Observatory::EARTH_CENTRE };
        let (rows, incomplete) = point_rows(xml, vizier, P, 10.).unwrap();
        s.asked += 1;
        s.retain("sample", &rows, incomplete, q, 2025.);
    }

    #[test]
    fn incomplete_tables_are_never_empty_or_complete_even_if_they_have_a_candidate() {
        for vizier in [Some("A/Example"), None] {
            let mut s = Sweep::default();
            keep(&mut s, &xml("", "OK"), vizier);
            keep(&mut s, &xml(ROW, "OK"), vizier);
            assert!(s.missing_parts.is_empty());
            keep(&mut s, &xml("", "OVERFLOW"), vizier);
            keep(&mut s, &xml(ROW, "OVERFLOW"), vizier);
            keep(&mut s, &xml(&format!("{ROW}<TR><TD/><TD>0</TD></TR>"), "OK"), vizier);
            assert_eq!((s.empty, s.failed, s.with_records), (1, 1, 3));
            assert_eq!(s.missing_parts.len(), 2);
            assert_eq!(s.failures.len(), 1);
            assert!(s.records.iter().all(|m| m.compatible && !m.reliable && m.kind == Kind::Unknown));
            assert_eq!(point_rows(&xml(&ROW.repeat(VIZIER_LIMIT), "OK"), vizier, P, 10.).unwrap().1, vizier.is_some());
            for bad in [xml(ROW, "ERROR"), xml(ROW, "OK").replace("10", "20"), xml(ROW, "OK").replace("10", "730")] {
                assert!(point_rows(&bad, vizier, P, 10.).is_err());
            }
        }
    }

    #[test]
    fn computed_positions_override_legacy_axes_and_must_be_unique() {
        let doc = xml("<TR><TD>280</TD><TD>12</TD><TD>10</TD><TD>0</TD></TR>", "OK").replace(
            r#"<TABLE name="A/Example">"#,
            r#"<TABLE name="A/Example">
            <FIELD name="a" datatype="double" unit="deg" ucd="POS_EQ_RA_MAIN"/>
            <FIELD name="d" datatype="double" unit="deg" ucd="POS_EQ_DEC_MAIN"/>"#,
        );
        let (rows, cut) = point_rows(&doc, Some("A/Example"), P, 10.).unwrap();
        assert!(!cut && rows[0].pos.separation(&P) < 1e-8);
        assert!(point_rows(&doc.replace("name=\"a\"", "name=\"_RAJ2000\""), Some("A/Example"), P, 10.).is_err());
        let gcvs = include_str!("../tests/samples/gcvs.xml");
        assert!(
            !point_rows(gcvs, Some("B/gcvs/gcvs_cat"), Position { ra: 291.3663, dec: 42.7844 }, 5.)
                .unwrap()
                .0
                .is_empty()
        );
        let old = include_str!("../tests/samples/dtd_cone.xml");
        assert!(!point_rows(old, None, Position { ra: 102.2, dec: 28.5 }, 1800.).unwrap().0.is_empty());
    }

    #[test]
    fn vizier_checks_the_returned_catalogue_even_for_a_valid_empty_table() {
        let doc = include_str!("../tests/samples/sweep_vizier.xml");
        let p = Position { ra: 187.2779, dec: 2.0524 };
        let (rows, cut) = point_rows(doc, Some("J/AJ/130/1418/table1"), p, 5.).unwrap();
        assert!(!cut && rows[0].name == "3C 273" && rows[0].class.as_deref() == Some("Q"));
        assert!(point_rows(doc, Some("J/AJ/130/1418/table2"), p, 5.).is_err());
        let empty = include_str!("../tests/samples/gcvs_empty.xml");
        assert!(point_rows(empty, Some("B/gcvs/gcvs_cat"), p, 2.).unwrap().0.is_empty());
        assert!(point_rows(empty, Some("B/other"), p, 2.).is_err());
        let unnamed = xml(ROW, "OK").replace(r#" name="A/Example""#, "");
        assert!(point_rows(&unnamed, None, P, 10.).is_ok());
        assert!(point_rows(&unnamed, Some("A/Example"), P, 10.).is_err());
    }

    #[test]
    fn blank_discovery_is_distinct_from_no_additional_catalogues() {
        let core: [Source; 1] = [toml::from_str(include_str!("../sources/gcvs.toml")).unwrap()];
        assert!(discovered_tables([], &core).is_err());
        assert!(discovered_tables(["CDS/P/images", "CDS/C/service", "CDS/SIMBAD"], &core).is_err());
        assert!(discovered_tables(["CDS/B/gcvs/gcvs_cat"], &core).unwrap().is_empty());
        let targets = discovered_tables(["CDS/J/extra", "CDS/B/gcvs/gcvs_cat", "CDS/J/extra"], &core).unwrap();
        assert!(matches!(targets.as_slice(), [Target::Vizier(t)] if t=="J/extra"));
    }

    #[test]
    fn replay_checks_saved_positions_and_coverage_without_requiring_new_metadata() {
        use serde_json::json;
        let mut outcome: Value =
            serde_json::from_str(include_str!("../tests/samples/identify_d6_answer.json")).unwrap();
        validate_saved(&outcome).unwrap();
        outcome.as_object_mut().unwrap().remove("sweep");
        validate_saved(&outcome).unwrap();

        // Same saved row and precision as the historical identify replay
        // fixture. Failure diagnostics did not always carry a problem code.
        let mut record = outcome["matches"][0].clone();
        record["source"] = json!("vizier:sample/table");
        outcome["sweep"] = json!({"asked":3, "with_records":1,"empty":1,"failed":1,"seconds":12,
            "records":[record],"missing_parts":["Stale registry"],
            "failures":[{"service":"Unavailable table","reason":"Time limit"}]});
        validate_saved(&outcome).unwrap();
        let mut distant = outcome.clone();
        let row = &mut distant["sweep"]["records"][0];
        row["position"] = json!({"ra":0.1, "dec":84.0});
        row["separation_arcsec"] = json!(0.001);
        row["compatible"] = json!(true);
        assert!(validate_saved(&distant).is_err());
        for (key, value) in [
            ("compatible", json!(false)),
            ("separation_arcsec", json!(0.001)),
            ("position", json!({"ra":510.10571,"dec":2.19321})),
        ] {
            let mut bad = outcome.clone();
            bad["sweep"]["records"][0][key] = value;
            assert!(validate_saved(&bad).is_err());
        }
        let s = json!({"asked":1,"with_records":0,"failed":0,"empty":0,"records":[],"missing_parts":[],"failures":[]});
        outcome["sweep"] = s;
        assert!(validate_saved(&outcome).is_err());
        outcome["sweep"]["empty"] = json!(1);
        validate_saved(&outcome).unwrap();
        outcome["sweep"]["with_records"] = json!(u64::MAX);
        assert!(validate_saved(&outcome).is_err());
    }

    #[test]
    fn replay_accepts_a_serialized_real_vizier_reply_and_marginal_candidates() {
        let p = Position { ra: 187.2779, dec: 2.0524 };
        let q = Question { pos: p, error: 0.1, date: chrono::Utc::now(), observatory: Observatory::EARTH_CENTRE };
        let doc = include_str!("../tests/samples/sweep_vizier.xml");
        let (rows, cut) = point_rows(doc, Some("J/AJ/130/1418/table1"), p, 5.).unwrap();
        let mut s = Sweep { asked: 2, ..Sweep::default() };
        s.retain("vizier:J/AJ/130/1418/table1", &rows, cut, q, 2025.);
        let near = Row::new("other".into(), Position { ra: p.ra, dec: p.dec + 4. / 3600. });
        s.retain("Old VO title", &[near], true, q, 2025.);
        assert!(!s.records[1].compatible);
        let mut saved = serde_json::json!({"position":p,"error_arcsec":q.error,"sweep":s});
        validate_saved(&saved).unwrap();
        saved["sweep"]["records"][1]["compatible"] = Value::Bool(true);
        assert!(validate_saved(&saved).is_err());
    }

    #[test]
    fn nearest_uses_unrounded_distances() {
        let mut s = Sweep::default();
        keep(&mut s, &xml(&format!("{}{ROW}", ROW.replace("10", "10.0000001")), "OK"), Some("A/Example"));
        assert_eq!(s.records[0].position.ra, P.ra);
    }
}
