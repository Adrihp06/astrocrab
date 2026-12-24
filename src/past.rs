//! What TNS had at a past moment: every version seen of each object, and what may be said from them.
//! The contract is in docs/known-at.md. All moments are whole seconds since 1970, UTC.
use crate::bulk::{self, Problem, Status, hex};
use crate::geo::Position;
use crate::local;
use crate::model::{Error, Kind};
use crate::store;
use aws_lc_rs::digest;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, ToSql, TransactionBehavior, params};
use serde::Serialize;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::Path;

/// Rows are only ever added. `tns_seen` says which state an object had from a moment on; without a state, it was
/// no longer in the file. An older astrocrab knows nothing of these tables and leaves them as they are.
pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS tns_copy(
      n INTEGER PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('daily','hour','loaded')),
      start INTEGER NOT NULL, until INTEGER NOT NULL, first_seen TEXT NOT NULL, rows INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS tns_state(
      n INTEGER PRIMARY KEY, name TEXT NOT NULL, ra REAL NOT NULL, dec REAL NOT NULL, class TEXT NOT NULL,
      redshift TEXT NOT NULL, internal_names TEXT NOT NULL, reporting_group TEXT NOT NULL, source_group TEXT NOT NULL,
      discovered TEXT NOT NULL, received TEXT NOT NULL, created TEXT NOT NULL, modified TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS tns_seen(
      key TEXT NOT NULL, at INTEGER NOT NULL, copy INTEGER NOT NULL, state INTEGER,
      PRIMARY KEY(key, at, copy)) WITHOUT ROWID;";

const COLUMNS: [&str; 5] = ["objid", "name_prefix", "name", "ra", "declination"];
/// The texts of a state: column of the file, in the order of `tns_state` after the position. The name goes apart.
const TEXTS: [&str; 9] = [
    "type",
    "redshift",
    "internal_names",
    "reporting_group",
    "source_group",
    "discoverydate",
    "time_received",
    "creationdate",
    "lastmodified",
];
// Where each one is in a `State`, after the name.
const CLASS: usize = 1;
const REDSHIFT: usize = 2;
const ALIASES: usize = 3;
const REPORTING: usize = 4;
const SOURCE: usize = 5;
const DISCOVERED: usize = 6;
const RECEIVED: usize = 7;
const CREATED: usize = 8;
const MODIFIED: usize = 9;
/// The state `n` written with these values.
const SAME: &str = "SELECT 1 FROM tns_state WHERE name=?1 AND ra=?2 AND dec=?3 AND class=?4 AND redshift=?5
    AND internal_names=?6 AND reporting_group=?7 AND source_group=?8 AND discovered=?9 AND received=?10
    AND created=?11 AND modified=?12 AND n=?13";
/// TNS shows a report some time after receiving it: over 10 minutes for 24 of the 59,112 received since 2025, and
/// over an hour for 5. So the end of a copy can lack some of what was received just before.
const SETTLES: i64 = 3600;

fn bad(e: impl std::fmt::Display) -> Error {
    Error::Contract(e.to_string())
}

/// A time as TNS writes it. A fraction counts as the next second, so that nothing is known too early.
fn moment(s: &str) -> Option<i64> {
    let t = NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S%.f").ok()?.and_utc();
    Some(t.timestamp() + i64::from(t.timestamp_subsec_nanos() > 0))
}
fn date(s: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(s, 0).unwrap_or_default()
}

/// Writes one file of TNS into the history, inside the transaction of whoever calls.
pub struct Recorder<'a> {
    t: &'a Connection,
    copy: i64,
    kind: &'static str,
    start: i64,
    until: i64,
    /// The next whole file already here, if this one is older.
    next: Option<(i64, i64)>,
    columns: Vec<usize>,
    keys: HashSet<Box<str>>,
}

