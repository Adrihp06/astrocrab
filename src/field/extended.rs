//! Optional VizieR and VO Cone Search layer for a whole frame.
//!
//! Share discovery and coordinate parsing with look --all. Unlike a point
//! sweep, retain every returned row with usable coordinates, including its
//! cells, for the spatial join. Never infer distances, bands or types from
//! arbitrary column names, or use these rows to calibrate the frame.
use super::{
    Cone,
    catalogue::{Catalogue, Record, Service, Status},
    local::sha256,
    online::LIMIT,
};
use crate::{
    annotate::Cat,
    engine::{self, Engine},
    model::{Error, Kind, clean},
    net,
    sources::Source,
    sweep::{self, Target},
    trace, votable,
};
use chrono::Utc;
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;

// Each answer may already be 8 MB on the wire, and VOTable cells take
// additional space. Bound both simultaneous parsing and resident data.
const PARALLEL: usize = 6;
const MAX_EXTRA_ROWS: usize = 65_536;
const MAX_EXTRA_BYTES: usize = 48 << 20;
const LIMIT_NOTICE: &str =
    "The extended field search reached its row or memory budget. Use a smaller field or a local catalogue.";

struct Answer {
    rows: Vec<Record>,
    columns: Vec<Value>,
    rejected: Vec<usize>,
    received: usize,
    cut: bool,
    digest: String,
}

fn entry(target: &Target, field: Cone) -> Service {
    let (id, name, table) = match target {
        Target::Vizier(t) => {
            let code = clean(t);
            (format!("vizier:{code}"), format!("VizieR {code}"), Some(code))
        }
        Target::Cone(s) => {
            // Different services can have identical display titles. Don't
            // publish arbitrary registry query strings as catalogue IDs.
            (sweep::vo_id(&s.url), format!("VO · {}", clean(&s.title)), None)
        }
    };
    let mut s = Service::new(id, name, Some(field));
    s.error_floor_arcsec = Some(1.);
    s.table = table;
    s.row_limit = Some(LIMIT);
    s.limitations.push("Extended search. Positional candidates only. Published classes and columns have not been independently checked. No proper-motion correction.".into());
    s
}

fn url(t: &Target, cone: Cone, base: &str) -> Result<Url, Error> {
    match t {
        Target::Cone(s) => sweep::cone_address(&s.url, cone.pos(), cone.radius_arcsec),
        Target::Vizier(table) => {
            let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
            u.query_pairs_mut().extend_pairs([
                ("-source", table.as_str()),
                ("-c", &engine::vizier_position(cone.pos())),
                ("-c.rs", &format!("{:.5}", cone.radius_arcsec)),
                ("-out.max", &(LIMIT + 1).to_string()),
                ("-out.add", "_RAJ2000,_DEJ2000"),
                ("-out.all", "1"),
            ]);
            Ok(u)
        }
    }
}

fn parse(body: &str, vizier: Option<&str>, field: Cone) -> Result<Answer, Error> {
    let (mut t, cut) = votable::read_for(body, false, vizier)?;
    let received = t.rows.len();
    let cut = cut || received > LIMIT;
    t.rows.truncate(LIMIT);
    let columns = t.columns.iter().map(|c| json!({"name":c.name,"unit":c.unit,"ucd":c.ucd})).collect();
    if vizier.is_some() {
        // Use the requested decimal J2000 pair, leaving the published UCDs
        // intact in the report. Never substitute a native, possibly B1950 pair.
        sweep::vizier_columns(&mut t)?;
    }
    let mut indices = vec![];
    let positions = sweep::read_cone_at(&t, |i| indices.push(i))?;
    engine::inside(&positions, field.pos(), field.radius_arcsec)?;
    let mut rows = vec![];
    let mut rejected = vec![];
    let mut cursor = 0;
    for (row, i) in positions.into_iter().zip(indices) {
        rejected.extend((cursor..i).map(|j| j + 1));
        cursor = i + 1;
        let mut cat = Cat::new(row.name, row.pos);
        cat.kind = Some(Kind::Unknown);
        cat.class = row.class;
        let mut r = Record::new(cat, i + 1, std::mem::take(&mut t.rows[i]));
        r.reliable = Some(false);
        rows.push(r);
    }
    rejected.extend((cursor..t.rows.len()).map(|j| j + 1));
    Ok(Answer { rows, columns, rejected, received, cut, digest: sha256(body.as_bytes()) })
}

