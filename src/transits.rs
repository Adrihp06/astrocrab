//! `local transits`: what the copies of the NASA Exoplanet Archive say about a TIC, and how a period and an epoch
//! compare with it. No network and not one byte written, as in `bulk`. It gives evidence and never a verdict.
//! The contract is in docs/local-transits.md.
use crate::archive::{PLANETS, TOI, Table};
use crate::ephemeris::{self, BTJD_ZERO, Ephemeris, Harmonic, Measure, SYSTEMS, Thresholds, Time};
use crate::geo::Position;
use crate::{bulk, local};
use aws_lc_rs::digest;
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::Path;

pub const SCHEMA: &str = "astrocrab.local-transits";
pub const VERSION: u32 = 1;
const SCOPE: &str = "Only the confirmed planets and the TESS objects of interest (TOI) of the NASA Exoplanet Archive have \
                     a copy here. `absent` means that this copy does not list that TIC: not that the star has no planet, \
                     and nothing about eclipsing binaries. `listed` does not mean that any period or epoch agrees.";
/// Three TESS pixels, in arcseconds.
const RADIUS: f64 = 63.0;
const MAX_RADIUS: f64 = 7200.0;

/// What a source says about a TIC. Nothing here is about periods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Listed,
    Error,
    Stale,
    Incomplete,
    Absent,
}

/// Why a copy cannot say that a TIC is absent. In order: the first one gives the status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    BadRequest,
    NoCopy,
    CutoffInTheFuture,
    Stale,
    /// The exoplanets of `local match` were renewed later, perhaps by an older Astrocrab
    OutOfStep,
    BeforeRequiredCutoff,
}
impl Problem {
    fn status(self) -> Status {
        match self {
            Self::BadRequest | Self::NoCopy | Self::CutoffInTheFuture => Status::Error,
            Self::Stale => Status::Stale,
            Self::OutOfStep | Self::BeforeRequiredCutoff => Status::Incomplete,
        }
    }
}

/// What to know about a period or an epoch before trusting its comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    PeriodMissing,
    PeriodIsALimit,
    PeriodErrorAssumed,
    EpochMissing,
    EpochIsALimit,
    EpochErrorAssumed,
    /// Its time system is not BJD_TDB, or does not say everything: see `system_error_days` and `shift_days`
    EpochSystemNotExact,
    EpochIsNotAJulianDate,
}

/// One published solution of an object.
struct Solution {
    preferred: bool,
    kind: Option<String>,
    period: Option<f64>,
    period_error: [Option<f64>; 2],
    period_limit: i8,
    epoch: Option<String>,
    epoch_system: String,
    epoch_error: [Option<f64>; 2],
    epoch_limit: i8,
    time: Option<Time>,
    duration: Option<f64>,
    duration_error: [Option<f64>; 2],
    duration_limit: i8,
    reference: Option<String>,
    url: Option<String>,
    published: Option<String>,
    updated: Option<String>,
}

struct Object {
    key: String,
    tic: Option<u64>,
    disposition: Option<String>,
    controversial: Option<bool>,
    transits: Option<bool>,
    ttv: Option<bool>,
    pos: Position,
    /// The first one is the one shown
    solutions: Vec<Solution>,
}

/// One source as it was read, sorted by declination.
pub struct Held {
    table: &'static Table,
    objects: Vec<Object>,
    by_tic: HashMap<u64, Vec<usize>>,
    rows: usize,
    fingerprint: String,
    until: Option<DateTime<Utc>>,
    /// Until when the exoplanets of `local match` go, and how many of them are not here
    other: Option<(DateTime<Utc>, usize)>,
}
pub type Snapshot = Vec<Held>;

#[derive(Serialize)]
struct Other {
    until: DateTime<Utc>,
    planets_missing_here: usize,
}

/// A copy in the header line.
#[derive(Serialize)]
struct State {
    status_if_not_listed: Status,
    problems: Vec<Problem>,
    until: Option<DateTime<Utc>>,
    newest_row: Option<String>,
    required_until: Option<DateTime<Utc>>,
    stale_after_hours: i64,
    rows: usize,
    objects: usize,
    /// They cannot be found by TIC, only by position
    objects_without_tic: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_match_exoplanets: Option<Other>,
    fingerprint: String,
}