impl<'a> Recorder<'a> {
    /// `kind` is `daily`, `loaded` (both whole) or `hour`.
    pub fn new(
        t: &'a Connection,
        kind: &'static str,
        start: DateTime<Utc>,
        until: DateTime<Utc>,
        head: &csv::StringRecord,
    ) -> Result<Self, Error> {
        let column = |n: &&str| head.iter().position(|c| c == *n).ok_or_else(|| bad(format!("missing column {n}")));
        let columns = COLUMNS.iter().chain(&TEXTS).map(column);
        let copy = t.query_row("SELECT ifnull(max(n),0)+1 FROM tns_copy", [], |r| r.get(0)).map_err(bad)?;
        let until = until.timestamp();
        let next = t
            .query_row(
                "SELECT n, until FROM tns_copy WHERE kind<>'hour' AND until>?1 ORDER BY until, n DESC LIMIT 1",
                [until],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(bad)?;
        let columns = columns.collect::<Result<_, _>>()?;
        Ok(Self { t, copy, kind, start: start.timestamp(), until, next, columns, keys: HashSet::new() })
    }

    /// The last thing known of an object at a moment.
    fn before(&self, key: &str, at: i64) -> Result<Option<(i64, Option<i64>)>, Error> {
        self.t
            .prepare_cached("SELECT at,state FROM tns_seen WHERE key=?1 AND at<=?2 ORDER BY at DESC, copy DESC LIMIT 1")
            .and_then(|mut s| s.query_row(params![key, at], |r| Ok((r.get(0)?, r.get(1)?))).optional())
            .map_err(bad)
    }

    fn write(&self, key: &str, at: i64, state: Option<i64>, before: Option<i64>) -> Result<(), Error> {
        let mut add = self.t.prepare_cached("INSERT OR REPLACE INTO tns_seen VALUES(?1,?2,?3,?4)").map_err(bad)?;
        // An older file came late. The next whole one noted only what changed, so what it did not note is said now:
        // otherwise this state would seem to last beyond it.
        if let Some((copy, until)) = self.next.filter(|n| at < n.1) {
            let mut s = self
                .t
                .prepare_cached("SELECT 1 FROM tns_seen WHERE key=?1 AND at>?2 AND at<=?3 LIMIT 1")
                .map_err(bad)?;
            if !s.exists(params![key, at, until]).map_err(bad)? {
                add.execute(params![key, until, copy, before]).map_err(bad)?;
            }
        }
        add.execute(params![key, at, self.copy, state]).map(|_| ()).map_err(bad)
    }

    pub fn row(&mut self, r: &csv::StringRecord) -> Result<(), Error> {
        let c = |n: usize| &r[self.columns[n]];
        let number = |n: usize| c(n).parse::<f64>().map_err(bad);
        let key = c(0);
        let name = format!("{} {}", c(1), c(2));
        let pos = Position::new(number(3)?, number(4)?).map_err(bad)?;
        // The file can be made a little after the moment it ends: what was changed meanwhile counts from its change.
        let at = moment(c(13)).map_or(self.until, |m| m.max(self.until));
        let before = self.before(key, at)?;
        let name = name.trim();
        let texts: Vec<&str> = (COLUMNS.len()..self.columns.len()).map(c).collect();
        let mut values: Vec<&dyn ToSql> = vec![&name, &pos.ra, &pos.dec];
        values.extend(texts.iter().map(|t| t as &dyn ToSql));
        let same = |n: i64| {
            let mut s = self.t.prepare_cached(SAME).map_err(bad)?;
            let mut values = values.clone();
            values.push(&n);
            s.exists(&values[..]).map_err(bad)
        };
        let last = before.and_then(|b| b.1);
        let kept = match last {
            Some(n) => same(n)?,
            None => false,
        };
        // An hour lists few objects: that it still had this state is noted too.
        if !kept || (self.kind == "hour" && before.is_some_and(|b| b.0 < at)) {
            // A file that is older than the first one mostly has the states that came later.
            let after: Option<i64> = if kept || self.next.is_none() {
                None
            } else {
                self.t
                    .prepare_cached("SELECT state FROM tns_seen WHERE key=?1 AND at>?2 ORDER BY at, copy LIMIT 1")
                    .and_then(|mut s| s.query_row(params![key, at], |r| r.get(0)).optional())
                    .map_err(bad)?
                    .flatten()
            };
            let state = match (last.filter(|_| kept), after) {
                (Some(n), _) => n,
                (None, Some(n)) if same(n)? => n,
                _ => self
                    .t
                    .prepare_cached("INSERT INTO tns_state VALUES(NULL,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)")
                    .and_then(|mut s| s.insert(&values[..]))
                    .map_err(bad)?,
            };
            self.write(key, at, Some(state), last)?;
        }
        self.keys.insert(key.into());
        Ok(())
    }

    /// Notes the file itself, and what a whole file no longer has. Returns how many objects are gone. It refuses a
    /// file that lacks more than `most` of the objects that the files around it have.
    pub fn finish(self, most: usize) -> Result<usize, Error> {
        let (mut gone, mut missing) = (vec![], 0);
        if self.kind != "hour" {
            let sql = "SELECT key,at,state,received FROM tns_seen LEFT JOIN tns_state ON n=state ORDER BY key,at,copy";
            let mut s = self.t.prepare(sql).map_err(bad)?;
            let mut rows = s.query([]).map_err(bad)?;
            // The key, its last state before this file ends, and whether a later file says it had to be here.
            let mut last: Option<(String, Option<i64>, bool)> = None;
            let mut done = |last: Option<(String, Option<i64>, bool)>| {
                if let Some((key, state, due)) = last.filter(|l| !self.keys.contains(l.0.as_str())) {
                    missing += usize::from(state.is_some() || due);
                    gone.extend(state.map(|s| (key, s)));
                }
            };
            while let Some(r) = rows.next().map_err(bad)? {
                let key = r.get_ref(0).map_err(bad)?.as_str().map_err(bad)?;
                let (at, state): (i64, Option<i64>) = (r.get(1).map_err(bad)?, r.get(2).map_err(bad)?);
                let first = last.as_ref().is_none_or(|l| l.0 != key);
                if first {
                    done(last.replace((key.into(), None, false)));
                }
                let Some(l) = &mut last else { continue };
                if at <= self.until {
                    l.1 = state;
                } else if first && state.is_some() {
                    let received = r.get_ref(3).map_err(bad)?.as_str().map_err(bad)?;
                    l.2 = moment(received).is_some_and(|r| r < self.until - SETTLES);
                }
            }
            done(last);
        }
        if missing > most {
            return Err(bad(format!("{missing} objects that should be in it are not: the file is incomplete")));
        }
        for (key, state) in &gone {
            self.write(key, self.until, None, Some(*state))?;
        }
        self.t
            .execute(
                "INSERT INTO tns_copy VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    self.copy,
                    self.kind,
                    self.start,
                    self.until,
                    Utc::now().to_rfc3339(),
                    i64::try_from(self.keys.len()).map_err(bad)?
                ],
            )
            .map_err(bad)?;
        Ok(gone.len())
    }
}