async fn get(engine: &Engine, target: &Target, field: Cone) -> Result<Answer, Error> {
    let bases = engine.net.order(&sweep::VIZIER);
    let base = bases.first().copied().unwrap_or(sweep::VIZIER[0]);
    let u = url(target, field, base)?;
    if let Some(e) = engine.net.left_alone(&net::host_of(u.as_str())) {
        return Err(e);
    }
    let answer = engine.net.get(u, engine::MAX_BYTES, 40, true).await?;
    net::check_status(&answer)?;
    let expected = match target {
        Target::Vizier(name) => Some(name.as_str()),
        Target::Cone(_) => None,
    };
    let result = parse(answer.text()?, expected, field);
    if let Err(e) = &result {
        trace::spoiled(answer.page, e);
    }
    result
}

#[derive(Default)]
struct Budget {
    rows: usize,
    bytes: usize,
}

impl Budget {
    fn full(&self) -> bool {
        self.rows >= MAX_EXTRA_ROWS || self.bytes >= MAX_EXTRA_BYTES
    }
    fn retain(&mut self, c: &mut Catalogue, mut s: Service, answer: Result<Answer, Error>) {
        let reply = match answer {
            Ok(r) => r,
            Err(e) => {
                s.status = if matches!(e, Error::Truncated(_)) { Status::Truncated } else { Status::Failed };
                s.reason = Some(clean(&e.to_string()));
                c.add_service(s);
                return;
            }
        };
        s.received = reply.received;
        s.columns = reply.columns;
        self.bytes += serde_json::to_vec(&s.columns).map_or(0, |v| v.len());
        s.response_sha256 = Some(reply.digest);
        let id = c.add_service(s);
        for n in reply.rejected {
            c.reject(id, n, "missing coordinates");
        }
        let mut capped = false;
        for r in reply.rows {
            // Estimate string storage as well as payload. IDs and derived
            // associations are bounded independently.
            let size = r.data.iter().map(|v| v.len() + std::mem::size_of::<String>()).sum::<usize>();
            self.bytes += size;
            if self.full() {
                capped = true;
                break;
            }
            c.add_record(id, r);
            self.rows += 1;
        }
        if reply.cut || capped {
            let s = &mut c.services[id];
            s.status = Status::Truncated;
            s.reason = Some(if capped {
                LIMIT_NOTICE.into()
            } else {
                format!("Incomplete table. Retained {} rows with positions.", s.records)
            });
        }
    }
}

