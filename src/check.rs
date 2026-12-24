//! Canaries: known objects and known gaps that prove each source is still read correctly.
use crate::engine::{Ask, Engine};
use crate::geo::{Observatory, Position};
use crate::model::{Error, Row, clean};
use crate::registry;
use crate::sources::{Canary, CanaryKind, Source};
use crate::store;
use crate::trace::{self, Attempt, Failure};
use chrono::Utc;
use serde::Serialize;
use std::sync::Arc;
use tokio::task::JoinSet;

#[derive(Debug, Serialize)]
pub struct Checked {
    pub source: String,
    pub result: &'static str,
    pub detail: Option<String>,
    pub quarantined: bool,
    pub ms: u64,
    pub failure: Option<Failure>,
    /// Every request made
    pub attempts: Vec<Attempt>,
}

/// Compares what came back with what is known. Apart from the network so it can be tested.
pub fn judge(c: &Canary, rows: &[Row]) -> Result<(), Error> {
    let bad = |m: String| Err(Error::Contract(m));
    match c.kind {
        CanaryKind::Empty if rows.is_empty() => Ok(()),
        CanaryKind::Empty => bad(format!("expected nothing and got {} rows", rows.len())),
        CanaryKind::Known => {
            let wanted = c.name.as_deref().unwrap_or("");
            let Some(f) = rows.iter().find(|f| f.name == wanted) else {
                return bad(format!("{wanted} is missing"));
            };
            let s = Position { ra: c.ra, dec: c.dec }.separation(&f.pos);
            if s > c.tolerance {
                return bad(format!("{wanted} is {s:.2}\" away from its place"));
            }
            if c.class.is_some() && c.class != f.class {
                return bad(format!("{wanted} was {:?} and now is {:?}", c.class, f.class));
            }
            Ok(())
        }
    }
}

/// `other` goes in the same request, as in a lookup, to prove that shared answers are read well too.
async fn one(e: &Engine, f: &Source, other: Option<&Source>) -> Result<(), Error> {
    for c in &f.canaries {
        let pos = Position::new(c.ra, c.dec).map_err(Error::Contract)?;
        let date = match &c.date {
            Some(t) => t.parse().map_err(|_| Error::Contract("invalid canary date".into()))?,
            None => Utc::now(),
        };
        judge(
            c,
            &e.ask(
                f,
                Ask {
                    pos,
                    radius: c.radius.unwrap_or(f.radius),
                    date,
                    observatory: Observatory::EARTH_CENTRE,
                    kinds: &[],
                },
            )
            .await?,
        )?;
        if let (CanaryKind::Known, Some(other)) = (c.kind, other) {
            let radius = c.radius.unwrap_or(f.radius);
            // Without a shared answer, lookups ask one by one: slower, and just as right.
            if let Some(Some(rows)) = e.ask_together(&[f, other], pos, &[radius, radius]).await.first() {
                judge(c, rows)?;
            }
        }
    }
    Ok(())
}

pub async fn sources(e: Arc<Engine>, list: Vec<Source>) -> Vec<Checked> {
    let mut t = JoinSet::new();
    let sharing: Vec<Source> = crate::sources::load().unwrap_or_default().into_iter().filter(Source::shares).collect();
    for (n, f) in list.into_iter().enumerate() {
        let e = e.clone();
        let other = sharing.iter().find(|o| f.shares() && o.id != f.id && o.urls == f.urls).cloned();
        t.spawn(async move {
            let start = std::time::Instant::now();
            let (r, attempts) = trace::follow(&f.id, one(&e, &f, other.as_ref())).await;
            let failure = r.as_ref().err().map(|x| {
                // The answer was well formed, but what it says is wrong: no request shows that.
                let spotless = !attempts.iter().any(|a| a.problem.is_some());
                let attempts = if spotless { &[] } else { attempts.as_slice() };
                e.explain(&f, attempts, x)
            });
            let ms = start.elapsed().as_millis() as u64;
            e.log("check", &[store::Entry::new(&f.id, ms, failure.as_ref().map(|x| x.problem), &attempts)]);
            if let Err(x) = e.with_db(|d| store::record(d, &f.id, &r)) {
                eprintln!("could not save the check of {}: {x}", f.id);
            }
            let (result, _) = store::outcome(&r);
            let detail = r.err().map(|e| clean(&e.to_string()));
            let quarantined = e.health(&f.id).quarantine.is_some();
            (n, Checked { result, detail, quarantined, source: f.id, ms, failure, attempts })
        });
    }
    let mut v = t.join_all().await;
    v.sort_by_key(|p| p.0);
    v.into_iter().map(|p| p.1).collect()
}

