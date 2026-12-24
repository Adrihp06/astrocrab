//! Compares many positions with the local copies, and nothing else: no network, and not one byte written.
//! The contract is in docs/local-match.md.
use crate::geo::Position;
use crate::model::Kind;
use crate::{local, past, store};
use aws_lc_rs::digest;
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const SCHEMA: &str = "astrocrab.local-match";
pub const VERSION: u32 = 1;
/// The only catalogues with a copy here.
pub const SOURCES: [&str; 2] = ["exoplanets", "tns"];
const SCOPE: &str = "Only TNS and the confirmed exoplanets of the NASA Exoplanet Archive have a copy here. `absent` says \
                     nothing about any other catalogue: Gaia, SIMBAD, variable stars, asteroids...";
/// The usual search radius, in arcseconds.
const RADIUS: f64 = 30.0;
const MAX_RADIUS: f64 = 7200.0;

/// What a source says about a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Found,
    Error,
    Stale,
    Incomplete,
    Absent,
}

/// Why a copy cannot say that something is absent. In order: the first one gives the status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    BadRequest,
    NoCopy,
    CutoffInTheFuture,
    Stale,
    HourlyGap,
    BeforeRequiredCutoff,
    // Only in questions about the past: see docs/known-at.md.
    OutOfStep,
    KnownAtAfterCutoff,
    NearCutoff,
    UndatedObject,
    SeeKnownAt,
    NoPast,
}

impl Problem {
    pub fn status(self) -> Status {
        match self {
            Self::BadRequest | Self::NoCopy | Self::CutoffInTheFuture | Self::SeeKnownAt | Self::NoPast => {
                Status::Error
            }
            Self::Stale => Status::Stale,
            Self::HourlyGap
            | Self::BeforeRequiredCutoff
            | Self::OutOfStep
            | Self::KnownAtAfterCutoff
            | Self::NearCutoff
            | Self::UndatedObject => Status::Incomplete,
        }
    }
}

struct Object {
    key: Box<str>,
    name: Box<str>,
    class: Box<str>,
    date: Box<str>,
    pos: Position,
}

/// One source as it was read, sorted by declination.
pub struct Held {
    objects: Vec<Object>,
    fingerprint: String,
    until: Option<DateTime<Utc>>,
    hour: Option<DateTime<Utc>>,
}
pub type Snapshot = BTreeMap<&'static str, Held>;

#[derive(Serialize)]
struct Gap {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

/// A copy in the header line.
#[derive(Serialize)]
struct State {
    status_without_match: Status,
    problems: Vec<Problem>,
    until: Option<DateTime<Utc>>,
    hour: Option<DateTime<Utc>>,
    gaps: Vec<Gap>,
    required_until: Option<DateTime<Utc>>,
    stale_after_hours: i64,
    rows: usize,
    fingerprint: String,
}

#[derive(Serialize)]
struct Header<'a> {
    schema: &'static str,
    version: u32,
    r#type: &'static str,
    snapshot: &'a str,
    astrocrab: &'static str,
    utc: DateTime<Utc>,
    scope: &'static str,
    sources: &'a BTreeMap<&'static str, State>,
    #[serde(skip_serializing_if = "Option::is_none")]
    known_at: Option<&'a past::Header>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    ra: f64,
    dec: f64,
    error_arcsec: Option<f64>,
    radius_arcsec: Option<f64>,
    /// Any value counts as given, even `null`: a lost date must not become a question about today.
    #[serde(default, deserialize_with = "given")]
    known_at: Option<serde_json::Value>,
}

fn given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(d).map(Some)
}

#[derive(Serialize)]
struct Match<'a> {
    source: &'static str,
    key: &'a str,
    name: &'a str,
    class: String,
    kind: Kind,
    discovery_date: Option<&'a str>,
    position: Position,
    separation_arcsec: f64,
}

#[derive(Serialize)]
struct Answer<'a> {
    status: Status,
    problems: &'a [Problem],
    matches: Vec<Match<'a>>,
}

#[derive(Serialize)]
struct Line<'a> {
    schema: &'static str,
    version: u32,
    r#type: &'static str,
    snapshot: &'a str,
    line: usize,
    id: Option<String>,
    error: Option<String>,
    radius_arcsec: Option<f64>,
    sources: BTreeMap<&'static str, Answer<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    known_at: Option<past::Answer<'a>>,
}