#[derive(Serialize)]
struct Linked<'a> {
    thresholds: &'a Thresholds,
    sources: &'a BTreeMap<&'static str, State>,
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
    #[serde(flatten)]
    linked: Linked<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    tic: u64,
    period_days: Option<f64>,
    period_error_days: Option<f64>,
    epoch: Option<f64>,
    epoch_system: Option<String>,
    epoch_error_days: Option<f64>,
    duration_hours: Option<f64>,
    duration_error_hours: Option<f64>,
    ra: Option<f64>,
    dec: Option<f64>,
    radius_arcsec: Option<f64>,
}

#[derive(Serialize)]
struct Period {
    days: f64,
    error_up_days: Option<f64>,
    error_low_days: Option<f64>,
    /// As in the archive: 1 for an upper limit, -1 for a lower one
    limit: i8,
}
#[derive(Serialize)]
struct Epoch<T> {
    /// As it was given
    value: T,
    system: String,
    bjd_tdb: Option<f64>,
    btjd: Option<f64>,
    shift_days: Option<f64>,
    system_error_days: Option<f64>,
    error_up_days: Option<f64>,
    error_low_days: Option<f64>,
    limit: i8,
}
#[derive(Serialize)]
struct Duration {
    hours: f64,
    error_up_hours: Option<f64>,
    error_low_hours: Option<f64>,
    limit: i8,
    /// Observed minus this one
    difference_hours: Option<f64>,
}

/// What was understood of a request.
#[derive(Serialize)]
struct Asked {
    tic: u64,
    period: Option<Period>,
    epoch: Option<Epoch<f64>>,
    duration: Option<Duration>,
    position: Option<Position>,
    radius_arcsec: Option<f64>,
    notes: Vec<Note>,
    #[serde(skip)]
    signal: Ephemeris,
}

#[derive(Serialize)]
struct Disposition<'a> {
    code: Option<&'a str>,
    meaning: &'static str,
}

/// The rest of the published solutions of a planet, compared in the same way.
#[derive(Serialize, Default)]
struct Rest {
    count: usize,
    agree_in_period: usize,
    agree_in_period_and_epoch: usize,
}

#[derive(Serialize)]
struct Entry<'a> {
    source: &'static str,
    key: &'a str,
    name: String,
    tic: Option<u64>,
    disposition: Disposition<'a>,
    controversial: Option<bool>,
    transits: Option<bool>,
    timing_variations: Option<bool>,
    position: Position,
    separation_arcsec: Option<f64>,
    solution: Option<&'a str>,
    default_solution: Option<bool>,
    reference: Option<&'a str>,
    reference_url: Option<&'a str>,
    published: Option<&'a str>,
    updated: Option<&'a str>,
    period: Option<Period>,
    epoch: Option<Epoch<&'a str>>,
    duration: Option<Duration>,
    notes: Vec<Note>,
    comparison: Vec<Harmonic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    other_solutions: Option<Rest>,
}

/// Three different things, never merged, and those that cannot be told. All by key.
#[derive(Serialize)]
struct Answer<'a> {
    status: Status,
    problems: &'a [Problem],
    listed: Vec<&'a str>,
    agree_in_period: Vec<&'a str>,
    agree_in_period_and_epoch: Vec<&'a str>,
    undecided: Vec<&'a str>,
    objects: Vec<Entry<'a>>,
    /// Known objects of OTHER stars near the position. None if no position was given
    neighbours: Option<Vec<Entry<'a>>>,
}

#[derive(Serialize)]
struct Line<'a> {
    schema: &'static str,
    version: u32,
    r#type: &'static str,
    snapshot: &'a str,
    line: usize,
    id: Option<String>,
    error: Option<&'a str>,
    request: Option<&'a Asked>,
    sources: BTreeMap<&'static str, Answer<'a>>,
}

/// A minimum date: `toi=2026-12-24T11:00:00Z`.
pub fn parse_need(s: &str) -> Result<(&'static str, DateTime<Utc>), String> {
    let (source, time) = s.split_once('=').ok_or("expected SOURCE=UTC")?;
    let source = [PLANETS.id, TOI.id].into_iter().find(|x| *x == source).ok_or("the sources are planets, toi")?;
    Ok((source, time.parse().map_err(|_| format!("invalid date: {time:?}"))?))
}

