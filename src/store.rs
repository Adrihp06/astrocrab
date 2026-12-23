//! SQLite: check history, local copies and the service registry.
use crate::model::Error;
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::PathBuf;

pub fn folder() -> Result<PathBuf, String> {
    let base = std::env::var_os("ASTROCRAB_DATA").map(PathBuf::from).or_else(|| {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|p| p.join("astrocrab"))
    });
    let c = base.ok_or("no place to keep data: set ASTROCRAB_DATA")?;
    std::fs::create_dir_all(&c).map_err(|e| format!("{}: {e}", c.display()))?;
    Ok(c)
}

pub fn open() -> Result<Connection, String> {
    let c = Connection::open(folder()?.join("astrocrab.db")).map_err(|e| e.to_string())?;
    prepare(&c).map_err(|e| e.to_string())?;
    Ok(c)
}

pub fn prepare(c: &Connection) -> rusqlite::Result<()> {
    c.busy_timeout(std::time::Duration::from_secs(60))?;
    c.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS local(
           source TEXT, key TEXT, name TEXT, ra REAL, dec REAL, class TEXT, date TEXT, PRIMARY KEY(source, key));
         CREATE INDEX IF NOT EXISTS local_dec ON local(source, dec);
         CREATE INDEX IF NOT EXISTS local_name ON local(name COLLATE NOCASE);
         CREATE TABLE IF NOT EXISTS checks(
           n INTEGER PRIMARY KEY, source TEXT NOT NULL, utc TEXT NOT NULL,
           result TEXT NOT NULL CHECK(result IN ('ok','outage','contract')), detail TEXT);
         CREATE INDEX IF NOT EXISTS checks_source ON checks(source, n);
         CREATE TABLE IF NOT EXISTS services(
           url TEXT PRIMARY KEY, id TEXT, title TEXT, ra REAL, dec REAL, sr REAL,
           checked TEXT, result TEXT, detail TEXT);",
    )
}

pub fn meta(c: &Connection, key: &str) -> Option<String> {
    c.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
}
pub fn meta_time(c: &Connection, key: &str) -> Option<DateTime<Utc>> {
    meta(c, key)?.parse().ok()
}
pub fn set_meta(c: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    c.execute("INSERT OR REPLACE INTO meta VALUES(?1,?2)", [key, value]).map(|_| ())
}

pub fn outcome(r: &Result<(), Error>) -> (&'static str, Option<String>) {
    match r {
        Ok(()) => ("ok", None),
        Err(e @ Error::Outage(_)) => ("outage", Some(e.to_string())),
        Err(e) => ("contract", Some(e.to_string())),
    }
}

pub fn record(c: &Connection, source: &str, r: &Result<(), Error>) -> rusqlite::Result<()> {
    let (what, detail) = outcome(r);
    c.execute(
        "INSERT INTO checks(source,utc,result,detail) VALUES(?1,?2,?3,?4)",
        params![source, Utc::now().to_rfc3339(), what, detail],
    )?;
    c.execute(
        "DELETE FROM checks WHERE source=?1 AND n NOT IN
         (SELECT n FROM checks WHERE source=?1 ORDER BY n DESC LIMIT 400)",
        [source],
    )?;
    Ok(())
}

#[derive(Debug, Default, Clone)]
pub struct Health {
    pub last_good: Option<String>,
    pub quarantine: Option<String>,
}

/// A broken contract sets a source aside at once; an outage, after three in a row over at least a day,
/// so that insisting by hand for an hour does not count.
pub fn health(c: &Connection, source: &str) -> rusqlite::Result<Health> {
    let mut s =
        c.prepare_cached("SELECT result, COALESCE(detail,'') FROM checks WHERE source=?1 ORDER BY n DESC LIMIT 3")?;
    let u: Vec<(String, String)> = s.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let last_good =
        c.query_row("SELECT MAX(utc) FROM checks WHERE source=?1 AND result='ok'", [source], |r| r.get(0))?;
    let failing_since: Option<String> = c.query_row(
        "SELECT MIN(utc) FROM checks WHERE source=?1 AND n > COALESCE(
         (SELECT MAX(n) FROM checks WHERE source=?1 AND result='ok'), -1)",
        [source],
        |r| r.get(0),
    )?;
    let long = failing_since
        .and_then(|t| t.parse::<DateTime<Utc>>().ok())
        .is_some_and(|t| Utc::now() - t >= TimeDelta::hours(24));
    let aside = u.first().is_some_and(|x| x.0 == "contract") || (long && u.len() == 3 && u.iter().all(|x| x.0 != "ok"));
    Ok(Health { last_good, quarantine: aside.then(|| u[0].1.clone()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarantine() {
        let c = Connection::open_in_memory().unwrap();
        prepare(&c).unwrap();
        let aside = || health(&c, "x").unwrap().quarantine.is_some();
        let down = Err(Error::Outage("503".into()));
        for _ in 0..5 {
            record(&c, "x", &down).unwrap();
            assert!(!aside(), "an hour of outages is not enough");
        }
        let old = (Utc::now() - TimeDelta::hours(25)).to_rfc3339();
        c.execute("UPDATE checks SET utc=?1 WHERE n=(SELECT MIN(n) FROM checks)", [old]).unwrap();
        assert!(aside());
        record(&c, "x", &Ok(())).unwrap();
        assert!(!aside());
        record(&c, "x", &Err(Error::Contract("column".into()))).unwrap();
        assert!(aside() && health(&c, "x").unwrap().last_good.is_some());
    }
}
