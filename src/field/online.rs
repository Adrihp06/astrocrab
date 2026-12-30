//! Exactly one cone per applicable service. Use the existing source contracts
//! and transport limits, but keep validated rows from a cut answer separate.
use super::{
    Cone,
    catalogue::{Catalogue, Record, Service, Status},
    local::sha256,
};
use crate::{
    annotate::Cat,
    engine::{self, Ask, Engine},
    geo::{Motion, Observatory},
    model::{Error, Row, clean},
    net,
    sources::{self, Protocol, Source},
    store, trace, votable,
};
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

pub(super) const LIMIT: usize = 5000;

struct Answer {
    columns: Vec<Value>,
    rows: Vec<Record>,
    received: usize,
    cut: bool,
    hash: Option<String>,
}

fn record(source: &Source, row: Row, n: usize, data: Vec<String>) -> Result<Record, Error> {
    let mut cat = Cat::new(clean(&row.name), row.pos);
    cat.sources.push(source.id.clone());
    cat.motion = match row.pm {
        Some((ra, dec)) => Motion::from_columns(row.pos, row.epoch, Some(ra), Some(dec)).map_err(Error::Contract)?,
        None => None,
    };
    cat.kind = Some(row.kind);
    cat.class = row.class;
    cat.error_arcsec = row.error;
    if let Some(m) = row.magnitude {
        cat.magnitude = Some(m.value);
        cat.band = Some(m.band);
        cat.magnitude_source = Some(source.id.clone());
    }
    cat.redshift = row.redshift;
    cat.redshift_source = cat.redshift.map(|_| source.id.clone());
    if let Some(outline) = row.outline {
        cat.diameter_arcmin = outline.diameter_arcmin;
        cat.axis_ratio = outline.axis_ratio;
        cat.angle = outline.angle;
    }
    let mut r = Record::new(cat, n, data);
    r.date = row.date;
    r.reliable = Some(row.reliable);
    Ok(r)
}

fn parse(source: &Source, field: Cone, text: &str) -> Result<Answer, Error> {
    let expected = (source.protocol == Protocol::Vizier).then_some(source.table.as_str());
    let (mut t, overflow) = votable::read_for(text, source.protocol == Protocol::Tap, expected)?;
    let received = t.rows.len();
    let cut = overflow || received > LIMIT;
    t.rows.truncate(LIMIT);
    let mut indices = vec![];
    let normalized = engine::interpret_rows(source, &t, |i| indices.push(i))?;
    engine::inside(&normalized, field.pos(), field.radius_arcsec)?;
    let columns = t.columns.into_iter().map(|col| json!({"name":col.name,"unit":col.unit,"ucd":col.ucd})).collect();
    let rows = normalized
        .into_iter()
        .zip(indices)
        .map(|(r, i)| record(source, r, i + 1, std::mem::take(&mut t.rows[i])))
        .collect::<Result<_, _>>()?;
    Ok(Answer { columns, rows, received, cut, hash: Some(sha256(text.as_bytes())) })
}

async fn get(engine: &Engine, f: &Source, field: Cone) -> Result<Answer, Error> {
    let ask = Ask {
        pos: field.pos(),
        radius: field.radius_arcsec,
        date: Utc::now(),
        observatory: Observatory::EARTH_CENTRE,
        kinds: &[],
    };
    if f.protocol.is_local() {
        // TNS and the exoplanet list use the project's local indexes.
        let found = engine.ask(f, ask).await?;
        let received = found.len();
        let rows = found
            .into_iter()
            .take(LIMIT)
            .enumerate()
            .map(|(i, r)| record(f, r, i + 1, vec![]))
            .collect::<Result<_, _>>()?;
        return Ok(Answer { columns: vec![], rows, received, cut: received > LIMIT, hash: None });
    }
    let base = engine.net.order(&f.urls).into_iter().next().ok_or_else(|| Error::Contract("no address".into()))?;
    if let Some(err) = engine.net.left_alone(&net::host_of(base)) {
        return Err(err);
    }
    let result = engine.net.get(engine::address(f, base, ask)?, engine::MAX_BYTES, f.seconds, true).await?;
    net::check_status(&result)?;
    let parsed = parse(f, field, result.text()?);
    if let Err(e) = &parsed {
        trace::spoiled(result.page, e)
    }
    parsed
}