/// Everything that the copies hold at one moment. A base without these tables is no failure: they are empty.
/// Not for a process that also writes the base at the same time: see `bulk::read`.
pub fn read(base: &Path) -> Result<Snapshot, String> {
    bulk::steady(base, |c| {
        // One transaction, so that rows and dates belong together.
        let t = c.unchecked_transaction().map_err(|e| e.to_string())?;
        let health: String = t.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if health != "ok" {
            return Err(format!("it is damaged: {health}"));
        }
        [&PLANETS, &TOI].into_iter().map(|table| read_table(&t, table)).collect()
    })
}

fn read_table(c: &Connection, table: &'static Table) -> Result<Held, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let time = |key: String| -> Result<Option<DateTime<Utc>>, String> {
        let v: Option<String> =
            c.query_row("SELECT value FROM meta WHERE key=?1", [&key], |r| r.get(0)).optional().map_err(sql)?;
        v.map(|v| v.parse().map_err(|_| format!("{key} is not a date: {v:?}"))).transpose()
    };
    let there: bool = c
        .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)", [table.table], |r| {
            r.get(0)
        })
        .map_err(sql)?;
    let mut objects: Vec<Object> = vec![];
    let mut place = HashMap::new();
    let mut rows = 0;
    let mut print = digest::Context::new(&digest::SHA256);
    if there {
        // In the order of the archive, so only the rows themselves and that order count for the fingerprint.
        let mut s = c.prepare(&format!("SELECT * FROM {} ORDER BY key, n", table.table)).map_err(sql)?;
        let columns = s.column_count();
        let mut all = s.query([]).map_err(sql)?;
        while let Some(r) = all.next().map_err(sql)? {
            rows += 1;
            for i in 1..columns {
                match r.get_ref(i).map_err(sql)? {
                    ValueRef::Null => print.update(b"n"),
                    ValueRef::Integer(x) => print.update(&[b"i".as_slice(), &x.to_le_bytes()].concat()),
                    ValueRef::Real(x) => print.update(&[b"r".as_slice(), &x.to_le_bytes()].concat()),
                    ValueRef::Text(x) | ValueRef::Blob(x) => {
                        print.update(&[b"t".as_slice(), &(x.len() as u64).to_le_bytes(), x].concat());
                    }
                }
            }
            let object = to_object(r, table).map_err(sql)?;
            match place.get(&object.key) {
                Some(&i) => {
                    let known: &mut Object = &mut objects[i];
                    known.tic = known.tic.or(object.tic);
                    // Those of the default solution describe the planet.
                    if object.solutions[0].preferred {
                        (known.pos, known.controversial) = (object.pos, object.controversial);
                        (known.transits, known.ttv) = (object.transits, object.ttv);
                    }
                    known.solutions.extend(object.solutions);
                }
                None => {
                    place.insert(object.key.clone(), objects.len());
                    objects.push(object);
                }
            }
        }
    }
    for o in &mut objects {
        o.solutions.sort_by(|a, b| b.rank().cmp(&a.rank()));
    }
    objects.sort_by(|a, b| a.pos.dec.total_cmp(&b.pos.dec).then_with(|| a.key.cmp(&b.key)));
    let mut by_tic: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, o) in objects.iter().enumerate() {
        if let Some(tic) = o.tic {
            by_tic.entry(tic).or_default().push(i);
        }
    }
    for v in by_tic.values_mut() {
        v.sort_by(|a, b| objects[*a].key.cmp(&objects[*b].key));
    }
    let mut other = None;
    if let Some(until) = time("exoplanets_until".into())?.filter(|_| table.id == PLANETS.id) {
        let mut s = c.prepare("SELECT key FROM local WHERE source='exoplanets'").map_err(sql)?;
        let names: Vec<String> =
            s.query_map([], |r| r.get(0)).and_then(|v| v.collect::<Result<_, _>>()).map_err(sql)?;
        other = Some((until, names.iter().filter(|n| !place.contains_key(*n)).count()));
    }
    let until = time(format!("{}_until", table.id))?;
    let fingerprint = format!("transits1-sha256:{}", bulk::hex(print.finish().as_ref()));
    Ok(Held { table, objects, by_tic, rows, fingerprint, until, other })
}

