//! Measures the choice of host galaxy without asking anybody twice (docs/benchmark.md). Not part of the program.
//!
//!     cargo run --release --example galaxies record positions.csv galaxies.jsonl
//!     cargo run --release --example galaxies rank positions.csv galaxies.jsonl > answers.jsonl
//!
//! `record` asks only the sources that know galaxies, four positions at a time, and adds one line for each position as
//! soon as it is known. Run it again and it asks only what is missing or failed. `rank` uses no network. More words after
//! it are sources to leave out, as if they had failed; `leaks` leaves out the entries that a supernova brought.
use astrocrab::engine::{Ask, Engine};
use astrocrab::geo::{Observatory, Position};
use astrocrab::host::{Galaxy, rank};
use astrocrab::model::{Error, Kind, Row};
use astrocrab::sources::{Source, load};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

type Fault = Box<dyn std::error::Error + Send + Sync>;

fn knows_galaxies(f: &Source) -> bool {
    f.classes.keys().chain(&f.default_kind).any(|k| Kind::Galaxy.accepts(*k))
}

fn written(answer: Result<Vec<Row>, Error>) -> Value {
    let row = |r: &Row| {
        json!({"name": r.name, "ra": r.pos.ra, "dec": r.pos.dec, "error": r.error, "class": r.class,
               "galaxy": Kind::Galaxy.accepts(r.kind), "shape": r.shape, "z": r.redshift})
    };
    match answer {
        Ok(rows) => json!({"rows": rows.iter().map(row).collect::<Vec<_>>()}),
        Err(e) => json!({"failed": e.to_string()}),
    }
}

/// The same questions as the program, for the sources that `known` does not have.
async fn ask(engine: Arc<Engine>, sources: Vec<Source>, pos: Position, error: f64) -> Map<String, Value> {
    let least = |f: &Source| 5.0 * error.hypot(f.error_floor) + 1.0;
    let question =
        |radius| Ask { pos, radius, date: chrono::Utc::now(), observatory: Observatory::EARTH_CENTRE, kinds: &[] };
    let (sharing, alone): (Vec<&Source>, Vec<&Source>) = sources.iter().partition(|f| f.shares());
    let radii: Vec<f64> = sharing.iter().map(|f| f.radius.max(least(f))).collect();
    let mut out = Map::new();
    let mut left = alone;
    for (f, rows) in sharing.iter().zip(engine.ask_together(&sharing, pos, &radii).await) {
        match rows {
            Some(rows) => _ = out.insert(f.id.clone(), written(Ok(rows))),
            None => left.push(f),
        }
    }
    // All at once, as the program does: the limit of requests for each server sets the pace.
    let mut running = tokio::task::JoinSet::new();
    for f in left.into_iter().cloned() {
        let engine = engine.clone();
        let (wide, narrow) = (question(f.radius.max(least(&f))), question(least(&f)));
        running.spawn(async move {
            let mut r = engine.ask(&f, wide).await;
            if matches!(r, Err(Error::Truncated(_))) {
                r = engine.ask(&f, narrow).await;
            }
            (f.id, written(r))
        });
    }
    while let Some(done) = running.join_next().await {
        out.extend(done.ok());
    }
    out
}

/// Galaxies that are in the archives because something exploded in them. Nobody lists those of a new light.
fn leaked(g: &Galaxy) -> bool {
    // HyperLEDA gave these numbers to supernovae, and GLADE+ took them.
    if g.source == "glade"
        && g.redshift.is_none()
        && g.name.parse().is_ok_and(|n: u32| n / 1000 == 5067 || n / 1000 == 5068)
    {
        return true;
    }
    let name = g.name.to_uppercase();
    let marks = ["ANON J", "HOST", "SN ", "SNF", "SNLS", "PTF", "ASASSN", "GAIA1", "MASTER OT"];
    marks.iter().any(|m| name.contains(m))
}