async fn gather<F, Fut>(
    c: &mut Catalogue,
    field: Cone,
    targets: Vec<Target>,
    missing: Vec<String>,
    ask: F,
) -> Result<(), String>
where
    F: Fn(Target) -> Fut,
    Fut: Future<Output = Result<Answer, Error>> + Send + 'static,
{
    for (i, reason) in missing.into_iter().enumerate() {
        let mut s = Service::new(format!("discovery:{}", i + 1), "Catalogue discovery".into(), Some(field));
        s.status = Status::Failed;
        s.reason = Some(clean(&reason));
        c.add_service(s);
    }
    let tell = std::env::var("ASTROCRAB_VIEW_FIELD_PROGRESS").as_deref() == Ok("1");
    let total = targets.len();
    let mut done = 0usize;
    let mut budget = Budget::default();
    let mut pending = VecDeque::new();
    let mut remaining = targets.into_iter().peekable();
    while !pending.is_empty() || remaining.peek().is_some() {
        while pending.len() < PARALLEL && (!budget.full() || pending.is_empty()) {
            let Some(target) = remaining.next() else {
                break;
            };
            let mut s = entry(&target, field);
            if budget.full() {
                s.status = Status::NotAsked;
                s.reason = Some(LIMIT_NOTICE.into());
                c.add_service(s);
                continue;
            }
            s.queried_utc = Some(Utc::now().to_rfc3339());
            pending.push_back((s, tokio::spawn(ask(target))));
        }
        // Preserve registry order irrespective of response order.
        if let Some((s, job)) = pending.pop_front() {
            let result = job.await.map_err(|e| format!("{}: {e}", s.title))?;
            budget.retain(c, s, result);
            done += 1;
            if tell {
                eprintln!("extended {done}/{total}");
            }
        }
    }
    Ok(())
}