fn to_object(r: &rusqlite::Row, table: &Table) -> rusqlite::Result<Object> {
    let flag = |name: &str| Ok::<_, rusqlite::Error>(r.get::<_, Option<f64>>(name)?.map(|x| x != 0.0));
    let limit = |name: &str| Ok::<_, rusqlite::Error>(r.get::<_, Option<f64>>(name)?.unwrap_or(0.0) as i8);
    // The archive writes the lower errors as negative numbers. An error of zero is one that nobody gave.
    let errors = |up: &str, low: &str| -> rusqlite::Result<[Option<f64>; 2]> {
        let one = |name: &str| Ok(r.get::<_, Option<f64>>(name)?.map(f64::abs).filter(|x| *x > 0.0));
        let (up, low): (Option<f64>, Option<f64>) = (one(up)?, one(low).map_err(|e: rusqlite::Error| e)?);
        Ok([up.or(low), low.or(up)])
    };
    let epoch: Option<String> = r.get("epoch")?;
    // The documentation of the table of TOIs says BJD, without the scale.
    let system: Option<String> = if table.id == TOI.id { Some("BJD".into()) } else { r.get("epoch_system")? };
    let system = system.unwrap_or_default();
    let (reference, url) = r.get::<_, Option<String>>("reference")?.map_or((None, None), |x| read_link(&x));
    Ok(Object {
        key: r.get("key")?,
        tic: r.get::<_, Option<i64>>("tic")?.map(|x| x as u64),
        disposition: r.get("disposition")?,
        controversial: flag("controversial")?,
        transits: flag("transits")?,
        ttv: flag("ttv")?,
        pos: Position { ra: r.get("ra")?, dec: r.get("dec")? },
        solutions: vec![Solution {
            preferred: flag("preferred")? == Some(true),
            kind: r.get("solution")?,
            period: r.get("period")?,
            period_error: errors("period_up", "period_low")?,
            period_limit: limit("period_limit")?,
            time: epoch.as_deref().and_then(|e| ephemeris::time_from_text(e, &system)),
            epoch,
            epoch_system: system,
            epoch_error: errors("epoch_up", "epoch_low")?,
            epoch_limit: limit("epoch_limit")?,
            duration: r.get("duration")?,
            duration_error: errors("duration_up", "duration_low")?,
            duration_limit: limit("duration_limit")?,
            reference,
            url,
            published: r.get("published")?,
            updated: r.get("updated")?,
        }],
    })
}

/// `<a refstr=X href=https://... target=ref>Gajdo&scaron; et al. 2019</a>`: text and address.
fn read_link(s: &str) -> (Option<String>, Option<String>) {
    let Some((tag, text)) = s.trim().strip_prefix("<a ").and_then(|s| s.split_once('>')) else {
        return (Some(s.trim().into()), None);
    };
    let url = tag.split_whitespace().find_map(|w| w.strip_prefix("href=")).map(|u| u.trim_matches('"').to_string());
    (Some(unescape(text.trim_end().trim_end_matches("</a>").trim())), url)
}