async fn fetch(engine: Arc<Engine>, f: Source, field: Cone) -> Result<Answer, Error> {
    let start = Instant::now();
    let (result, attempts) = trace::follow(&f.id, get(&engine, &f, field)).await;
    let problem = result.as_ref().err().map(|e| engine.explain(&f, &attempts, e).problem);
    engine.log("field", &[store::Entry::new(&f.id, start.elapsed().as_millis() as u64, problem, &attempts)]);
    result
}

async fn request<F, Fut>(c: &mut Catalogue, all: Vec<Source>, field: Cone, ask: F) -> Result<(), String>
where
    F: Fn(Source, Cone) -> Fut,
    Fut: Future<Output = Result<Answer, Error>> + Send + 'static,
{
    let stamp = Utc::now().to_rfc3339();
    let mut pending = vec![];
    // Start the whole batch first, but preserve configuration order even
    // when the network answers in a different order each time.
    for mut f in crate::identify::services(all, false) {
        f.max_rows = LIMIT as u32;
        f.fast_star_radius = None;
        let mut service = Service::new(f.id.clone(), f.title.clone(), Some(field));
        service.error_floor_arcsec = Some(f.error_floor);
        service.table = (!f.table.is_empty()).then_some(f.table.clone());
        service.all_sky = Some(f.all_sky);
        service.row_limit = Some(LIMIT);
        service.queried_utc = Some(stamp.clone());
        service.backup_of = f.backup_of.clone();
        if !f.reliable {
            service.limitations.push("Classification from this source is not considered reliable.".into());
        }
        if f.protocol.is_local() {
            service.limitations.push("Searched the local index under its normal freshness rules.".into());
        }
        if !f.constraints.is_empty() {
            let cuts =
                f.constraints.iter().map(|(name, value)| format!("{name} {value}")).collect::<Vec<_>>().join(", ");
            service.limitations.push(format!("Configured catalogue constraints: {cuts}"));
        }
        if !f.ignore.is_empty() {
            service.limitations.push(format!("Classes excluded by the source configuration: {}", f.ignore.join(", ")));
        }
        let task = if f.backup_of.is_some() {
            service.status = Status::NotAsked;
            service.queried_utc = None;
            service.reason = Some("Alternate route excluded from the single field request.".into());
            None
        } else {
            Some(tokio::spawn(ask(f, field)))
        };
        pending.push((service, task));
    }
    for (mut service, task) in pending {
        let Some(task) = task else {
            c.add_service(service);
            continue;
        };
        let answer = task.await.map_err(|e| format!("{}: {e}", service.source))?;
        match answer {
            Err(e) => {
                service.status = if matches!(e, Error::Truncated(_)) { Status::Truncated } else { Status::Failed };
                service.reason = Some(clean(&e.to_string()));
                c.add_service(service);
            }
            Ok(a) => {
                service.received = a.received;
                service.columns = a.columns;
                service.response_sha256 = a.hash;
                if a.cut {
                    service.status = Status::Truncated;
                    service.reason =
                        Some(format!("Incomplete response. Retained {} validated rows, limit {LIMIT}.", a.rows.len()));
                }
                let index = c.add_service(service);
                for r in a.rows {
                    c.add_record(index, r)
                }
            }
        }
    }
    Ok(())
}