fn galaxies(source: &Source, answer: &Value) -> Vec<Galaxy> {
    let number = |v: &Value| v.as_f64();
    let rows = answer["rows"].as_array().into_iter().flatten().filter(|r| r["galaxy"] == true);
    rows.filter_map(|r| {
        let s = &r["shape"];
        Some(Galaxy {
            source: source.id.clone(),
            name: r["name"].as_str()?.into(),
            pos: Position { ra: number(&r["ra"])?, dec: number(&r["dec"])? },
            shape: number(&s["radius_arcsec"]).map(|radius_arcsec| astrocrab::host::Shape {
                radius_arcsec,
                axis_ratio: number(&s["axis_ratio"]).unwrap_or(1.0),
                angle: number(&s["angle"]),
            }),
            redshift: number(&r["z"]),
            reliable: source.reliable,
        })
    })
    .collect()
}

fn main() -> Result<(), Fault> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [what, positions, file, without @ ..] = args.as_slice() else {
        return Err("usage: galaxies record|rank positions.csv galaxies.jsonl".into());
    };
    let mut known: HashMap<String, Map<String, Value>> = HashMap::new();
    for l in std::fs::read_to_string(file).unwrap_or_default().lines() {
        // A line cut halfway is a position that was not recorded.
        let Ok(mut v) = serde_json::from_str::<Value>(l) else { continue };
        let (Some(name), Some(new)) = (v["name"].as_str().map(str::to_string), v["sources"].as_object_mut()) else {
            continue;
        };
        known.entry(name).or_default().append(new);
    }
    let sources: Vec<Source> = load()?.into_iter().filter(knows_galaxies).collect();
    let mut list = vec![];
    for l in std::fs::read_to_string(positions)?.lines() {
        let c: Vec<&str> = l.split(',').collect();
        list.push((c[2].to_string(), Position::parse(c[0], c[1])?, c[3].parse::<f64>()?));
    }
    if what == "rank" {
        for (name, pos, _) in list {
            let Some(answers) = known.get(&name) else { continue };
            let failed = |f: &&Source| answers.get(&f.id).is_none_or(|a| a.get("failed").is_some());
            let missing = sources.iter().filter(|f| failed(f) || without.contains(&f.id));
            let missing: Vec<&str> = missing.map(|f| f.id.as_str()).collect();
            let given = sources.iter().filter(|f| !without.contains(&f.id));
            let all = given.filter_map(|f| Some(galaxies(f, answers.get(&f.id)?))).flatten();
            let all = all.filter(|g: &Galaxy| !(without.iter().any(|w| w == "leaks") && leaked(g))).collect();
            let (host, possible_hosts) = rank(pos, all, &missing);
            println!("{}", json!({"name": name, "host": host, "possible_hosts": possible_hosts}));
        }
        return Ok(());
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(file)?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let engine = Arc::new(Engine::new(false)?);
        let mut left = list.into_iter().filter_map(|(name, pos, error)| {
            let have = known.get(&name);
            let lacks = |f: &&Source| have.and_then(|k| k.get(&f.id)).is_none_or(|a| a.get("failed").is_some());
            let missing: Vec<Source> = sources.iter().filter(lacks).cloned().collect();
            (!missing.is_empty()).then_some((name, pos, error, missing))
        });
        let mut running = tokio::task::JoinSet::new();
        loop {
            while running.len() < 4
                && let Some((name, pos, error, missing)) = left.next()
            {
                let engine = engine.clone();
                running.spawn(async move { (name, ask(engine, missing, pos, error).await) });
            }
            let Some(done) = running.join_next().await else { return Ok(()) };
            let (name, answers) = done?;
            let failed: Vec<&String> = answers.iter().filter(|a| a.1.get("failed").is_some()).map(|a| a.0).collect();
            eprintln!("{name}: {} sources, failed: {failed:?}", answers.len());
            writeln!(out, "{}", json!({"name": name, "sources": answers}))?;
        }
    })
}