/// The few entities that the archive uses. An unknown one stays as it is.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let name = &rest[1..end];
        let number = match name.strip_prefix('#') {
            Some(n) => n.strip_prefix('x').map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()),
            None => None,
        };
        let base = name.chars().next().unwrap_or(' ');
        let mark = match name.get(1..).unwrap_or_default() {
            "acute" => Some('\u{301}'),
            "grave" => Some('\u{300}'),
            "circ" => Some('\u{302}'),
            "tilde" => Some('\u{303}'),
            "uml" => Some('\u{308}'),
            "caron" => Some('\u{30c}'),
            "cedil" => Some('\u{327}'),
            _ => None,
        };
        match (name, number.and_then(char::from_u32), mark) {
            ("amp", ..) => out.push('&'),
            ("oslash", ..) => out.push('ø'),
            (_, Some(c), _) => out.push(c),
            // As a letter and its accent.
            (_, _, Some(mark)) => out.extend([base, mark]),
            _ => out += &rest[..=end],
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

impl Solution {
    /// The larger, the better to show: with a period and an epoch of the same paper, the default one, published, recent.
    fn rank(&self) -> (bool, bool, bool, &str, &str) {
        let usable = |x: Option<f64>, limit| x.is_some_and(|x| x > 0.0) && limit == 0;
        let whole = usable(self.period, self.period_limit) && usable(self.time.map(|_| 1.0), self.epoch_limit);
        let published = self.kind.as_deref() == Some("Published Confirmed");
        (
            whole,
            self.preferred,
            published,
            self.published.as_deref().unwrap_or_default(),
            self.reference.as_deref().unwrap_or_default(),
        )
    }

    fn signal(&self, t: &Thresholds) -> (Ephemeris, Vec<Note>) {
        signal(
            (self.period, self.period_error, self.period_limit),
            (self.epoch.is_some(), self.time, self.epoch_error, self.epoch_limit),
            t,
        )
    }
}

/// What can be compared, with the assumed errors where there are none, and what to know about it.
fn signal(
    (period, period_error, period_limit): (Option<f64>, [Option<f64>; 2], i8),
    (epoch, time, epoch_error, epoch_limit): (bool, Option<Time>, [Option<f64>; 2], i8),
    t: &Thresholds,
) -> (Ephemeris, Vec<Note>) {
    let mut notes = vec![];
    let mut out = Ephemeris::default();
    match period.filter(|p| *p > 0.0) {
        None => notes.push(Note::PeriodMissing),
        Some(_) if period_limit != 0 => notes.push(Note::PeriodIsALimit),
        Some(value) => {
            let [up, low] = period_error.map(|e| e.unwrap_or(t.assumed_period_error * value));
            if period_error[0].is_none() {
                notes.push(Note::PeriodErrorAssumed);
            }
            out.period = Some(Measure { value, up, low });
        }
    }
    match time {
        _ if !epoch => notes.push(Note::EpochMissing),
        None => notes.push(Note::EpochIsNotAJulianDate),
        Some(_) if epoch_limit != 0 => notes.push(Note::EpochIsALimit),
        Some(time) => {
            let [up, low] = epoch_error.map(|e| e.unwrap_or(t.assumed_epoch_error_days).hypot(time.doubt));
            if epoch_error[0].is_none() {
                notes.push(Note::EpochErrorAssumed);
            }
            if time.shift != 0.0 || time.doubt != 0.0 {
                notes.push(Note::EpochSystemNotExact);
            }
            out.epoch = Some(Measure { value: time.btjd, up, low });
        }
    }
    (out, notes)
}

fn epoch<T>(value: T, system: String, time: Option<Time>, error: [Option<f64>; 2], limit: i8) -> Epoch<T> {
    Epoch {
        value,
        system: if system.is_empty() { "not given".into() } else { system },
        bjd_tdb: time.map(|t| BTJD_ZERO + t.btjd),
        btjd: time.map(|t| t.btjd),
        shift_days: time.map(|t| t.shift),
        system_error_days: time.map(|t| t.doubt),
        error_up_days: error[0],
        error_low_days: error[1],
        limit,
    }
}

fn disposition<'a>(table: &Table, code: Option<&'a str>) -> Disposition<'a> {
    if table.id == PLANETS.id {
        return Disposition { code: Some("CONFIRMED"), meaning: "confirmed planet" };
    }
    let meaning = match code {
        Some("PC") => "planetary candidate",
        Some("CP") => "confirmed planet",
        Some("KP") => "known planet",
        Some("APC") => "ambiguous planetary candidate",
        Some("FP") => "false positive",
        Some("FA") => "false alarm",
        None => "none given",
        Some(_) => "unknown code",
    };
    Disposition { code, meaning }
}