pub(super) fn ask(c: &mut Catalogue, field: Cone, verbose: bool, extended: bool) -> Result<(), String> {
    let sources = sources::load()?;
    if verbose {
        trace::tell_live()
    }
    let engine = Arc::new(Engine::new(false)?);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    engine.recall_down();
    let result = runtime.block_on(async {
        request(c, sources.clone(), field, |f, q| fetch(engine.clone(), f, q)).await?;
        if extended {
            super::extended::request(c, field, engine.clone(), &sources).await?;
        }
        Ok(())
    });
    engine.save_down();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{field::Options, geo::Position};
    use clap::Parser;
    use std::sync::Mutex;

    fn sample() -> Source {
        toml::from_str(include_str!("../../sources/gcvs.toml")).unwrap()
    }
    fn table(entries: &str, status: &str) -> String {
        format!(
            r#"<VOTABLE><RESOURCE><TABLE name="B/gcvs/gcvs_cat">
        <FIELD name="GCVS" datatype="char" arraysize="*"/>
        <FIELD name="_RAJ2000" datatype="double" unit="deg"/>
        <FIELD name="_DEJ2000" datatype="double" unit="deg"/>
        <FIELD name="VarType" datatype="char" arraysize="*"/>
        <DATA><TABLEDATA>{entries}</TABLEDATA></DATA>
        </TABLE><INFO name="QUERY_STATUS" value="{status}"/></RESOURCE></VOTABLE>"#
        )
    }
    const ROW: &str = "<TR><TD>RR Lyr</TD><TD>291.3662917</TD><TD>42.7843611</TD><TD>RRAB</TD></TR>";
    fn cone() -> Cone {
        Cone::new(Position::new(291.3662917, 42.7843611).unwrap(), 30.)
    }

    #[test]
    fn one_question_per_source_even_when_empty_failed_or_cut() {
        #[derive(Parser)]
        struct Args {
            #[command(flatten)]
            options: Options,
        }
        let options =
            Args::parse_from(["field", "--centre", "291.3662917,42.7843611", "--radius", "30", "--online"]).options;
        let mut c = Catalogue::new(&options);
        let mut sources: Vec<_> = ["gcvs", "cut", "empty", "offline"]
            .into_iter()
            .map(|code| Source { id: code.into(), ..sample() })
            .collect();
        sources.push(Source { protocol: Protocol::Skybot, id: "ephemerides".into(), ..sample() });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let calls = seen.clone();
        let mock = move |f: Source, q: Cone| {
            calls.lock().unwrap().push(f.id.clone());
            async move {
                assert_eq!(q.pos(), cone().pos());
                assert_eq!(q.radius_arcsec, 30.);
                assert_eq!(f.max_rows, LIMIT as u32);
                match f.id.as_str() {
                    "offline" => Err(Error::Outage("no reply".into())),
                    "empty" => parse(&f, q, &table("", "OK")),
                    "cut" => parse(&f, q, &table(ROW, "OVERFLOW")),
                    "gcvs" => parse(&f, q, &table(ROW, "OK")),
                    _ => panic!("unexpected source"),
                }
            }
        };
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(request(&mut c, sources, cone(), mock)).unwrap();
        c.prepare(cone(), None, None, &mut vec![]);
        assert_eq!(*seen.lock().unwrap(), ["gcvs", "cut", "empty", "offline"]);
        assert_eq!(c.objects.len(), 2);
        assert_eq!(c.objects[0].cat.name, "RR Lyr");
        assert_eq!(c.objects[0].cat.class.as_deref(), Some("RRAB"));
        assert_ne!(c.objects[0].service_id, c.objects[1].service_id);
        assert_eq!(c.objects[1].data[3], "RRAB");
        assert_eq!(c.services[0].columns[1]["unit"], "deg");
        assert_eq!(c.services[1].status, Status::Truncated);
        assert_eq!(c.services[2].status, Status::Empty);
        assert_eq!(c.services[3].status, Status::Failed);
        assert!(c.has_gaps() && !c.complete);
        let counts = crate::field::matching::counts(&[], &c);
        assert_eq!(counts["responses"], 3);
        assert_eq!(counts["truncated_services"], 1);
    }
    #[test]
    fn original_rows_do_not_shift_past_ignored_classes_and_bad_tables_fail_closed() {
        let mut f = sample();
        f.ignore.push("skip".into());
        let rows = format!("{}{ROW}", ROW.replace("RRAB", "skip").replace("RR Lyr", "ignored"));
        let answer = parse(&f, cone(), &table(&rows, "OK")).unwrap();
        assert_eq!(answer.received, 2);
        assert_eq!(answer.rows.len(), 1);
        assert_eq!(answer.rows[0].row, 2);
        assert_eq!(answer.rows[0].data[0], "RR Lyr");
        assert!(parse(&f, cone(), &table(ROW, "OK").replace("291.3662917", "192.0")).is_err());
        assert!(parse(&f, cone(), &table(ROW, "OK").replace("deg", "hour")).is_err());
        assert!(parse(&f, cone(), "<VOTABLE>").is_err());
        assert!(parse(&f, cone(), &table(ROW, "OK").replace("B/gcvs/gcvs_cat", "B/other")).is_err());
        assert!(parse(&f, cone(), include_str!("../../tests/samples/gcvs.xml")).is_ok());
    }
    #[test]
    fn the_extra_row_exposes_silent_truncation() {
        let mut f = sample();
        f.max_rows = LIMIT as u32;
        let answer = parse(&f, cone(), &table(&ROW.repeat(LIMIT + 1), "OK")).unwrap();
        assert!(answer.cut);
        assert_eq!(answer.rows.len(), LIMIT);
        assert_eq!(answer.received, LIMIT + 1);
    }
}
