//! Asteroids, comets and planets at a given date (IMCCE SkyBoT).
use crate::geo::{Position, sexagesimal};
use crate::model::{Error, Kind, Row};

pub fn read(body: &str) -> Result<Vec<Row>, Error> {
    let bad = |m: String| Error::Contract(m);
    let mut lines = body.lines().filter(|l| !l.trim().is_empty());
    let last = body.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    match lines.next().map(str::trim) {
        Some("# Flag: 1") => {}
        Some("# Flag: 0") => return Ok(vec![]),
        // Their own failure, by their own words. A bad request is ours.
        Some("# Flag: -1") if !body.contains("Bad request") => {
            return Err(Error::Outage(format!("SkyBoT could not compute: {last}")));
        }
        other => return Err(bad(format!("unexpected flag {other:?}: {last}"))),
    }
    let header = lines.find(|l| l.starts_with("# Num")).ok_or_else(|| bad("missing header".into()))?;
    let cols: Vec<_> = header.trim_start_matches('#').split('|').map(str::trim).collect();
    let i = |n: &str| cols.iter().position(|c| *c == n).ok_or_else(|| bad(format!("missing column {n}")));
    let (name, ra, de, class, err) = (i("Name")?, i("RA(h)")?, i("DE(deg)")?, i("Class")?, i("Err(arcsec)")?);
    let mut rows = vec![];
    for l in lines {
        let c: Vec<_> = l.split('|').map(str::trim).collect();
        if c.len() != cols.len() {
            return Err(bad("row with a different number of columns".into()));
        }
        let pos = Position::new(sexagesimal(c[ra]).map_err(bad)? * 15.0, sexagesimal(c[de]).map_err(bad)?);
        let error = c[err].parse::<f64>().ok().filter(|e| e.is_finite());
        rows.push(Row {
            error: Some(error.ok_or_else(|| bad("unreadable error".into()))?),
            class: Some(c[class].into()),
            kind: Kind::SolarSystem,
            reliable: true,
            ..Row::new(c[name].into(), pos.map_err(bad)?)
        });
    }
    if rows.is_empty() { Err(bad("it announces objects and brings none".into())) } else { Ok(rows) }
}