/// An hour without reports carries no column names, and still says that nothing changed.
pub fn quiet_hour(t: &Connection, start: DateTime<Utc>, until: DateTime<Utc>) -> Result<(), Error> {
    let head: Vec<&str> = COLUMNS.iter().chain(&TEXTS).copied().collect();
    Recorder::new(t, "hour", start, until, &head.into())?.finish(usize::MAX).map(|_| ())
}

/// The present copy (`local`) as it is now. An older astrocrab changes it without telling the history.
fn present(until: Option<DateTime<Utc>>, hour: Option<DateTime<Utc>>, fingerprint: &str) -> String {
    let t = |t: Option<DateTime<Utc>>| t.map_or(String::new(), |t| t.timestamp().to_string());
    format!("{}|{}|{fingerprint}", t(until), t(hour))
}

/// Notes, at the end of an import, which present copy goes with the history.
pub fn in_step(t: &Connection) -> Result<(), Error> {
    let fingerprint = bulk::fingerprint_of(t, "tns").map_err(bad)?;
    let now = present(store::meta_time(t, "tns_until"), store::meta_time(t, "tns_hour"), &fingerprint);
    store::set_meta(t, "tns_history", &now).map_err(bad)
}

/// Whether the history ends before the present copy: then a new daily file is worth its download.
pub fn behind(c: &Connection) -> bool {
    let until = copies(c).ok().and_then(|(chains, _, _)| chains.last().map(|x| x.1));
    until < store::meta_time(c, "tns_until").map(|t| t.timestamp())
}

