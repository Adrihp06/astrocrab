//! Asteroids, comets and planets at a given date (IMCCE SkyBoT).
use crate::geo::{Position, sexagesimal};
use crate::model::{Error, Kind, Row};

/// Asked for a circle of up to 0.1 degrees, it silently leaves out asteroids that it lists for 0.25 or more.
/// Hence it is always asked for at least this (arcseconds), and what is far is dropped here.
pub const LEAST_CIRCLE: f64 = 1800.0;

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

/// Second route: JPL Small-Body Identification. Right, but slow, so it is only asked when SkyBoT fails.
pub mod jpl {
    use super::*;
    use crate::engine::Ask;
    use reqwest::Url;

    fn angle(value: f64, minus: &str) -> String {
        // The service takes nothing finer than hundredths; the box is widened to make up for it.
        let total = (value.abs() * 360_000.0).round() as u64;
        let (d, m, s) = (total / 360_000, total / 6_000 % 60, total % 6_000);
        format!("{}{d:02}-{m:02}-{:02}.{:02}", if value < 0.0 { minus } else { "" }, s / 100, s % 100)
    }

    pub fn address(base: &str, a: Ask) -> Result<Url, Error> {
        let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
        let half = (a.radius + 1.0) / 3600.0;
        // Widths in right ascension are given in coordinate degrees.
        let highest = (a.pos.dec.abs() + half).min(90.0).to_radians().cos();
        let wide = if highest < half / 180.0 { 180.0 } else { (half / highest).min(180.0) };
        u.query_pairs_mut().extend_pairs([
            ("mpc-code", a.observatory.code()),
            ("obs-time", &a.date.format("%Y-%m-%d_%H:%M:%S").to_string()),
            ("two-pass", "true"),
            ("suppress-first-pass", "true"),
            ("fov-ra-center", &angle(a.pos.ra / 15.0, "").replace("24-00-00.00", "00-00-00.00")),
            ("fov-dec-center", &angle(a.pos.dec, "M")),
            ("fov-ra-hwidth", &format!("{wide:.6}")),
            ("fov-dec-hwidth", &format!("{half:.6}")),
        ]);
        Ok(u)
    }

    pub fn read(body: &str) -> Result<Vec<Row>, Error> {
        let bad = |m: &str| Error::Contract(m.into());
        let v: serde_json::Value = serde_json::from_str(body).map_err(|e| Error::Contract(e.to_string()))?;
        if v["signature"]["source"] != "NASA/JPL Small-Body Identification API" {
            return Err(bad("not the expected service"));
        }
        let Some(n) = v["n_second_pass"].as_u64() else {
            return if v["warning"] == "no matching records" { Ok(vec![]) } else { Err(bad("no count of objects")) };
        };
        let fields = v["fields_second"].as_array().ok_or_else(|| bad("missing column names"))?;
        let column = |name: &str| fields.iter().position(|f| f == name).ok_or_else(|| bad("missing column"));
        let (name, ra, de) =
            (column("Object name")?, column("Astrometric RA (hh:mm:ss)")?, column("Astrometric Dec (dd mm'ss\")")?);
        let rows = v["data_second_pass"].as_array().filter(|r| r.len() as u64 == n);
        let mut out = vec![];
        for r in rows.ok_or_else(|| bad("a different number of objects than announced"))? {
            let cell = |i: usize| r.get(i).and_then(|c| c.as_str()).ok_or_else(|| bad("unreadable row"));
            let turn = |i: usize| sexagesimal(cell(i)?).map_err(Error::Contract);
            let pos = Position::new(turn(ra)? * 15.0, turn(de)?).map_err(Error::Contract)?;
            out.push(Row {
                class: Some("asteroid or comet".into()),
                kind: Kind::SolarSystem,
                reliable: true,
                ..Row::new(crate::model::clean(cell(name)?), pos)
            });
        }
        Ok(out)
    }
}
