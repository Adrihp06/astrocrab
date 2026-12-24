//! `--all`: every VizieR catalogue covering the point and every service in the registry.
use crate::engine::{Engine, MAX_BYTES, Question, number, vizier_position};
use crate::geo::Position;
use crate::model::{Error, Kind, Match, Row, SIGMA_MARGINAL, clean, cross};
use crate::net::{check_status, per_host};
use crate::registry::{self, Service};
use crate::sources::Source;
use crate::trace;
use crate::votable::{self, Column, Table};
use reqwest::Url;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const VIZIER: [&str; 3] = [
    "https://vizier.cds.unistra.fr/viz-bin/votable",
    "https://vizier.cfa.harvard.edu/viz-bin/votable",
    "https://vizier.idia.ac.za/viz-bin/votable",
];
/// After this many failures in a row a server is left alone for the rest of the sweep.
const GIVE_UP: u32 = 6;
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
    /// Parts of the sweep that could not even start.
    pub missing_parts: Vec<String>,
    pub records: Vec<Match>,
    pub failures: Vec<Failure>,
}

enum Target {
    Vizier(String),
    Cone(Service),
}

/// Column by meaning (UCD), since each service names its columns its own way.
fn by_ucd(t: &Table, main: &[&str], other: &str) -> Option<usize> {
    let find = |f: &dyn Fn(&Column) -> bool| t.columns.iter().position(f);
    find(&|c| main.contains(&c.ucd.as_str())).or_else(|| find(&|c| c.ucd == other))
}

pub fn read_cone(t: &Table) -> Result<Vec<Row>, Error> {
    let bad = |m: &str| Error::Contract(m.into());
    let ra = by_ucd(t, &["pos.eq.ra;meta.main", "pos_eq_ra_main"], "pos.eq.ra").ok_or_else(|| bad("no RA column"))?;
    let dec =
        by_ucd(t, &["pos.eq.dec;meta.main", "pos_eq_dec_main"], "pos.eq.dec").ok_or_else(|| bad("no Dec column"))?;
    let degrees = |i: usize| {
        let u = t.columns[i].unit.to_lowercase();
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
    for r in &t.rows {
        let (Some(a), Some(d)) = (number(&r[ra], "RA")?, number(&r[dec], "Dec")?) else {
            // Some lists carry entries without coordinates: they cannot be the object asked for.
            continue;
        };
        let text = |i: Option<usize>| i.map(|i| clean(&r[i])).filter(|s| !s.is_empty());
        let pos = Position::new(a.rem_euclid(360.0), d).map_err(Error::Contract)?;
        rows.push(Row { class: text(class), ..Row::new(text(name).unwrap_or_else(|| "(unnamed)".into()), pos) });
    }
    if rows.is_empty() && !t.rows.is_empty() {
        return Err(bad("rows without positions"));
    }
    Ok(rows)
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

impl Engine {
    /// The flag tells whether the answer came cut.
    pub async fn ask_cone(&self, url: &str, p: Position, radius: f64) -> Result<(Vec<Row>, bool), Error> {
        let r = self.net.get(cone_address(url, p, radius)?, MAX_BYTES, 30, false).await?;
        check_status(&r)?;
        let read = votable::read_even_cut(&String::from_utf8_lossy(&r.body), false)
            .and_then(|(t, cut)| Ok((read_cone(&t)?, cut)));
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
                ("-out.max", "200"),
                ("-out", "_RAJ2000,_DEJ2000"),
                ("-out", "*meta.id;meta.main"),
                ("-out", "*src.class"),
            ]);
            let r = async {
                let r = self.net.get(u, MAX_BYTES, 40, true).await?;
                check_status(&r)?;
                let (mut t, cut) = votable::read_even_cut(r.text()?, false)?;
                // The computed J2000 columns are the position; any other is just data.
                let (ra, dec) = (t.column("_RAJ2000")?, t.column("_DEJ2000")?);
                for (i, c) in t.columns.iter_mut().enumerate() {
                    if i == ra {
                        c.ucd = "pos.eq.ra;meta.main".into();
                    } else if i == dec {
                        c.ucd = "pos.eq.dec;meta.main".into();
                    } else if c.ucd.starts_with("pos.eq") {
                        c.ucd.clear();
                    }
                }
                Ok((read_cone(&t)?, cut))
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

    pub async fn sweep(self: Arc<Self>, core: &[Source], q: Question, year: f64) -> Sweep {
        let start = Instant::now();
        let mut s = Sweep::default();
        let mut targets = vec![];
        match self.covering("ID=CDS/*", q.pos).await {
            Ok(ids) => {
                let mut v: Vec<_> = ids
                    .iter()
                    .filter_map(|i| i.strip_prefix("CDS/"))
                    .filter(|t| !core.iter().any(|f| f.table == *t))
                    // Image surveys and SIMBAD share the prefix; catalogues have a table after the slash.
                    .filter(|t| t.contains('/') && !t.starts_with("P/") && !t.starts_with("C/"))
                    .map(str::to_string)
                    .collect();
                v.sort();
                targets.extend(v.into_iter().map(Target::Vizier));
            }
            Err(e) => s.missing_parts.push(format!("VizieR: {}", clean(&e.to_string()))),
        }
        if let Err(e) = registry::refresh(&self, false).await {
            s.missing_parts.push(format!("registry update: {}", clean(&e.to_string())));
        }
        let services = registry::services(&self, usize::MAX >> 1);
        if services.is_empty() {
            s.missing_parts.push("registry: no list of services".into());
        }
        targets.extend(services.into_iter().map(Target::Cone));
        s.asked = targets.len();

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
                        (c.title.clone(), h.unwrap_or_default())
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
                Ok((rows, cut)) => {
                    let near = rows
                        .iter()
                        .map(|r| cross(&clean(&label), r, q.pos, q.error, FLOOR, year))
                        .filter(|m| m.1)
                        .map(|m| m.0)
                        .min_by(|a, b| a.separation_arcsec.total_cmp(&b.separation_arcsec));
                    match near {
                        Some(m) => {
                            s.with_records += 1;
                            s.records.push(Match { kind: Kind::Unknown, ..m });
                        }
                        None if cut => {
                            s.failed += 1;
                            let reason = "answer cut by the source before reaching the object".into();
                            s.failures.push(Failure {
                                service: clean(&label),
                                reason,
                                problem: Some(trace::Problem::TooMuch),
                            });
                        }
                        None => s.empty += 1,
                    }
                }
            }
        }
        if std::io::stderr().is_terminal() {
            let _ = writeln!(std::io::stderr());
        }
        s.records.sort_by(|a, b| a.separation_arcsec.total_cmp(&b.separation_arcsec));
        s.failures.sort_by(|a, b| a.service.cmp(&b.service));
        s.seconds = start.elapsed().as_secs();
        s
    }
}
