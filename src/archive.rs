//! Copies of the two tables of the NASA Exoplanet Archive with transits: the confirmed planets (`ps`) and the TESS
//! objects of interest (`toi`). Why `ps` and not `pscomppars`, and which rows: docs/local-transits.md.
use crate::engine::Engine;
use crate::geo::Position;
use crate::model::Error;
use crate::{local, store};
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, ToSql, params_from_iter};

/// These lists hardly ever shrink: fewer rows mean an incomplete file. For `ps` they are planets, not rows.
pub const MIN_PLANETS: usize = 5_000;
pub const MIN_TOI: usize = 7_000;
const EVERY: TimeDelta = TimeDelta::days(3);
const TAP: &str = "https://exoplanetarchive.ipac.caltech.edu/TAP/sync";

/// A table of the archive and its copy.
pub struct Table {
    /// Its name in `local transits`, and what its keys in `meta` start with
    pub id: &'static str,
    /// The table of the copy
    pub table: &'static str,
    pub minimum: usize,
    from: &'static str,
    /// Column of the archive for each one of `COLUMNS`. Empty if it has none
    names: [&'static str; COLUMNS.len()],
}

/// Column of the copy, and how it is kept.
const COLUMNS: [(&str, Kind); 26] = [
    ("key", Kind::Must),
    ("tic", Kind::Tic),
    ("disposition", Kind::Text),
    ("preferred", Kind::Number),
    ("solution", Kind::Text),
    ("controversial", Kind::Number),
    ("transits", Kind::Number),
    ("ttv", Kind::Number),
    ("ra", Kind::Number),
    ("dec", Kind::Number),
    ("period", Kind::Number),
    ("period_up", Kind::Number),
    ("period_low", Kind::Number),
    ("period_limit", Kind::Number),
    // As text: it is the original value, and no digit is lost.
    ("epoch", Kind::Text),
    ("epoch_up", Kind::Number),
    ("epoch_low", Kind::Number),
    ("epoch_limit", Kind::Number),
    ("epoch_system", Kind::Text),
    ("duration", Kind::Number),
    ("duration_up", Kind::Number),
    ("duration_low", Kind::Number),
    ("duration_limit", Kind::Number),
    ("reference", Kind::Text),
    ("published", Kind::Text),
    ("updated", Kind::Text),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Must,
    Text,
    Number,
    Tic,
}

pub const PLANETS: Table = Table {
    id: "planets",
    table: "transits_planets",
    minimum: MIN_PLANETS,
    // The default row of each planet, and every other one with both numbers from the same paper.
    from: "ps where default_flag=1 or (pl_orbper is not null and pl_tranmid is not null)",
    names: [
        "pl_name",
        "tic_id",
        "",
        "default_flag",
        "soltype",
        "pl_controv_flag",
        "tran_flag",
        "ttv_flag",
        "ra",
        "dec",
        "pl_orbper",
        "pl_orbpererr1",
        "pl_orbpererr2",
        "pl_orbperlim",
        "pl_tranmid",
        "pl_tranmiderr1",
        "pl_tranmiderr2",
        "pl_tranmidlim",
        "pl_tsystemref",
        "pl_trandur",
        "pl_trandurerr1",
        "pl_trandurerr2",
        "pl_trandurlim",
        "pl_refname",
        "pl_pubdate",
        "rowupdate",
    ],
};
pub const TOI: Table = Table {
    id: "toi",
    table: "transits_toi",
    minimum: MIN_TOI,
    from: "toi",
    names: [
        "toi",
        "tid",
        "tfopwg_disp",
        "",
        "",
        "",
        "",
        "",
        "ra",
        "dec",
        "pl_orbper",
        "pl_orbpererr1",
        "pl_orbpererr2",
        "pl_orbperlim",
        "pl_tranmid",
        "pl_tranmiderr1",
        "pl_tranmiderr2",
        "pl_tranmidlim",
        "",
        "pl_trandurh",
        "pl_trandurherr1",
        "pl_trandurherr2",
        "pl_trandurhlim",
        "",
        "toi_created",
        "rowupdate",
    ],
};

fn bad(e: impl std::fmt::Display) -> Error {
    Error::Contract(e.to_string())
}

impl Table {
    /// The whole table: it carries nothing about whoever asks.
    pub fn address(&self) -> String {
        let names: Vec<_> = self.names.into_iter().filter(|n| !n.is_empty()).collect();
        format!("{TAP}?query=select+{}+from+{}&format=csv", names.join(","), self.from.replace(' ', "+"))
    }