/// The history, in words.
pub fn describe(c: &Connection) -> String {
    let Ok((chains, _, _)) = copies(c) else { return "unreadable".into() };
    let (Some(first), Some(last)) = (chains.first(), chains.last()) else { return "none yet".into() };
    let show = |t: i64| date(t).format("%Y-%m-%d %H:%M").to_string();
    let mut text = format!("versions from {} to {} UTC, with {} gaps", show(first.0), show(last.1), chains.len() - 1);
    if behind(c) {
        text += "; behind the present copy: update again in half an hour";
    }
    text
}

/// Adds an old daily file (`.csv.zip` or `.csv`) to the history, and only to it: the present copy does not change.
/// Returns when it ends, its rows, and how many objects held before that moment it does not have.
pub fn load(db: &mut Connection, path: &Path, minimum: usize) -> Result<(DateTime<Utc>, usize, usize), Error> {
    let body = std::fs::read(path).map_err(|e| bad(format!("{}: {e}", path.display())))?;
    let csv = if body.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(Cursor::new(body)).map_err(bad)?;
        let mut out = vec![];
        z.by_name("tns_public_objects.csv").map_err(bad)?.take(local::MAX_CSV).read_to_end(&mut out).map_err(bad)?;
        out
    } else {
        body
    };
    let mut reader = BufReader::new(csv.as_slice());
    let mut day = String::new();
    reader.read_line(&mut day).map_err(bad)?;
    let until = local::time(day.trim())?;
    if until > Utc::now() + TimeDelta::hours(1) {
        return Err(bad(format!("it ends in the future: {until}")));
    }
    let t = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(bad)?;
    let mut csv = csv::Reader::from_reader(reader);
    let mut recorder = Recorder::new(&t, "loaded", until, until, csv.headers().map_err(bad)?)?;
    let mut r = csv::StringRecord::new();
    while csv.read_record(&mut r).map_err(bad)? {
        recorder.row(&r)?;
    }
    let rows = recorder.keys.len();
    if rows < minimum {
        return Err(bad(format!("only {rows} objects: it is not a whole daily file")));
    }
    let gone = recorder.finish((rows / 100).max(100))?;
    t.commit().map_err(bad)?;
    Ok((until, rows, gone))
}

/// One version of an object, as the file had it.
struct State {
    pos: Position,
    received: Option<i64>,
    /// Name and `TEXTS`, one after another. There are many: one piece of memory each.
    text: Box<str>,
    ends: [u32; 10],
}
impl State {
    fn text(&self, n: usize) -> &str {
        let from = if n == 0 { 0 } else { self.ends[n - 1] as usize };
        &self.text[from..self.ends[n] as usize]
    }
    fn some(&self, n: usize) -> Option<&str> {
        Some(self.text(n)).filter(|t| !t.is_empty())
    }
}

struct Object {
    key: Box<str>,
    /// Its part of `Past::seen`.
    first: usize,
    end: usize,
}

type Chains = Vec<(i64, i64)>;
/// Stretches without gaps, each from a whole file on; the moments when everything was looked at; and the last hour.
fn copies(c: &Connection) -> Result<(Chains, Vec<i64>, Option<i64>), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let mut s =
        c.prepare("SELECT DISTINCT kind='hour', start, until FROM tns_copy ORDER BY until, 1 DESC").map_err(sql)?;
    let rows =
        s.query_map([], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).map_err(sql)?;
    let (mut chains, mut looks, mut last) = (Chains::new(), vec![], None);
    for r in rows {
        let (hour, start, until) = r.map_err(sql)?;
        if hour {
            last = Some(until);
        }
        match chains.last_mut() {
            Some(x) if x.1 == start || x.1 == until => x.1 = until,
            _ if hour => continue,
            _ => chains.push((until, until)),
        }
        looks.push(until);
    }
    looks.dedup();
    Ok((chains, looks, last))
}

/// The whole history, as it was read.
pub struct Past {
    objects: Vec<Object>,
    seen: Vec<(i64, Option<u32>)>,
    states: Vec<State>,
    /// Every position that each object has had, by declination.
    places: Vec<(f64, u32)>,
    chains: Chains,
    looks: Vec<i64>,
    hour: Option<i64>,
    out_of_step: bool,
    undated: usize,
    fingerprint: String,
}

