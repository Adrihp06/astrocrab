//! Lists the objects of some kinds in an area.
use crate::engine::{Ask, Engine, Question};
use crate::geo::Position;
use crate::model::{Kind, Magnitude, Outline, clean};
use crate::sources::Source;
use crate::store::Entry;
use crate::trace::{self, Failure};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::task::JoinSet;

/// A value and the service that gave it.
#[derive(Debug, Clone, Serialize)]
pub struct Cited<T> {
    pub value: T,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct Found {
    pub name: String,
    pub class: Option<String>,
    pub kind: Kind,
    pub position: Position,
    pub date: Option<String>,
    /// Retain the motion only of the row supplying this position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proper_motion: Option<crate::geo::Motion>,
    pub separation_arcsec: f64,
    pub sources: Vec<String>,
    /// Only if a service that answered gave it. Left out of the JSON otherwise
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redshift: Option<Cited<f64>>,
    /// Size and shape as published, never completed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<Cited<Outline>>,
    /// The brightness a catalogue publishes, with its band and the service that gave it. Left out of the JSON if none did
    #[serde(skip_serializing_if = "Option::is_none")]
    pub magnitude: Option<Cited<Magnitude>>,
}

#[derive(Debug, Serialize)]
pub struct Region {
    pub schema_version: u32,
    pub position: Position,
    pub radius_arcsec: f64,
    pub filter: Vec<Kind>,
    pub asked: Vec<String>,
    /// The list is incomplete if this is not empty.
    pub failed: Vec<(String, String)>,
    /// Why, for each of those
    pub failures: BTreeMap<String, Failure>,
    /// Sources that failed but have a backup that answered instead
    pub replaced: BTreeMap<String, String>,
    pub objects: Vec<Found>,
}

/// The same object in several catalogues becomes one entry.
pub fn merge(mut all: Vec<(String, Found)>) -> Vec<Found> {
    all.sort_by(|a, b| a.1.separation_arcsec.total_cmp(&b.1.separation_arcsec));
    let mut out: Vec<Found> = vec![];
    for (source, f) in all {
        // Sorted by distance to the centre: twins cannot be further apart than that distance differs.
        let twin = out.iter_mut().rev().take_while(|x| f.separation_arcsec - x.separation_arcsec <= 2.0).find(|x| {
            (x.kind == f.kind || x.kind.accepts(f.kind) || f.kind.accepts(x.kind))
                && !x.sources.contains(&source)
                && x.position.separation(&f.position) <= 2.0
        });
        match twin {
            Some(x) => {
                // What one lacks and the other gives. The first to give it keeps it.
                if x.redshift.is_none() {
                    x.redshift = f.redshift;
                }
                if x.outline.is_none() {
                    x.outline = f.outline;
                }
                if x.magnitude.is_none() {
                    x.magnitude = f.magnitude;
                }
                x.sources.push(source);
            }
            None => out.push(Found { sources: vec![source], ..f }),
        }
    }
    out
}

impl Engine {
    pub async fn region(self: Arc<Self>, sources: Vec<Source>, q: Question, radius: f64, kinds: Vec<Kind>) -> Region {
        let chosen: Vec<Source> = sources.into_iter().filter(|f| f.knows(&kinds)).collect();
        let (backups, chosen): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|f| f.backup_of.is_some());
        let mut tasks = JoinSet::new();
        let asked = chosen.iter().map(|f| f.id.clone()).collect();
        for mut f in chosen {
            let (me, kinds) = (self.clone(), kinds.clone());
            let backup = backups.iter().find(|b| b.backup_of.as_ref() == Some(&f.id)).cloned();
            tasks.spawn(async move {
                f.max_rows = 5_000;
                f.fast_star_radius = None;
                let ask = Ask { pos: q.pos, radius, date: q.date, observatory: q.observatory, kinds: &kinds };
                let asked = async |f: &Source| {
                    let start = Instant::now();
                    let (r, attempts) = trace::follow(&f.id, me.ask(f, ask)).await;
                    let r = r.map_err(|e| (me.explain(f, &attempts, &e), e));
                    let problem = r.as_ref().err().map(|x| x.0.problem);
                    me.log("region", &[Entry::new(&f.id, start.elapsed().as_millis() as u64, problem, &attempts)]);
                    r
                };
                let r = asked(&f).await;
                match (r, backup) {
                    (Err(e), Some(b)) => match asked(&b).await {
                        Ok(rows) => (b.id, Some(f.id), kinds, Ok(rows)),
                        Err(_) => (f.id, None, kinds, Err(e)),
                    },
                    (r, _) => (f.id, None, kinds, r),
                }
            });
        }
        let (mut failed, mut all) = (vec![], vec![]);
        let (mut failures, mut replaced) = (BTreeMap::new(), BTreeMap::new());
        while let Some(x) = tasks.join_next().await {
            let Ok((id, instead_of, kinds, r)) = x else {
                failed.push(("?".to_string(), "internal error".to_string()));
                continue;
            };
            if let Some(f) = instead_of {
                replaced.insert(f, id.clone());
            }
            match r {
                Err((why, e)) => {
                    failed.push((id.clone(), clean(&e.to_string())));
                    failures.insert(id, why);
                }
                Ok(rows) => all.extend(rows.into_iter().filter(|r| kinds.iter().any(|k| k.accepts(r.kind))).map(|r| {
                    let separation_arcsec = (q.pos.separation(&r.pos) * 100.0).round() / 100.0;
                    let f = Found {
                        name: r.name,
                        class: r.class,
                        kind: r.kind,
                        position: r.pos,
                        date: r.date,
                        proper_motion: r.pm.and_then(|(a, d)| {
                            crate::geo::Motion::from_columns(r.pos, r.epoch, Some(a), Some(d)).ok().flatten()
                        }),
                        separation_arcsec,
                        sources: vec![],
                        redshift: r.redshift.map(|value| Cited { value, source: id.clone() }),
                        outline: r.outline.map(|value| Cited { value, source: id.clone() }),
                        magnitude: r.magnitude.map(|value| Cited { value, source: id.clone() }),
                    };
                    (id.clone(), f)
                })),
            }
        }
        failed.sort();
        Region {
            schema_version: crate::model::SCHEMA_VERSION,
            position: q.pos,
            radius_arcsec: radius,
            filter: kinds,
            asked,
            failed,
            failures,
            replaced,
            objects: merge(all),
        }
    }
}