impl Held {
    fn state(&self, required: Option<DateTime<Utc>>, now: DateTime<Utc>) -> State {
        let limit = local::fresh_for(self.table.id);
        let mut problems = vec![];
        if let Some(until) = self.until.filter(|_| !self.objects.is_empty()) {
            if until > now + TimeDelta::hours(1) {
                problems.push(Problem::CutoffInTheFuture);
            }
            if now - until > limit {
                problems.push(Problem::Stale);
            }
            if self.other.is_some_and(|o| o.0 > until) {
                problems.push(Problem::OutOfStep);
            }
            if required.is_some_and(|r| until < r) {
                problems.push(Problem::BeforeRequiredCutoff);
            }
        } else {
            problems.push(Problem::NoCopy);
        }
        State {
            status_if_not_listed: problems.first().map_or(Status::Absent, |p| p.status()),
            problems,
            until: self.until,
            newest_row: self.objects.iter().flat_map(|o| &o.solutions).filter_map(|s| s.updated.clone()).max(),
            required_until: required,
            stale_after_hours: limit.num_hours(),
            rows: self.rows,
            objects: self.objects.len(),
            objects_without_tic: self.objects.iter().filter(|o| o.tic.is_none()).count(),
            local_match_exoplanets: self
                .other
                .map(|(until, planets_missing_here)| Other { until, planets_missing_here }),
            fingerprint: self.fingerprint.clone(),
        }
    }

    fn entry<'a>(&'a self, o: &'a Object, asked: &Asked, t: &Thresholds) -> Entry<'a> {
        let s = &o.solutions[0];
        let (known, notes) = s.signal(t);
        let rest = o.solutions[1..].iter().fold(Rest::default(), |mut rest, s| {
            let v = ephemeris::compare(&asked.signal, &s.signal(t).0, t);
            rest.count += 1;
            rest.agree_in_period += usize::from(v.iter().any(Harmonic::period_agrees));
            rest.agree_in_period_and_epoch += usize::from(v.iter().any(Harmonic::both_agree));
            rest
        });
        let toi = self.table.id == TOI.id;
        Entry {
            source: self.table.id,
            key: &o.key,
            name: if toi { format!("TOI-{}", o.key) } else { o.key.clone() },
            tic: o.tic,
            disposition: disposition(self.table, o.disposition.as_deref()),
            controversial: o.controversial,
            transits: o.transits,
            timing_variations: o.ttv,
            position: o.pos,
            separation_arcsec: asked.position.map(|p| p.separation(&o.pos)),
            solution: s.kind.as_deref(),
            default_solution: (!toi).then_some(s.preferred),
            reference: if toi { Some("TOI table of the NASA Exoplanet Archive") } else { s.reference.as_deref() },
            reference_url: s.url.as_deref(),
            published: s.published.as_deref(),
            updated: s.updated.as_deref(),
            period: s.period.map(|days| Period {
                days,
                error_up_days: s.period_error[0],
                error_low_days: s.period_error[1],
                limit: s.period_limit,
            }),
            epoch: s.epoch.as_deref().map(|e| epoch(e, s.epoch_system.clone(), s.time, s.epoch_error, s.epoch_limit)),
            duration: s.duration.map(|hours| Duration {
                hours,
                error_up_hours: s.duration_error[0],
                error_low_hours: s.duration_error[1],
                limit: s.duration_limit,
                difference_hours: asked.duration.as_ref().filter(|_| s.duration_limit == 0).map(|d| d.hours - hours),
            }),
            notes,
            comparison: ephemeris::compare(&asked.signal, &known, t),
            other_solutions: (!toi).then_some(rest),
        }
    }

    fn answer<'a>(&'a self, state: &'a State, asked: &Asked, t: &Thresholds) -> Answer<'a> {
        let mine = self.by_tic.get(&asked.tic).map(Vec::as_slice).unwrap_or_default();
        let objects: Vec<_> = mine.iter().map(|i| self.entry(&self.objects[*i], asked, t)).collect();
        let keys = |f: &dyn Fn(&[Harmonic]) -> bool| -> Vec<&str> {
            objects.iter().filter(|o| f(&o.comparison)).map(|o| o.key).collect()
        };
        let both = |v: &[Harmonic]| v.iter().any(Harmonic::both_agree);
        Answer {
            status: if objects.is_empty() { state.status_if_not_listed } else { Status::Listed },
            problems: &state.problems,
            listed: keys(&|_| true),
            agree_in_period: keys(&|v| v.iter().any(Harmonic::period_agrees)),
            agree_in_period_and_epoch: keys(&both),
            undecided: keys(&|v| !both(v) && v.iter().any(Harmonic::possible)),
            neighbours: asked.position.zip(asked.radius_arcsec).map(|(p, r)| self.neighbours(p, r, asked, t)),
            objects,
        }
    }