/// Reads it in the transaction that also read the present copy, `held`.
pub fn read(c: &Connection, held: &bulk::Held) -> Result<Past, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let mut past = Past {
        objects: vec![],
        seen: vec![],
        states: vec![],
        places: vec![],
        chains: vec![],
        looks: vec![],
        hour: None,
        out_of_step: false,
        undated: 0,
        fingerprint: String::new(),
    };
    let there: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('tns_copy','tns_state','tns_seen')",
            [],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if there == 3 {
        (past.chains, past.looks, past.hour) = copies(c)?;
        past.fill(c).map_err(sql)?;
        let noted: Option<String> =
            c.query_row("SELECT value FROM meta WHERE key='tns_history'", [], |r| r.get(0)).optional().map_err(sql)?;
        let now = present(held.until(), held.hour(), held.fingerprint());
        // With files given by hand and no present copy, there is nothing to be out of step with.
        past.out_of_step = noted.map_or(held.until().is_some(), |n| n != now);
    }
    past.fingerprint = past.digest();
    Ok(past)
}

/// Whether the files up to that moment had the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Listed {
    #[serde(rename = "listed")]
    Yes,
    #[serde(rename = "not_yet_listed")]
    NotYet,
    Withdrawn,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Versions {
    Continuous,
    Gap,
    BeforeFirstCopy,
    NoCopy,
}

#[derive(Serialize)]
struct Values<'a> {
    /// `known`: the last moment, up to the one asked, when it was seen so. `not_known_then`: the first one, after it.
    as_of: DateTime<Utc>,
    name: &'a str,
    class: String,
    kind: Kind,
    position: Position,
    separation_arcsec: f64,
    redshift: Option<f64>,
    internal_names: Vec<&'a str>,
    reporting_group: Option<&'a str>,
    source_group: Option<&'a str>,
    discovery_date: Option<&'a str>,
    creation_date: Option<&'a str>,
    last_modified: Option<&'a str>,
}

#[derive(Serialize)]
struct Match<'a> {
    key: &'a str,
    time_received: DateTime<Utc>,
    listed: Listed,
    known: Option<Values<'a>>,
    not_known_then: Option<Values<'a>>,
}

#[derive(Serialize)]
struct Undated<'a> {
    key: &'a str,
    time_received: &'a str,
}

/// The answer for one position and one moment.
#[derive(Serialize)]
pub struct Answer<'a> {
    time: Option<DateTime<Utc>>,
    status: Status,
    problems: Vec<Problem>,
    versions: Versions,
    versions_as_of: Option<DateTime<Utc>>,
    matches: Vec<Match<'a>>,
    undated: Vec<Undated<'a>>,
}
impl Answer<'_> {
    pub fn refused() -> Self {
        Self {
            time: None,
            status: Status::Error,
            problems: vec![Problem::BadRequest],
            versions: Versions::NoCopy,
            versions_as_of: None,
            matches: vec![],
            undated: vec![],
        }
    }
}

