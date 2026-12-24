//! The Virtual Observatory registry: every public position service outside VizieR.
use crate::engine::Engine;
use crate::model::Error;
use crate::net::{acceptable, check_status};
use crate::store;
use chrono::{TimeDelta, Utc};
use reqwest::Url;
use rusqlite::params;
use std::collections::HashMap;

const REGISTRIES: [&str; 2] = ["https://dc.g-vo.org/tap/sync", "https://gavo.aip.de/tap/sync"];
/// The registry had 2,040 when this was written. Far fewer means a cut answer.
const MINIMUM: usize = 1_500;
/// Already asked directly, or in need of a date that a plain position service cannot take.
const EXCLUDED: [&str; 3] = ["ssp.imcce.fr", "simbad.cds.unistra.fr", "ned.ipac.caltech.edu"];

#[derive(Debug, Clone)]
pub struct Service {
    pub url: String,
    pub title: String,
    pub test: Option<(f64, f64, f64)>,
}

async fn query(e: &Engine, sql: &str) -> Result<Vec<csv::StringRecord>, Error> {
    let mut last = Error::Outage("no registry".into());
    for base in REGISTRIES {
        let mut u = Url::parse(base).map_err(|e| Error::Contract(e.to_string()))?;
        u.query_pairs_mut().extend_pairs([
            ("REQUEST", "doQuery"),
            ("LANG", "ADQL"),
            ("FORMAT", "csv"),
            ("MAXREC", "50000"),
            ("QUERY", sql),
        ]);
        let r = async {
            let a = e.net.get(u, 20_000_000, 90, false).await?;
            check_status(&a)?;
            csv::Reader::from_reader(a.text()?.as_bytes())
                .into_records()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Error::Contract(e.to_string()))
        };
        match r.await {
            Ok(v) => return Ok(v),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Weekly. If it fails, the previous list stays.
pub async fn refresh(e: &Engine, force: bool) -> Result<usize, Error> {
    let have = || {
        e.with_db(|d| d.query_row("SELECT COUNT(*) FROM services", [], |r| r.get::<_, i64>(0))).unwrap_or(0) as usize
    };
    let last = e.with_db(|d| store::meta_time(d, "registry"));
    if !force && last.is_some_and(|l| Utc::now() - l < TimeDelta::days(7)) {
        return Ok(have());
    }
    let cone = "c.standard_id LIKE 'ivo://ivoa.net/std/conesearch%'";
    let list = query(
        e,
        &format!(
            "SELECT DISTINCT r.ivoid,r.res_title,i.access_url FROM rr.resource r NATURAL JOIN rr.capability c \
             NATURAL JOIN rr.interface i WHERE {cone} AND r.ivoid NOT LIKE 'ivo://cds.vizier%'"
        ),
    )
    .await?;
    let tests = query(
        e,
        &format!(
            "SELECT DISTINCT d.ivoid,d.detail_xpath,d.detail_value FROM rr.res_detail d NATURAL JOIN rr.capability c \
             WHERE {cone} AND d.ivoid NOT LIKE 'ivo://cds.vizier%' AND d.detail_xpath LIKE '/capability/testQuery/%'"
        ),
    )
    .await?;
    let mut test: HashMap<(String, String), f64> = HashMap::new();
    for r in &tests {
        if let (Some(id), Some(x), Some(Ok(v))) = (r.get(0), r.get(1), r.get(2).map(str::parse)) {
            test.insert((id.into(), x.rsplit('/').next().unwrap_or("").into()), v);
        }
    }
    let good: Vec<_> = list
        .iter()
        .filter_map(|r| Some((r.get(0)?, r.get(1)?, Url::parse(r.get(2)?.trim()).ok()?)))
        .filter(|(_, _, u)| acceptable(u) && !EXCLUDED.contains(&u.host_str().unwrap_or("")))
        .collect();
    if good.len() < MINIMUM {
        return Err(Error::Contract(format!("the registry returned only {} services", good.len())));
    }
    let bad = |e: rusqlite::Error| Error::Outage(e.to_string());
    e.with_db(|d| -> rusqlite::Result<()> {
        let t = d.unchecked_transaction()?;
        t.execute_batch("CREATE TEMP TABLE IF NOT EXISTS seen(url TEXT PRIMARY KEY); DELETE FROM seen;")?;
        for (id, title, u) in &good {
            let v = |k: &str| test.get(&(id.to_string(), k.to_string()));
            t.execute(
                "INSERT INTO services(url,id,title,ra,dec,sr) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(url) DO UPDATE
                 SET id=excluded.id,title=excluded.title,ra=excluded.ra,dec=excluded.dec,sr=excluded.sr",
                params![u.as_str(), id, title, v("ra"), v("dec"), v("sr")],
            )?;
            t.execute("INSERT OR IGNORE INTO seen VALUES(?1)", [u.as_str()])?;
        }
        t.execute("DELETE FROM services WHERE url NOT IN (SELECT url FROM seen)", [])?;
        store::set_meta(&t, "registry", &Utc::now().to_rfc3339())?;
        t.commit()
    })
    .map_err(bad)?;
    Ok(have())
}

/// The ones checked longest ago go first.
pub fn services(e: &Engine, limit: usize) -> Vec<Service> {
    e.with_db(|d| -> rusqlite::Result<Vec<Service>> {
        d.prepare("SELECT url,title,ra,dec,sr FROM services ORDER BY checked IS NOT NULL, checked, url LIMIT ?1")?
            .query_map([limit as i64], |r| {
                let t: (Option<f64>, Option<f64>, Option<f64>) = (r.get(2)?, r.get(3)?, r.get(4)?);
                let test = t.0.zip(t.1).map(|(a, d)| (a, d, t.2.unwrap_or(0.1)));
                Ok(Service { url: r.get(0)?, title: r.get(1)?, test })
            })?
            .collect()
    })
    .unwrap_or_default()
}