    /// Those of any other TIC within the radius, the nearest first.
    fn neighbours<'a>(&'a self, p: Position, radius: f64, asked: &Asked, t: &Thresholds) -> Vec<Entry<'a>> {
        // Two objects are never closer than their declinations.
        let band = radius / 3600.0 + 1e-9;
        let first = self.objects.partition_point(|o| o.pos.dec < p.dec - band);
        let mut v: Vec<_> = self.objects[first..]
            .iter()
            .take_while(|o| o.pos.dec <= p.dec + band)
            .filter(|o| o.tic != Some(asked.tic) && p.separation(&o.pos) <= radius)
            .collect();
        v.sort_by(|a, b| p.separation(&a.pos).total_cmp(&p.separation(&b.pos)).then_with(|| a.key.cmp(&b.key)));
        v.into_iter().map(|o| self.entry(o, asked, t)).collect()
    }
}

/// The id, even if the rest is wrong, and what was asked.
fn understand(line: &[u8], t: &Thresholds) -> (Option<String>, Result<Asked, String>) {
    match serde_json::from_slice::<Request>(line) {
        Ok(q) => (Some(q.id.clone()), check(q, t)),
        Err(e) => {
            let v: Option<serde_json::Value> = serde_json::from_slice(line).ok();
            (v.and_then(|v| Some(v.get("id")?.as_str()?.to_string())), Err(e.to_string()))
        }
    }
}

fn check(q: Request, t: &Thresholds) -> Result<Asked, String> {
    // JSON has no NaN, and a number too large is refused when reading it.
    let within = |name: &str, x: Option<f64>, least: f64, most: f64| match x {
        Some(x) if !(least..=most).contains(&x) => Err(format!("{name} must be between {least} and {most}")),
        _ => Ok(()),
    };
    if !(1..=99_999_999_999).contains(&q.tic) {
        return Err("tic must be a TIC number".into());
    }
    within("period_days", q.period_days, 0.01, 100_000.0)?;
    within("duration_hours", q.duration_hours, 0.01, 1_000.0)?;
    if q.period_days.zip(q.duration_hours).is_some_and(|(p, d)| d / 24.0 >= p) {
        return Err("the transit lasts longer than the period".into());
    }
    for (name, error, of, value, most) in [
        ("period_error_days", q.period_error_days, "period_days", q.period_days, q.period_days.unwrap_or(1.0)),
        ("epoch_error_days", q.epoch_error_days, "epoch", q.epoch, 1_000.0),
        ("duration_error_hours", q.duration_error_hours, "duration_hours", q.duration_hours, 1_000.0),
    ] {
        if error.is_some() && value.is_none() {
            return Err(format!("{name} without {of}"));
        }
        within(name, error, 1e-12, most)?;
    }
    let time = match (q.epoch, q.epoch_system.as_deref()) {
        (None, None) => None,
        (None, Some(_)) => return Err("epoch_system without epoch".into()),
        (Some(_), None) => {
            return Err(format!("an epoch needs its epoch_system, one of {}: it is never guessed", SYSTEMS.join(", ")));
        }
        (Some(value), Some(system)) => {
            if !SYSTEMS.contains(&system) {
                return Err(format!("epoch_system must be one of {}", SYSTEMS.join(", ")));
            }
            let time = ephemeris::time(value.trunc(), value.fract(), system);
            Some(time.ok_or(format!("{value} is not a possible {system}: is it in another system?"))?)
        }
    };
    let position = match (q.ra, q.dec) {
        (None, None) if q.radius_arcsec.is_some() => return Err("radius_arcsec without ra and dec".into()),
        (None, None) => None,
        (Some(ra), Some(dec)) => Some(Position::new(ra, dec)?),
        _ => return Err("ra and dec go together".into()),
    };
    let radius = q.radius_arcsec.unwrap_or(RADIUS);
    if !(radius > 0.0 && radius <= MAX_RADIUS) {
        return Err(format!("the radius must be over 0 and up to {MAX_RADIUS} arcseconds"));
    }
    let (period_error, epoch_error) = ([q.period_error_days; 2], [q.epoch_error_days; 2]);
    let (signal, notes) = signal((q.period_days, period_error, 0), (q.epoch.is_some(), time, epoch_error, 0), t);
    let days = |days| Period { days, error_up_days: period_error[0], error_low_days: period_error[1], limit: 0 };
    Ok(Asked {
        tic: q.tic,
        period: q.period_days.map(days),
        epoch: q.epoch.map(|e| epoch(e, q.epoch_system.unwrap_or_default(), time, epoch_error, 0)),
        duration: q.duration_hours.map(|hours| Duration {
            hours,
            error_up_hours: q.duration_error_hours,
            error_low_hours: q.duration_error_hours,
            limit: 0,
            difference_hours: None,
        }),
        position,
        radius_arcsec: position.map(|_| radius),
        notes,
        signal,
    })
}