    /// Replaces the copy in one transaction: if anything fails, the previous one stays. `asked` is when the
    /// download began: the copy says nothing about what came later.
    pub fn import(&self, db: &mut Connection, body: &[u8], asked: DateTime<Utc>, minimum: usize) -> Result<(), Error> {
        // Cut in the last cell, a row would still look whole.
        if !body.ends_with(b"\n") {
            return Err(bad("the file is cut"));
        }
        let mut csv = csv::Reader::from_reader(body);
        let head = csv.headers().map_err(bad)?.clone();
        let mut places = vec![];
        for name in self.names {
            let i = head.iter().position(|c| c == name);
            if i.is_none() && !name.is_empty() {
                return Err(bad(format!("missing column {name}")));
            }
            places.push(i);
        }
        let t = db.transaction().map_err(bad)?;
        let columns = COLUMNS.map(|(name, kind)| match kind {
            Kind::Must => format!("{name} TEXT NOT NULL"),
            Kind::Text => format!("{name} TEXT"),
            Kind::Number => format!("{name} REAL"),
            Kind::Tic => format!("{name} INTEGER"),
        });
        t.execute_batch(&format!(
            "DROP TABLE IF EXISTS {0}; CREATE TABLE {0}(n INTEGER PRIMARY KEY, {1});",
            self.table,
            columns.join(", ")
        ))
        .map_err(bad)?;
        {
            let marks = vec!["?"; COLUMNS.len()].join(",");
            let mut s = t.prepare(&format!("INSERT INTO {} VALUES(NULL,{marks})", self.table)).map_err(bad)?;
            let mut r = csv::StringRecord::new();
            while csv.read_record(&mut r).map_err(bad)? {
                let mut row: Vec<Box<dyn ToSql>> = vec![];
                for ((name, kind), place) in COLUMNS.iter().zip(&places) {
                    row.push(cell(*kind, place.map_or("", |i| r[i].trim())).map_err(|e| bad(format!("{name}: {e}")))?);
                }
                s.execute(params_from_iter(row)).map_err(bad)?;
            }
        }
        let places: Vec<(f64, f64)> = t
            .prepare(&format!("SELECT ra, dec FROM {}", self.table))
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(bad)?;
        for (ra, dec) in places {
            Position::new(ra, dec).map_err(bad)?;
        }
        let n: i64 =
            t.query_row(&format!("SELECT COUNT(DISTINCT key) FROM {}", self.table), [], |r| r.get(0)).map_err(bad)?;
        if n < minimum as i64 {
            return Err(bad(format!("only {n} objects: incomplete table")));
        }
        store::set_meta(&t, &format!("{}_until", self.id), &asked.to_rfc3339()).map_err(bad)?;
        t.commit().map_err(bad)
    }
}

fn cell(kind: Kind, text: &str) -> Result<Box<dyn ToSql>, String> {
    let odd = || format!("unexpected value {text:?}");
    Ok(match kind {
        Kind::Must if text.is_empty() => return Err("empty".into()),
        _ if text.is_empty() => Box::new(None::<f64>),
        Kind::Must | Kind::Text => Box::new(text.to_string()),
        Kind::Number => match text.parse::<f64>().map_err(|_| odd())? {
            x if x.is_finite() => Box::new(x),
            _ => return Err(odd()),
        },
        // "TIC 158561566" in `ps`, and the number alone in `toi`.
        Kind::Tic => {
            let n: u64 = text.strip_prefix("TIC ").unwrap_or(text).parse().map_err(|_| odd())?;
            Box::new(n as i64)
        }
    })
}

/// Downloads whichever copy is old. As in `Engine::refresh`, a failure is noted, and counts only if the copy is old too.
pub async fn refresh(engine: &Engine, table: &'static Table) -> Result<(), Error> {
    let r = update(engine, table).await;
    let failure = r.as_ref().err().map(|e| e.to_string()).unwrap_or_default();
    let _ = engine.with_db(|d| store::set_meta(d, &format!("{}_failure", table.id), &failure));
    engine
        .with_db(|d| local::is_current(d, table.id, Utc::now(), local::fresh_for(table.id)))
        .map_err(|e| r.err().unwrap_or(e))
}

async fn update(engine: &Engine, table: &'static Table) -> Result<(), Error> {
    let now = Utc::now();
    let time = |key: &str| engine.with_db(|d| store::meta_time(d, key));
    let last = time(&format!("{}_until", table.id));
    // The list of names of `look` and `local match` may have been renewed alone, even by an older Astrocrab.
    let behind = table.id == PLANETS.id && time("exoplanets_until") > last;
    if last.is_some_and(|l| now - l < EVERY) && !behind {
        return Ok(());
    }
    let body = engine.download(&table.address(), 60_000_000).await?;
    engine.write(move |db| table.import(db, &body, now, table.minimum)).await
}