pub(super) async fn request(
    c: &mut Catalogue,
    field: Cone,
    engine: Arc<Engine>,
    sources: &[Source],
) -> Result<(), String> {
    let (targets, missing) = engine.discover(sources, field.pos()).await;
    gather(c, field, targets, missing, |target| {
        let e = engine.clone();
        async move {
            let id = entry(&target, field).source;
            trace::follow(&id, get(&e, &target, field)).await.0
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geo::Position, registry};
    use clap::Parser;

    fn cone() -> Cone {
        Cone::new(Position::new(0.001, -2.).unwrap(), 60.)
    }

    fn catalogue() -> Catalogue {
        #[derive(Parser)]
        struct Args {
            #[command(flatten)]
            options: crate::field::Options,
        }
        let no = ["field", "--centre", "0.001,-2", "--radius", "60", "--all"];
        assert!(Args::try_parse_from(no).is_err());
        assert!(Args::try_parse_from(no.into_iter().chain(["--offline"])).is_err());
        Catalogue::new(&Args::parse_from(no.into_iter().chain(["--online"])).options)
    }

    const HERE: &str = "<TR><TD>α star</TD><TD>359.999</TD><TD>-2.0</TD><TD>0.42</TD></TR>";
    const BLANK: &str = "<TR><TD>unknown</TD><TD></TD><TD></TD><TD>1</TD></TR>";
    fn xml(rows: &str, status: &str) -> String {
        format!(
            r#"<VOTABLE><RESOURCE><TABLE name="I/999/a+b">
        <FIELD name="Id" datatype="char" arraysize="*" ucd="meta.id;meta.main"/>
        <FIELD name="_RAJ2000" datatype="double" unit="deg" ucd="pos.eq.ra;meta.main"/>
        <FIELD name="_DEJ2000" datatype="double" unit="deg" ucd="pos.eq.dec;meta.main"/>
        <FIELD name="Value" datatype="double" unit="Jy"/>
        <DATA><TABLEDATA>{rows}</TABLEDATA></DATA>
        </TABLE><INFO name="QUERY_STATUS" value="{status}"/></RESOURCE></VOTABLE>"#
        )
    }
    fn service(n: usize) -> Target {
        Target::Cone(registry::Service {
            title: "Same title".into(),
            url: format!("https://example.org/{n}?RA=3&catalogue=X"),
            test: None,
        })
    }

    #[test]
    fn one_cone_per_table_all_rows_and_columns_no_inferred_flux_or_class() {
        let t = Target::Vizier("I/999/a+b".into());
        let addr = url(&t, cone(), sweep::VIZIER[0]).unwrap();
        let pairs = addr.query_pairs().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(pairs["-source"], "I/999/a+b");
        assert_eq!(pairs["-out.add"], "_RAJ2000,_DEJ2000");
        assert_eq!(pairs["-out.all"], "1");
        assert_eq!(pairs["-c.rs"], "60.00000");
        let u = url(&service(1), cone(), "").unwrap();
        assert_eq!(u.query_pairs().filter(|(k, _)| k == "RA").count(), 1);
        assert!(u.as_str().contains("SR=0.0166667"));
        let doc = xml(&format!("{HERE}{BLANK}{HERE}"), "OK");
        let a = parse(&doc, Some("I/999/a+b"), cone()).unwrap();
        assert_eq!(a.rows.len(), 2);
        assert_eq!(a.received, 3);
        assert_eq!(a.rows[1].row, 3);
        assert_eq!(a.rows[1].data[0], "α star");
        assert_eq!(a.columns[3]["unit"], "Jy");
        assert_eq!(a.rows[1].data[3], "0.42");
        assert_eq!(a.rejected, vec![2]);
        assert_eq!(a.rows[0].reliable, Some(false));
        assert!(a.rows[0].cat.magnitude.is_none());
        assert!(crate::annotate::catalogue::reference_kind(&a.rows[0].cat, Some(false), "").is_none());
        let mut c = catalogue();
        Budget::default().retain(&mut c, entry(&t, cone()), Ok(a));
        assert_eq!(c.services[0].status, Status::Partial);
        assert_eq!(c.services[0].rejected, 1);
        assert!(c.services[0].answered());
        assert_eq!(c.services[0].response_sha256, Some(sha256(doc.as_bytes())));
    }

    #[test]
    fn reject_swapped_axes_wrong_units_unpositioned_or_unrelated_tables() {
        let table = xml(HERE, "OK");
        for bad in [
            table.replace("I/999/a+b", "I/999/other"),
            table.replace("deg", "hour"),
            table.replace("359.999", "270"),
            table.replace("_RAJ2000", "unknown"),
            xml(BLANK, "OK"),
        ] {
            assert!(parse(&bad, Some("I/999/a+b"), cone()).is_err());
        }
        assert!(parse(&table.replace("deg", "hour"), None, cone()).is_err());
        assert!(parse(&xml(HERE, "OVERFLOW"), None, cone()).unwrap().cut);
        let mut c = catalogue();
        let mut b = Budget { rows: MAX_EXTRA_ROWS - 1, bytes: 0 };
        b.retain(&mut c, entry(&service(2), cone()), parse(&xml(&HERE.repeat(2), "OK"), None, cone()));
        assert_eq!(c.services[0].records, 1);
        assert_eq!(c.services[0].status, Status::Truncated);
        assert!(c.has_gaps());
    }

    #[test]
    fn stable_order_and_distinct_origins_with_a_failed_discovery_and_simultaneous_replies() {
        let mut c = catalogue();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let targets = (0..12).map(service).collect();
        rt.block_on(gather(&mut c, cone(), targets, vec!["VizieR unavailable".into()], |t| async move {
            let Target::Cone(s) = t else { unreachable!() };
            if s.url.contains("/0?") {
                tokio::task::yield_now().await
            }
            if s.url.contains("/1?") {
                return Err(Error::Outage("unreachable".into()));
            }
            let rows = if s.url.contains("/2?") { "" } else { HERE };
            parse(&xml(rows, "OK"), None, cone())
        }))
        .unwrap();
        c.prepare(cone(), None, None, &mut vec![]);
        assert_eq!(c.services.len(), 13);
        assert_eq!(c.objects.len(), 10);
        assert!(!c.complete);
        assert_eq!(c.services[0].status, Status::Failed);
        assert_eq!(c.services[1].source, entry(&service(0), cone()).source);
        assert_ne!(c.services[1].source, c.services[2].source);
        assert_eq!(c.services[2].status, Status::Failed);
        assert_eq!(c.services[3].status, Status::Empty);
        let n = crate::field::matching::counts(&[], &c);
        assert_eq!(n["requests"], 12);
        assert_eq!(n["responses"], 11);
        assert_eq!(n["failed_services"], 2);
    }
}