#[derive(Serialize)]
struct Stretch {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

/// The history in the header line.
#[derive(Serialize)]
pub struct Header {
    scope: &'static str,
    time: Option<DateTime<Utc>>,
    problems: Vec<Problem>,
    until: Option<DateTime<Utc>>,
    presence_before: Option<DateTime<Utc>>,
    versions_within: Vec<Stretch>,
    hour: Option<DateTime<Utc>>,
    required_until: Option<DateTime<Utc>>,
    objects: usize,
    versions: usize,
    undated: usize,
    fingerprint: String,
}

const SCOPE: &str = "Only TNS. An object matches if TNS had received its report by that time, which is not when it was \
                     made public. Objects withdrawn before the first copy, or never public, cannot be seen here. \
                     `not_known_then` holds values from after the time asked: never use them as known.";

impl Past {
    fn fill(&mut self, c: &Connection) -> rusqlite::Result<()> {
        let mut index = std::collections::HashMap::new();
        let mut s = c.prepare("SELECT * FROM tns_state")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let (mut text, mut ends) = (String::new(), [0; 10]);
            for (n, end) in ends.iter_mut().enumerate() {
                text += r.get_ref(if n == 0 { 1 } else { n + 3 })?.as_str()?;
                *end = u32::try_from(text.len()).unwrap_or(u32::MAX);
            }
            let pos = Position { ra: r.get(2)?, dec: r.get(3)? };
            let mut state = State { pos, received: None, text: text.into(), ends };
            state.received = moment(state.text(RECEIVED));
            index.insert(r.get::<_, i64>(0)?, self.states.len() as u32);
            self.states.push(state);
        }
        let mut s = c.prepare("SELECT key,at,state FROM tns_seen ORDER BY key,at,copy")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let key = r.get_ref(0)?.as_str()?;
            let state = match r.get::<_, Option<i64>>(2)? {
                Some(n) => Some(*index.get(&n).ok_or(rusqlite::Error::QueryReturnedNoRows)?),
                None => None,
            };
            if self.objects.last().is_none_or(|o| *o.key != *key) {
                self.objects.push(Object { key: key.into(), first: self.seen.len(), end: 0 });
            }
            self.seen.push((r.get(1)?, state));
            if let Some(o) = self.objects.last_mut() {
                o.end = self.seen.len();
            }
        }
        for (n, o) in self.objects.iter().enumerate() {
            let mut decs: Vec<f64> =
                self.seen[o.first..o.end].iter().filter_map(|s| s.1).map(|s| self.states[s as usize].pos.dec).collect();
            decs.sort_by(f64::total_cmp);
            decs.dedup();
            self.places.extend(decs.into_iter().map(|d| (d, n as u32)));
            let last = self.seen[o.first..o.end].iter().rev().find_map(|s| s.1);
            self.undated += usize::from(last.is_some_and(|s| self.states[s as usize].received.is_none()));
        }
        self.places.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Ok(())
    }

    /// SHA-256 of the stretches and of every version, by key and moment: the recipe is in docs/known-at.md.
    fn digest(&self) -> String {
        let mut d = digest::Context::new(&digest::SHA256);
        for (a, b) in &self.chains {
            d.update(&a.to_le_bytes());
            d.update(&b.to_le_bytes());
        }
        let text = |d: &mut digest::Context, t: &str| {
            d.update(&(t.len() as u64).to_le_bytes());
            d.update(t.as_bytes());
        };
        for o in &self.objects {
            text(&mut d, &o.key);
            for (at, state) in &self.seen[o.first..o.end] {
                d.update(&at.to_le_bytes());
                d.update(&[u8::from(state.is_some())]);
                if let Some(s) = state.map(|s| &self.states[s as usize]) {
                    (0..10).for_each(|n| text(&mut d, s.text(n)));
                    d.update(&s.pos.ra.to_le_bytes());
                    d.update(&s.pos.dec.to_le_bytes());
                }
            }
        }
        format!("history1-sha256:{}", hex(d.finish().as_ref()))
    }

    fn until(&self) -> Option<i64> {
        self.chains.last().map(|c| c.1)
    }

    /// What is wrong whatever the moment.
    fn problems(&self, required: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Vec<Problem> {
        let Some(until) = self.until() else { return vec![Problem::NoCopy] };
        let mut v = vec![];
        if date(until) > now + TimeDelta::hours(1) {
            v.push(Problem::CutoffInTheFuture);
        }
        if self.out_of_step {
            v.push(Problem::OutOfStep);
        }
        if required.is_some_and(|r| date(until) < r) {
            v.push(Problem::BeforeRequiredCutoff);
        }
        v
    }

    pub fn header(&self, time: Option<DateTime<Utc>>, required: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Header {
        Header {
            scope: SCOPE,
            time,
            problems: self.problems(required, now),
            until: self.until().map(date),
            presence_before: self.until().map(|u| date(u - SETTLES)),
            versions_within: self.chains.iter().map(|(a, b)| Stretch { from: date(*a), to: date(*b) }).collect(),
            hour: self.hour.map(date),
            required_until: required,
            objects: self.objects.len(),
            versions: self.seen.iter().filter(|s| s.1.is_some()).count(),
            undated: self.undated,
            fingerprint: self.fingerprint.clone(),
        }
    }

    fn values(&self, state: u32, as_of: i64, p: Position) -> Values<'_> {
        let s = &self.states[state as usize];
        let (class, kind, _) = local::classify("tns", s.text(CLASS));
        Values {
            as_of: date(as_of),
            name: s.text(0),
            class,
            kind,
            position: s.pos,
            separation_arcsec: p.separation(&s.pos),
            redshift: s.text(REDSHIFT).trim().parse().ok(),
            internal_names: s.text(ALIASES).split(',').map(str::trim).filter(|n| !n.is_empty()).collect(),
            reporting_group: s.some(REPORTING).filter(|g| *g != "None"),
            source_group: s.some(SOURCE).filter(|g| *g != "None"),
            discovery_date: s.some(DISCOVERED),
            creation_date: s.some(CREATED),
            last_modified: s.some(MODIFIED),
        }
    }

    pub fn answer(
        &self,
        p: Position,
        radius: f64,
        time: DateTime<Utc>,
        required: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Answer<'_> {
        let t = time.timestamp();
        // The last moment, up to `t`, when every object was looked at.
        let look = |t: i64| self.looks[..self.looks.partition_point(|l| *l <= t)].last().copied();
        let looked = look(t);
        let versions = match self.chains.first() {
            None => Versions::NoCopy,
            Some(c) if t < c.0 => Versions::BeforeFirstCopy,
            _ if self.chains.iter().any(|c| c.0 <= t && t <= c.1) => Versions::Continuous,
            _ => Versions::Gap,
        };
        let band = radius / 3600.0 + 1e-9;
        let first = self.places.partition_point(|x| x.0 < p.dec - band);
        let near = self.places[first..].iter().take_while(|x| x.0 <= p.dec + band).map(|x| x.1);
        let mut near: Vec<u32> = near.collect();
        near.sort_unstable();
        near.dedup();
        let (mut matches, mut undated) = (vec![], vec![]);
        for o in near.into_iter().map(|n| &self.objects[n as usize]) {
            let seen = &self.seen[o.first..o.end];
            let (then, later) = seen.split_at(seen.partition_point(|s| s.0 <= t));
            // What was known; if nothing, the nearest thing that came later.
            let known = then.iter().rev().find_map(|s| Some((s.0, s.1?)));
            let Some((at, state)) = known.or_else(|| later.iter().find_map(|s| Some((s.0, s.1?)))) else { continue };
            let s = &self.states[state as usize];
            if p.separation(&s.pos) > radius {
                continue;
            }
            let Some(received) = s.received else {
                undated.push(Undated { key: &o.key, time_received: s.text(RECEIVED) });
                continue;
            };
            if received > t {
                continue;
            }
            let gone = then.last().filter(|s| s.1.is_none()).map(|_| {
                // The first of the last run without a state.
                then.iter().rev().take_while(|s| s.1.is_none()).last().map_or(t, |s| s.0)
            });
            let listed = match (known, gone) {
                (Some(_), Some(_)) => Listed::Withdrawn,
                (Some(_), None) => Listed::Yes,
                // A copy that ends at a moment holds what came before it.
                _ if looked.is_some_and(|l| received < l) => Listed::NotYet,
                _ => Listed::Unknown,
            };
            let confirmed = gone.map_or(looked, |g| look(g - 1)).map_or(at, |l| l.max(at));
            matches.push(Match {
                key: &o.key,
                time_received: date(received),
                listed,
                known: known.map(|_| self.values(state, confirmed, p)),
                not_known_then: known.is_none().then(|| self.values(state, at, p)),
            });
        }
        let far = |m: &Match| m.known.as_ref().or(m.not_known_then.as_ref()).map_or(0.0, |v| v.separation_arcsec);
        matches.sort_by(|a, b| far(a).total_cmp(&far(b)).then_with(|| a.key.cmp(b.key)));

        let mut problems = self.problems(required, now);
        match self.until() {
            Some(until) if t >= until => {
                problems.push(Problem::KnownAtAfterCutoff);
                if self.hour.is_some_and(|h| h > until) {
                    problems.push(Problem::HourlyGap);
                }
            }
            Some(until) if t >= until - SETTLES => problems.push(Problem::NearCutoff),
            _ => {}
        }
        if !undated.is_empty() {
            problems.push(Problem::UndatedObject);
        }
        let status =
            if matches.is_empty() { problems.first().map_or(Status::Absent, |p| p.status()) } else { Status::Found };
        Answer { time: Some(time), status, problems, versions, versions_as_of: looked.map(date), matches, undated }
    }
}