#[derive(Debug, Default, Serialize)]
pub struct Rotation {
    pub checked: usize,
    pub ok: usize,
    pub outage: usize,
    pub unreadable: usize,
    pub unproven: usize,
    /// They worked last time and today they do not.
    pub newly_broken: Vec<String>,
}

/// Checks the registry services in turns, with the test position each one publishes about itself.
/// Well-formed answer, but the example in the registry holds no object: nothing proven, nothing broken.
const NOTHING_TO_SHOW: &str = "its own test finds nothing";

pub async fn rotate(e: Arc<Engine>, n: usize) -> Result<Rotation, String> {
    registry::refresh(&e, false).await.map_err(|x| x.to_string())?;
    let mut t = JoinSet::new();
    for s in registry::services(&e, n) {
        let e = e.clone();
        t.spawn(async move {
            // Without a test position, at least it must return a well-formed table.
            let (ra, dec, sr) = s.test.unwrap_or((187.2779, 2.0524, 0.001));
            let r = match Position::new(ra.rem_euclid(360.0), dec) {
                Err(m) => Err(Error::Contract(m)),
                Ok(p) => match e.ask_cone(&s.url, p, (sr * 3600.0).clamp(1.0, 5000.0)).await {
                    // Many registered examples are too narrow to contain anything.
                    Ok((v, _)) if v.is_empty() && s.test.is_some() => {
                        e.ask_cone(&s.url, p, (sr * 36_000.0).clamp(360.0, 5000.0)).await
                    }
                    r => r,
                },
            };
            let r = match r {
                Ok((v, false)) if v.is_empty() && s.test.is_some() => Err(Error::Contract(NOTHING_TO_SHOW.into())),
                // A test cone that is too generous still proves that the service answers.
                Ok(_) | Err(Error::Truncated(_)) => Ok(()),
                Err(x) => Err(x),
            };
            (s, r)
        });
    }
    let mut out = Rotation::default();
    while let Some(x) = t.join_next().await {
        let Ok((s, r)) = x else { continue };
        out.checked += 1;
        let (mut result, detail) = store::outcome(&r);
        if detail.as_deref().is_some_and(|d| d.ends_with(NOTHING_TO_SHOW)) {
            result = "unproven";
        }
        match result {
            "ok" => out.ok += 1,
            "outage" => out.outage += 1,
            "unproven" => out.unproven += 1,
            _ => out.unreadable += 1,
        }
        let saved = e.with_db(|d| -> rusqlite::Result<bool> {
            let before: Option<String> =
                d.query_row("SELECT result FROM services WHERE url=?1", [&s.url], |r| r.get(0))?;
            d.execute(
                "UPDATE services SET checked=?2,result=?3,detail=?4 WHERE url=?1",
                rusqlite::params![s.url, Utc::now().to_rfc3339(), result, detail],
            )?;
            Ok(before.as_deref() == Some("ok") && result != "ok")
        });
        if saved.map_err(|x| x.to_string())? {
            out.newly_broken.push(format!("{}: {}", clean(&s.title), clean(&detail.unwrap_or_default())));
        }
    }
    Ok(out)
}
