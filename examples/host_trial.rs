//! Evaluate recorded galaxy lists with the application ranker. Supply one
//! JSON record per line on stdin. The scoring program alone sees the answer.
use astrocrab::geo::Position;
use astrocrab::host::{Galaxy, Shape, rank};
use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, Write};

#[derive(Deserialize)]
struct Row {
    source: String,
    name: String,
    ra: f64,
    dec: f64,
    radius: Option<f64>,
    ratio: Option<f64>,
    angle: Option<f64>,
    z: Option<f64>,
    reliable: bool,
}

#[derive(Deserialize)]
struct Trial {
    query: [f64; 2],
    galaxies: Vec<Row>,
    missing: Vec<String>,
}

fn evaluate(t: Trial) -> Result<serde_json::Value, String> {
    let pos = Position::new(t.query[0], t.query[1])?;
    let mut list = Vec::new();
    for row in t.galaxies {
        list.push(Galaxy {
            pos: Position::new(row.ra, row.dec)?,
            source: row.source,
            name: row.name,
            redshift: row.z,
            reliable: row.reliable,
            shape: row.radius.filter(|r| *r > 0.).map(|r| Shape {
                radius_arcsec: r,
                axis_ratio: row.ratio.unwrap_or(1.),
                angle: row.angle,
            }),
        })
    }
    let missing: Vec<_> = t.missing.iter().map(String::as_str).collect();
    let (best, possible) = rank(pos, list, &missing);
    Ok(json!({"best":best,"possible":possible}))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let trial = serde_json::from_str(&line?)?;
        writeln!(stream, "{}", evaluate(trial)?)?;
    }
    Ok(())
}
