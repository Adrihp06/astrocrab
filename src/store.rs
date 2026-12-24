//! SQLite: check history, local copies and the service registry.
use crate::model::{Error, Report, Status};
use crate::trace::{Attempt, Problem};
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::PathBuf;

/// Where the data go. It does not create the folder.
pub fn place() -> Result<PathBuf, String> {
    let base = std::env::var_os("ASTROCRAB_DATA").map(PathBuf::from).or_else(|| {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
            .map(|p| p.join("astrocrab"))
    });
    base.ok_or("no place to keep data: set ASTROCRAB_DATA".into())
}

pub fn folder() -> Result<PathBuf, String> {
    let c = place()?;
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
         CREATE TABLE IF NOT EXISTS log(
           n INTEGER PRIMARY KEY, utc TEXT NOT NULL, command TEXT NOT NULL, source TEXT NOT NULL,
           result TEXT NOT NULL CHECK(result IN ('ok','rescued','failed')),
           ms INTEGER NOT NULL, problem TEXT, attempts TEXT);
         CREATE INDEX IF NOT EXISTS log_source ON log(source, n);
         CREATE INDEX IF NOT EXISTS log_utc ON log(utc);
         CREATE TABLE IF NOT EXISTS services(
           url TEXT PRIMARY KEY, id TEXT, title TEXT, ra REAL, dec REAL, sr REAL,
           checked TEXT, result TEXT, detail TEXT);",
    )?;
    c.execute_batch(crate::past::TABLES)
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

/// How long the log goes back.
pub const LOG_DAYS: i64 = 90;

/// How a source did in one lookup.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub source: String,
    pub result: &'static str,
    pub ms: u64,
    pub problem: Option<Problem>,
    /// What each request did, one per line. Empty if all went well
    pub attempts: Vec<String>,
}

impl Entry {
    pub fn new(source: &str, ms: u64, problem: Option<Problem>, attempts: &[Attempt]) -> Self {
        let trouble = attempts.iter().any(Attempt::failed);
        Self {
            source: source.into(),
            result: match problem {
                Some(_) => "failed",
                None if trouble => "rescued",
                None => "ok",
            },
            ms,
            problem: problem.or_else(|| attempts.iter().filter(|a| a.failed()).find_map(|a| a.problem)),
            attempts: if trouble || problem.is_some() { attempts.iter().map(Attempt::line).collect() } else { vec![] },
        }
    }

    /// One entry for a whole field: the worst that happened in it.
    pub fn of(field: &[Report]) -> Option<Self> {
        let worst = |r: &&Report| (r.status == Status::Failed, r.rescued());
        let r = field.iter().filter(|r| r.status != Status::Pending).max_by_key(worst)?;
        Some(Self::new(&r.source, r.ms, r.failure.as_ref().map(|f| f.problem), &r.attempts))
    }
}

pub fn log(c: &Connection, command: &str, entries: &[Entry]) -> rusqlite::Result<()> {
    let t = c.unchecked_transaction()?;
    let now = Utc::now();
    {
        let mut s = t.prepare_cached(
            "INSERT INTO log(utc,command,source,result,ms,problem,attempts) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        )?;
        for e in entries {
            let attempts = (!e.attempts.is_empty()).then(|| e.attempts.join("\n"));
            let problem = e.problem.map(Problem::code);
            s.execute(params![now.to_rfc3339(), command, e.source, e.result, e.ms as i64, problem, attempts])?;
        }
    }
    t.execute("DELETE FROM log WHERE utc < ?1", [(now - TimeDelta::days(LOG_DAYS)).to_rfc3339()])?;
    t.commit()
}

/// Since when it has been failing without a break, and the last time it answered.
pub fn streak(c: &Connection, source: &str) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let since = c.query_row(
        "SELECT MIN(utc) FROM log WHERE source=?1 AND n > COALESCE(
         (SELECT MAX(n) FROM log WHERE source=?1 AND result<>'failed'), -1)",
        [source],
        |r| r.get(0),
    )?;
    let last = c.query_row("SELECT MAX(utc) FROM log WHERE source=?1 AND result<>'failed'", [source], |r| r.get(0))?;
    Ok((since, last))
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub utc: String,
    pub command: String,
    pub source: String,
    pub result: String,
    pub ms: u64,
    pub problem: Option<Problem>,
    pub explanation: Option<&'static str>,
    pub attempts: Vec<String>,
}

