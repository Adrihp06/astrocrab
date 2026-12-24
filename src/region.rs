//! Lists the objects of some kinds in an area.
use crate::engine::{Ask, Engine, Question};
use crate::geo::Position;
use crate::model::{Kind, clean};
use crate::sources::Source;
use serde::Serialize;
use std::sync::Arc;
use tokio::task::JoinSet;

#[derive(Debug, Serialize)]
pub struct Found {
    pub name: String,
    pub class: Option<String>,
    pub kind: Kind,
    pub position: Position,
    pub date: Option<String>,
    pub separation_arcsec: f64,
    pub sources: Vec<String>,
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
            Some(x) => x.sources.push(source),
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
                let r = me.ask(&f, ask).await;
                match (r, backup) {
                    (Err(e), Some(b)) => match me.ask(&b, ask).await {
                        Ok(rows) => (b.id, kinds, Ok(rows)),
                        Err(_) => (f.id, kinds, Err(e)),
                    },
                    (r, _) => (f.id, kinds, r),
                }
            });
        }
        let (mut failed, mut all) = (vec![], vec![]);
        while let Some(x) = tasks.join_next().await {
            let Ok((id, kinds, r)) = x else {
                failed.push(("?".to_string(), "internal error".to_string()));
                continue;
            };
            match r {
                Err(e) => failed.push((id, clean(&e.to_string()))),
                Ok(rows) => all.extend(rows.into_iter().filter(|r| kinds.iter().any(|k| k.accepts(r.kind))).map(|r| {
                    let separation_arcsec = (q.pos.separation(&r.pos) * 100.0).round() / 100.0;
                    let f = Found {
                        name: r.name,
                        class: r.class,
                        kind: r.kind,
                        position: r.pos,
                        date: r.date,
                        separation_arcsec,
                        sources: vec![],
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
            objects: merge(all),
        }
    }
}