/// One header line, and then one line for each line read, in the same order.
pub fn run(
    snapshot: &Snapshot,
    need: &[(&'static str, DateTime<Utc>)],
    thresholds: &Thresholds,
    now: DateTime<Utc>,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), String> {
    let mut write = |v: serde_json::Result<String>| {
        let v = v.map_err(|e| e.to_string())?;
        writeln!(output, "{v}").map_err(|e| format!("writing the answers: {e}"))
    };
    let states: BTreeMap<_, _> = snapshot
        .iter()
        .map(|held| {
            let id = held.table.id;
            (id, held.state(need.iter().filter(|n| n.0 == id).map(|n| n.1).max(), now))
        })
        .collect();
    let linked = Linked { thresholds, sources: &states };
    let id = digest::digest(&digest::SHA256, &serde_json::to_vec(&linked).map_err(|e| e.to_string())?);
    let id = bulk::hex(&id.as_ref()[..8]);
    write(serde_json::to_string(&Header {
        schema: SCHEMA,
        version: VERSION,
        r#type: "header",
        snapshot: &id,
        astrocrab: env!("CARGO_PKG_VERSION"),
        utc: now,
        scope: SCOPE,
        linked,
    }))?;
    let mut text = vec![];
    for line in 1.. {
        text.clear();
        if input.read_until(b'\n', &mut text).map_err(|e| format!("reading line {line}: {e}"))? == 0 {
            break;
        }
        let (request, asked) = understand(&text, thresholds);
        let sources = snapshot.iter().map(|held| {
            let state = &states[held.table.id];
            let answer = match &asked {
                Ok(asked) => held.answer(state, asked, thresholds),
                Err(_) => Answer {
                    status: Status::Error,
                    problems: &[Problem::BadRequest],
                    listed: vec![],
                    agree_in_period: vec![],
                    agree_in_period_and_epoch: vec![],
                    undecided: vec![],
                    objects: vec![],
                    neighbours: None,
                },
            };
            (held.table.id, answer)
        });
        write(serde_json::to_string(&Line {
            schema: SCHEMA,
            version: VERSION,
            r#type: "result",
            snapshot: &id,
            line,
            id: request,
            error: asked.as_ref().err().map(String::as_str),
            sources: sources.collect(),
            request: asked.as_ref().ok(),
        }))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references() {
        let (text, url) = read_link(
            "<a refstr=GAJDO_SCARON__ET_AL__2019 href=https://ui.adsabs.harvard.edu/abs/2019RAA....19...41G/abstract target=ref>Gajdo&scaron; et al. 2019</a>",
        );
        assert_eq!(text.as_deref(), Some("Gajdos\u{30c} et al. 2019"));
        assert_eq!(url.as_deref(), Some("https://ui.adsabs.harvard.edu/abs/2019RAA....19...41G/abstract"));
        assert_eq!(unescape("A &amp; B &#x10D;&#39; &what; & c"), "A & B č' &what; & c");
        assert_eq!(read_link("Smith 2020"), (Some("Smith 2020".into()), None));
    }
}