/// The latest failures, and those that were solved with another address, the newest first.
pub fn events(
    c: &Connection,
    source: Option<&str>,
    since: DateTime<Utc>,
    limit: usize,
) -> rusqlite::Result<Vec<Event>> {
    c.prepare(
        "SELECT utc,command,source,result,ms,problem,COALESCE(attempts,'') FROM log
         WHERE result<>'ok' AND utc>=?1 AND (?2 IS NULL OR source=?2) ORDER BY n DESC LIMIT ?3",
    )?
    .query_map(params![since.to_rfc3339(), source, limit as i64], |r| {
        let problem = r.get::<_, Option<String>>(5)?.and_then(|p| Problem::from_code(&p));
        Ok(Event {
            utc: r.get(0)?,
            command: r.get(1)?,
            source: r.get(2)?,
            result: r.get(3)?,
            ms: r.get::<_, i64>(4)? as u64,
            problem,
            explanation: problem.map(Problem::explain),
            attempts: r.get::<_, String>(6)?.lines().map(str::to_string).collect(),
        })
    })?
    .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub source: String,
    pub asked: u64,
    /// Answered at the first try
    pub ok: u64,
    /// Answered after something failed
    pub rescued: u64,
    pub failed: u64,
    pub median_ms: u64,
    /// The most frequent problem, counting those that were solved
    pub usual_problem: Option<Problem>,
    /// Only while it is failing
    pub failing_since: Option<String>,
    pub last_answer: Option<String>,
}

/// How each source has done since then.
pub fn records(c: &Connection, since: DateTime<Utc>) -> rusqlite::Result<Vec<Record>> {
    let since = since.to_rfc3339();
    let mut s = c.prepare(
        "SELECT source, COUNT(*), SUM(result='ok'), SUM(result='rescued'), SUM(result='failed') FROM log
         WHERE utc>=?1 GROUP BY source ORDER BY source",
    )?;
    let v: Vec<(String, [i64; 4])> = s
        .query_map([&since], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])))?
        .collect::<Result<_, _>>()?;
    v.into_iter()
        .map(|(source, n)| {
            let median: i64 = c.query_row(
                "SELECT ms FROM log WHERE source=?1 AND utc>=?2 ORDER BY ms LIMIT 1 OFFSET ?3",
                params![source, since, n[0] / 2],
                |r| r.get(0),
            )?;
            let usual: Option<String> = c
                .query_row(
                    "SELECT problem FROM log WHERE source=?1 AND utc>=?2 AND problem IS NOT NULL
                     GROUP BY problem ORDER BY COUNT(*) DESC LIMIT 1",
                    params![source, since],
                    |r| r.get(0),
                )
                .optional()?;
            let (failing_since, last_answer) = streak(c, &source)?;
            let [asked, ok, rescued, failed] = n.map(|x| x as u64);
            Ok(Record {
                source,
                asked,
                ok,
                rescued,
                failed,
                median_ms: median as u64,
                usual_problem: usual.and_then(|p| Problem::from_code(&p)),
                failing_since,
                last_answer,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_tells_since_when() {
        let c = Connection::open_in_memory().unwrap();
        prepare(&c).unwrap();
        let bad = Attempt { asked: true, ..Attempt::left_alone("a.org", Problem::ServerError, "HTTP 503".into()) };
        let good = Attempt { problem: None, ..bad.clone() };
        let write = |problem, a: &[Attempt]| log(&c, "look", &[Entry::new("x", 1500, problem, a)]).unwrap();
        write(None, std::slice::from_ref(&good));
        assert_eq!(streak(&c, "x").unwrap().0, None);
        write(None, &[bad.clone(), good.clone()]);
        write(Some(Problem::ServerError), std::slice::from_ref(&bad));
        write(Some(Problem::ServerError), &[bad]);
        let day = Utc::now() - TimeDelta::days(1);
        let v = events(&c, Some("x"), day, 10).unwrap();
        assert_eq!(v.iter().map(|e| e.result.as_str()).collect::<Vec<_>>(), ["failed", "failed", "rescued"]);
        assert!(v[0].attempts[0].starts_with("a.org: HTTP 503"), "{:?}", v[0].attempts);
        assert_eq!(streak(&c, "x").unwrap(), (Some(v[1].utc.clone()), Some(v[2].utc.clone())));
        let r = &records(&c, day).unwrap()[0];
        assert_eq!((r.asked, r.ok, r.rescued, r.failed, r.median_ms), (4, 1, 1, 2, 1500));
        assert_eq!(r.usual_problem, Some(Problem::ServerError));
        assert!(events(&c, Some("other"), day, 10).unwrap().is_empty());
        c.execute("UPDATE log SET utc='2020-01-01T00:00:00+00:00'", []).unwrap();
        write(None, &[]);
        assert_eq!(records(&c, DateTime::UNIX_EPOCH).unwrap()[0].asked, 1, "old entries go away");
    }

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