/// The moment of the questions about the past.
#[derive(Debug, Clone, Copy)]
pub enum KnownAt {
    /// For every line without its own.
    Time(DateTime<Utc>),
    /// Every line brings its own.
    Each,
}

pub fn parse_known_at(s: &str) -> Result<KnownAt, String> {
    if s == "each" {
        return Ok(KnownAt::Each);
    }
    s.parse().map(KnownAt::Time).map_err(|_| format!("expected `each` or a UTC date like 2026-12-21T00:00:00Z: {s:?}"))
}

/// A minimum cutoff: `tns=2026-12-24T11:00:00Z`.
pub fn parse_need(s: &str) -> Result<(&'static str, DateTime<Utc>), String> {
    let (source, time) = s.split_once('=').ok_or("expected SOURCE=UTC")?;
    let source = SOURCES.into_iter().find(|x| *x == source).ok_or(format!("the sources are {}", SOURCES.join(", ")))?;
    Ok((source, time.parse().map_err(|_| format!("invalid date: {time:?}"))?))
}

fn beside(base: &Path, suffix: &str) -> PathBuf {
    let mut p = base.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Size and time of the base, and whether everything is in it: no write-ahead log or journal with data.
fn stamp(base: &Path) -> std::io::Result<(u64, SystemTime, bool)> {
    let m = std::fs::metadata(base)?;
    let mut quiet = true;
    for suffix in ["-wal", "-journal"] {
        match std::fs::metadata(beside(base, suffix)) {
            Ok(x) => quiet &= x.len() == 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok((m.len(), m.modified()?, quiet))
}

/// Everything that the copies hold at one moment, without creating or changing any file. Not for a process that also
/// writes the base at the same time: see `steady`.
///
/// SQLite wants to create `-wal` and `-shm` next to a base like this one, even just to read it. So:
/// - with nothing in the log, the base is a plain file: it is read as immutable, and read again if it changed meanwhile;
/// - otherwise somebody is writing, or was cut short: SQLite gives a consistent view, using the `-shm` that is there.
pub fn read(base: &Path) -> Result<Snapshot, String> {
    steady(base, read_all)
}

/// The same, with the history of TNS at that same moment.
pub fn read_with_past(base: &Path) -> Result<(Snapshot, past::Past), String> {
    steady(base, |c| {
        let t = c.unchecked_transaction().map_err(|e| e.to_string())?;
        let all = read_rows(&t)?;
        let past = past::read(&t, &all["tns"])?;
        Ok((all, past))
    })
}

/// What `f` reads, once nothing changed while it was reading.
///
/// Only for a process that does not write the base meanwhile, as `local match` and `local transits`. SQLite shares the
/// `-shm` inside a process: opened here first, to read, a writer would get "attempt to write a readonly database".
/// Other processes are not affected.
pub(crate) fn steady<T>(base: &Path, f: impl Fn(&Connection) -> Result<T, String>) -> Result<T, String> {
    let fail = |e: String| format!("{} cannot be read: {e}", base.display());
    let look = || {
        stamp(base).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("there are no local copies in {}: run `astrocrab local update` first", base.display())
            }
            _ => fail(e.to_string()),
        })
    };
    let mut last = String::new();
    for _ in 0..20 {
        let before = look()?;
        let r = connect(base, before.2).and_then(|c| f(&c));
        match r {
            Ok(v) if !before.2 || look()? == before => return Ok(v),
            Err(e) if before.2 && look()? == before => return Err(fail(e)),
            Ok(_) => last = "it keeps changing".into(),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let hint = if beside(base, "-wal").exists() && !beside(base, "-shm").exists() {
        "; its -wal file has data but there is no -shm file: `astrocrab local update` repairs it"
    } else {
        ""
    };
    Err(fail(last + hint))
}

fn connect(base: &Path, quiet: bool) -> Result<Connection, String> {
    let full = std::path::absolute(base).map_err(|e| e.to_string())?;
    let mut u = reqwest::Url::from_file_path(full).map_err(|()| "invalid path")?;
    u.set_query(Some(if quiet { "mode=ro&immutable=1" } else { "mode=ro&readonly_shm=1" }));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let c = Connection::open_with_flags(u.as_str(), flags).map_err(|e| e.to_string())?;
    c.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
    Ok(c)
}

fn read_all(c: &Connection) -> Result<Snapshot, String> {
    // One transaction, so that rows and cutoffs belong together.
    read_rows(&*c.unchecked_transaction().map_err(|e| e.to_string())?)
}

fn objects(t: &Connection, source: &str) -> Result<Vec<Object>, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    // Without an index: the rows count, not what an index says about them.
    let mut s = t.prepare("SELECT key,name,class,date,ra,dec FROM local NOT INDEXED WHERE source=?1").map_err(sql)?;
    let mut rows = s.query([source]).map_err(sql)?;
    let mut objects = vec![];
    while let Some(r) = rows.next().map_err(sql)? {
        let text = |i: usize| r.get_ref(i)?.as_str().map(Box::from).map_err(rusqlite::Error::from);
        let pos = Position::new(r.get(4).map_err(sql)?, r.get(5).map_err(sql)?)?;
        let (key, name, class, date) =
            (|| Ok((text(0)?, text(1)?, text(2)?, text(3)?)))().map_err(|e: rusqlite::Error| e.to_string())?;
        objects.push(Object { key, name, class, date, pos });
    }
    Ok(objects)
}

/// The fingerprint of the rows of a source, as in the header.
pub fn fingerprint_of(t: &Connection, source: &str) -> Result<String, String> {
    Ok(fingerprint(&mut objects(t, source)?))
}

fn read_rows(t: &Connection) -> Result<Snapshot, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let health: String = t.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(sql)?;
    if health != "ok" {
        return Err(format!("it is damaged: {health}"));
    }
    let time = |key: String| -> Result<Option<DateTime<Utc>>, String> {
        let v: Option<String> =
            t.query_row("SELECT value FROM meta WHERE key=?1", [&key], |r| r.get(0)).optional().map_err(sql)?;
        v.map(|v| v.parse().map_err(|_| format!("{key} is not a date: {v:?}"))).transpose()
    };
    let mut all = Snapshot::new();
    for source in SOURCES {
        let mut objects = objects(t, source)?;
        let fingerprint = fingerprint(&mut objects);
        objects.sort_by(|a, b| a.pos.dec.total_cmp(&b.pos.dec));
        let hour = if source == "tns" { time("tns_hour".into())? } else { None };
        all.insert(source, Held { objects, fingerprint, until: time(format!("{source}_until"))?, hour });
    }
    Ok(all)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the rows by key, whatever their order in the file. Each text goes after its length, and all numbers
/// are little endian. The `1` changes if this recipe or the columns do.
fn fingerprint(objects: &mut [Object]) -> String {
    objects.sort_by(|a, b| a.key.cmp(&b.key));
    let mut d = digest::Context::new(&digest::SHA256);
    for o in objects {
        for text in [&o.key, &o.name, &o.class, &o.date] {
            d.update(&(text.len() as u64).to_le_bytes());
            d.update(text.as_bytes());
        }
        d.update(&o.pos.ra.to_le_bytes());
        d.update(&o.pos.dec.to_le_bytes());
    }
    format!("rows1-sha256:{}", hex(d.finish().as_ref()))
}

impl Held {
    pub fn until(&self) -> Option<DateTime<Utc>> {
        self.until
    }
    pub fn hour(&self) -> Option<DateTime<Utc>> {
        self.hour
    }
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    fn state(&self, source: &str, required: Option<DateTime<Utc>>, now: DateTime<Utc>) -> State {
        let limit = local::fresh_for(source);
        let mut problems = vec![];
        let mut gaps = vec![];
        if let Some(until) = self.until.filter(|_| !self.objects.is_empty()) {
            if until > now + TimeDelta::hours(1) {
                problems.push(Problem::CutoffInTheFuture);
            }
            if now - until > limit {
                problems.push(Problem::Stale);
            }
            if let Some(hour) = self.hour.filter(|h| *h > until) {
                problems.push(Problem::HourlyGap);
                // The hours of a day are added in order from midnight, so the last day has them all up to `hour`.
                let day = (hour - TimeDelta::seconds(1)).date_naive().and_time(chrono::NaiveTime::MIN).and_utc();
                gaps.push(Gap { from: until, to: if day > until { day } else { hour } });
            }
            if required.is_some_and(|r| until < r) {
                problems.push(Problem::BeforeRequiredCutoff);
            }
        } else {
            problems.push(Problem::NoCopy);
        }
        State {
            status_without_match: problems.first().map_or(Status::Absent, |p| p.status()),
            problems,
            until: self.until,
            hour: self.hour,
            gaps,
            required_until: required,
            stale_after_hours: limit.num_hours(),
            rows: self.objects.len(),
            fingerprint: self.fingerprint.clone(),
        }
    }

    /// Everything within the radius, the nearest first.
    fn matches(&self, source: &'static str, p: Position, radius: f64) -> Vec<Match<'_>> {
        // Two objects are never closer than their declinations, not even at the poles or across 0h.
        let band = radius / 3600.0 + 1e-9;
        let first = self.objects.partition_point(|o| o.pos.dec < p.dec - band);
        let mut v: Vec<_> = self.objects[first..]
            .iter()
            .take_while(|o| o.pos.dec <= p.dec + band)
            .map(|o| (p.separation(&o.pos), o))
            .filter(|(s, _)| *s <= radius)
            .collect();
        v.sort_by(|(s, a), (t, b)| s.total_cmp(t).then_with(|| a.key.cmp(&b.key)));
        v.into_iter()
            .map(|(separation_arcsec, o)| {
                let (class, kind, _) = local::classify(source, &o.class);
                Match {
                    source,
                    key: &o.key,
                    name: &o.name,
                    class,
                    kind,
                    discovery_date: Some(&*o.date).filter(|d| !d.is_empty()),
                    position: o.pos,
                    separation_arcsec,
                }
            })
            .collect()
    }
}

/// Position, radius and, in questions about the past, the moment.
type What = (Position, f64, Option<DateTime<Utc>>);

/// The id, even if the rest is wrong, and what to look for.
fn understand(line: &[u8], known_at: Option<KnownAt>) -> (Option<String>, Result<What, String>) {
    let q: Request = match serde_json::from_slice(line) {
        Ok(q) => q,
        Err(e) => {
            let v: Option<serde_json::Value> = serde_json::from_slice(line).ok();
            return (v.and_then(|v| Some(v.get("id")?.as_str()?.to_string())), Err(e.to_string()));
        }
    };
    let what = || {
        let pos = Position::new(q.ra, q.dec)?;
        let error = q.error_arcsec.unwrap_or(1.0);
        if !(0.01..=60.0).contains(&error) {
            return Err("the error must be between 0.01 and 60 arcseconds".into());
        }
        // The same circle as `look` for the source with the poorest positions.
        let radius = q.radius_arcsec.unwrap_or_else(|| RADIUS.max(5.0 * error.hypot(2.0) + 1.0));
        if !(radius > 0.0 && radius <= MAX_RADIUS) {
            return Err(format!("the radius must be over 0 and up to {MAX_RADIUS} arcseconds"));
        }
        let time = match (&q.known_at, known_at) {
            (None, None) => None,
            (Some(_), None) => return Err("`known_at` needs the option --known-at".into()),
            (None, Some(KnownAt::Time(t))) => Some(t),
            (None, Some(KnownAt::Each)) => return Err("`known_at` is missing".into()),
            (Some(v), _) => {
                let t = v.as_str().and_then(|t| t.parse().ok());
                Some(t.ok_or_else(|| format!("`known_at` is not a UTC date like 2026-12-21T00:00:00Z: {v}"))?)
            }
        };
        Ok((pos, radius, time))
    };
    let r = what();
    (Some(q.id), r)
}

/// One header line, and then one line for each line read, in the same order.
pub fn run(
    snapshot: &Snapshot,
    need: &[(&'static str, DateTime<Utc>)],
    now: DateTime<Utc>,
    input: impl BufRead,
    output: impl Write,
) -> Result<(), String> {
    run_known_at(snapshot, None, need, now, input, output)
}

/// The same, or what TNS had at a past moment if there is a history to ask.
pub fn run_known_at(
    snapshot: &Snapshot,
    history: Option<(&past::Past, KnownAt)>,
    need: &[(&'static str, DateTime<Utc>)],
    now: DateTime<Utc>,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), String> {
    let required = |source: &str| need.iter().filter(|n| n.0 == source).map(|n| n.1).max();
    let mut write = |v: serde_json::Result<String>| {
        let v = v.map_err(|e| e.to_string())?;
        writeln!(output, "{v}").map_err(|e| format!("writing the answers: {e}"))
    };
    let states: BTreeMap<_, _> = snapshot.iter().map(|(s, held)| (*s, held.state(s, required(s), now))).collect();
    let head = history.map(|(past, known_at)| {
        let time = if let KnownAt::Time(t) = known_at { Some(t) } else { None };
        past.header(time, required("tns"), now)
    });
    let mut everything = serde_json::to_vec(&states).map_err(|e| e.to_string())?;
    if let Some(h) = &head {
        everything.extend(serde_json::to_vec(h).map_err(|e| e.to_string())?);
    }
    let id = digest::digest(&digest::SHA256, &everything);
    let id = hex(&id.as_ref()[..8]);
    write(serde_json::to_string(&Header {
        schema: SCHEMA,
        version: VERSION,
        r#type: "header",
        snapshot: &id,
        astrocrab: env!("CARGO_PKG_VERSION"),
        utc: now,
        scope: SCOPE,
        sources: &states,
        known_at: head.as_ref(),
    }))?;
    let mut text = vec![];
    for line in 1.. {
        text.clear();
        if input.read_until(b'\n', &mut text).map_err(|e| format!("reading line {line}: {e}"))? == 0 {
            break;
        }
        let (request, what) = understand(&text, history.map(|h| h.1));
        let sources = snapshot.iter().map(|(source, held)| {
            let state = &states[source];
            let answer = match &what {
                // The present never answers a question about the past, not even by mistake.
                Ok((_, _, Some(_))) => {
                    let problems = if *source == "tns" { &[Problem::SeeKnownAt] } else { &[Problem::NoPast] };
                    Answer { status: Status::Error, problems, matches: vec![] }
                }
                Ok((pos, radius, None)) => {
                    let matches = held.matches(source, *pos, *radius);
                    let status = if matches.is_empty() { state.status_without_match } else { Status::Found };
                    Answer { status, problems: &state.problems, matches }
                }
                Err(_) => Answer { status: Status::Error, problems: &[Problem::BadRequest], matches: vec![] },
            };
            (*source, answer)
        });
        let known_at = history.map(|(past, _)| match &what {
            Ok((pos, radius, Some(time))) => past.answer(*pos, *radius, *time, required("tns"), now),
            _ => past::Answer::refused(),
        });
        write(serde_json::to_string(&Line {
            schema: SCHEMA,
            version: VERSION,
            r#type: "result",
            snapshot: &id,
            line,
            id: request,
            sources: sources.collect(),
            known_at,
            radius_arcsec: what.as_ref().ok().map(|w| w.1),
            error: what.as_ref().err().cloned(),
        }))?;
    }
    Ok(())
}

/// Where the base is, whether it exists or not.
pub fn base() -> Result<PathBuf, String> {
    Ok(store::place()?.join("astrocrab.db"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_change_halfway_is_read_again() {
        let folder = std::env::temp_dir().join(format!("astrocrab-steady-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let base = folder.join("a.db");
        let write = |v: &str| {
            let c = Connection::open(&base).unwrap();
            store::prepare(&c).unwrap();
            store::set_meta(&c, "x", v).unwrap();
        };
        write("old");
        std::thread::sleep(Duration::from_millis(50));
        let times = Cell::new(0);
        let got = steady(&base, |c| {
            times.set(times.get() + 1);
            let v = store::meta(c, "x");
            if times.get() == 1 {
                // A whole update: it opens the base, writes, empties the log into the base and closes. In this
                // same process it can, because a base read as immutable has no `-shm` open.
                write("new");
            }
            Ok(v)
        });
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((got, times.get()), (Ok(Some("new".into())), 2));
    }
}
