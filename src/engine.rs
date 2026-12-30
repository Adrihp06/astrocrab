//! Asks every source and turns each answer into an honest status.
use crate::geo::{Observatory, Position, decimal_year, julian_date};
use crate::host::{Galaxy, Shape};
use crate::model::*;
use crate::net::{Answer, Failing, Net, check_status, host_of};
use crate::sources::{Protocol, Source};
use crate::store::{self, Health};
use crate::trace::{self, Attempt, Problem};
use crate::{local, past, skybot, votable};
use chrono::{DateTime, TimeDelta, Timelike, Utc};
use reqwest::{StatusCode, Url};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;
use tokio::task::JoinSet;

pub const MAX_BYTES: usize = 8_000_000;
pub const COVERAGE: &str = "https://alasky.cds.unistra.fr/MocServer/query";

type Renewed = (Instant, Result<(), Error>);

pub struct Engine {
    pub net: Net,
    pub db: Mutex<Connection>,
    /// Checks ask failing servers every time; lookups leave them alone for a while.
    pub insist: bool,
    /// Nothing at all could be reached: the fault is ours, so it is not held against any source.
    pub offline: AtomicBool,
    /// Copies already brought up to date in this run, when, and how it went
    renewed: tokio::sync::Mutex<HashMap<String, Renewed>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Question {
    pub pos: Position,
    pub error: f64,
    pub date: DateTime<Utc>,
    pub observatory: Observatory,
}

/// Where a typical galaxy fades into the sky, in half-light radii.
const HALF_LIGHT_TO_EDGE: f64 = 2.5;

fn bad(m: impl Into<String>) -> Error {
    Error::Contract(m.into())
}

/// What to ask a source. `classes` narrows large areas down, where the source can.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub pos: Position,
    pub radius: f64,
    pub date: DateTime<Utc>,
    pub observatory: Observatory,
    pub kinds: &'a [Kind],
}

/// The only door out for a position: numbers formatted here and nothing else.
pub fn address(f: &Source, base: &str, a: Ask) -> Result<Url, Error> {
    let mut u = Url::parse(base).map_err(|e| bad(e.to_string()))?;
    let (ra, dec) = (format!("{:.7}", a.pos.ra), format!("{:.7}", a.pos.dec));
    match f.protocol {
        Protocol::Tap => {
            let c = f.columns.as_ref().ok_or_else(|| bad("no columns"))?;
            let cone = |r: f64| {
                format!(
                    "1=CONTAINS(POINT('{m}',{},{}),CIRCLE('{m}',{ra},{dec},{:.7}))",
                    c.ra,
                    c.dec,
                    r / 3600.0,
                    m = f.frame
                )
            };
            let mut filter = match (f.fast_star_radius, &c.pmra, &c.pmdec) {
                (Some(r), Some(x), Some(y)) if r > a.radius => {
                    format!("{} AND ({} OR {x}>800 OR {x}<-800 OR {y}>800 OR {y}<-800)", cone(r), cone(a.radius))
                }
                _ => cone(a.radius),
            };
            if let (false, Some(class)) = (a.kinds.is_empty(), &c.class) {
                let wanted: Vec<String> = f
                    .classes
                    .iter()
                    .filter(|(k, _)| a.kinds.iter().any(|x| x.accepts(**k)))
                    .flat_map(|(_, v)| v)
                    .map(|v| format!("'{}'", v.replace('\'', "''")))
                    .collect();
                filter = format!("{filter} AND {class} IN ({})", wanted.join(","));
            }
            // TOP n+1: more than n rows means some are missing, even if the server does not say so.
            let q = format!(
                "SELECT TOP {} {} FROM {} WHERE {filter}",
                f.max_rows + 1,
                wanted_columns(f).join(","),
                f.table
            );
            u.query_pairs_mut().extend_pairs([
                ("REQUEST", "doQuery"),
                ("LANG", "ADQL"),
                ("FORMAT", &f.format),
                ("QUERY", &q),
            ]);
        }
        Protocol::Vizier => {
            u = shared_address(&[f], base, a.pos, a.radius)?;
            u.query_pairs_mut().extend_pairs(&f.constraints);
        }
        Protocol::Cone => return crate::sweep::cone_address(base, a.pos, a.radius),
        Protocol::Skybot => {
            u.query_pairs_mut().extend_pairs([
                ("-ep", format!("{:.6}", julian_date(a.date)).as_str()),
                ("-ra", &ra),
                ("-dec", &dec),
                ("-rd", &format!("{:.6}", a.radius.max(skybot::LEAST_CIRCLE) / 3600.0)),
                ("-mime", "text"),
                ("-output", "basic"),
                ("-observer", a.observatory.code()),
            ]);
        }
        Protocol::Jpl => return skybot::jpl::address(base, a),
        Protocol::Tns | Protocol::Exoplanets => {}
    }
    Ok(u)
}

/// One question for several VizieR catalogues.
pub fn shared_address(all: &[&Source], base: &str, pos: Position, radius: f64) -> Result<Url, Error> {
    let mut u = Url::parse(base).map_err(|e| bad(e.to_string()))?;
    let tables: Vec<&str> = all.iter().map(|f| f.table.as_str()).collect();
    let mut columns: Vec<String> = vec![];
    for c in all.iter().flat_map(|f| wanted_columns(f)) {
        if !columns.contains(&c) {
            columns.push(c);
        }
    }
    let rows = all.iter().map(|f| f.max_rows).max().unwrap_or(0) + 1;
    u.query_pairs_mut().extend_pairs([
        ("-source", tables.join(",").as_str()),
        ("-c", &vizier_position(pos)),
        ("-c.rs", &format!("{radius:.3}")),
        ("-out.max", &rows.to_string()),
        ("-out", &columns.join(",")),
    ]);
    Ok(u)
}

/// What a shared answer says about one source, asked with its own `radius` within a wider one. `None` if
/// anything looks odd: then the source is asked on its own, which is what decides.
pub fn share(
    f: &Source,
    tables: &[(String, votable::Table)],
    pos: Position,
    asked: f64,
    radius: f64,
) -> Option<Vec<Row>> {
    let mut mine = tables.iter().filter(|(n, _)| *n == f.table);
    let (Some((_, t)), None) = (mine.next(), mine.next()) else { return None };
    let mut rows = interpret(f, t).ok()?;
    inside(&rows, pos, asked).ok()?;
    rows.retain(|r| pos.separation(&r.pos) <= radius);
    Some(rows)
}

/// Always with decimals and sign: VizieR rejects "150 +40".
pub fn vizier_position(p: Position) -> String {
    format!("{:.7} {:+.7}", p.ra, p.dec)
}

fn wanted_columns(f: &Source) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    if let Some(c) = &f.columns {
        let all = [Some(&c.name), Some(&c.ra), Some(&c.dec)].into_iter().chain(c.error.iter().map(Some)).chain([
            c.class.as_ref(),
            c.pmra.as_ref(),
            c.pmdec.as_ref(),
            c.epoch.as_ref(),
            c.redshift.as_ref(),
        ]);
        let all = all.chain(c.magnitude.iter().map(|m| Some(&m.column)));
        let all = all.chain(c.shape.names().chain(c.parallax.iter().chain(&c.pm_error).flatten()).map(Some));
        for n in all.flatten() {
            if !v.contains(n) {
                v.push(n.clone());
            }
        }
    }
    v
}

/// Empty and NaN cells are missing values; any other text must be a number.
pub fn number(cell: &str, column: &str) -> Result<Option<f64>, Error> {
    match cell {
        "" | "NaN" => Ok(None),
        s => match s.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(Some(v)),
            _ => Err(bad(format!("{column} is not a number: {:?}", clean(s)))),
        },
    }
}

/// Turns the table into rows. Columns and units are checked even when it comes empty.
pub fn interpret(f: &Source, t: &votable::Table) -> Result<Vec<Row>, Error> {
    interpret_rows(f, t, |_| {})
}

/// Associate each accepted, normalised row with its original table row.
/// In particular, a class excluded by the source must not shift later data.
pub(crate) fn interpret_rows(f: &Source, t: &votable::Table, mut accept: impl FnMut(usize)) -> Result<Vec<Row>, Error> {
    let c = f.columns.as_ref().ok_or_else(|| bad("no columns"))?;
    let (name, ra, dec) = (t.column(&c.name)?, t.column(&c.ra)?, t.column(&c.dec)?);
    let unit = |i: usize| t.columns[i].unit.as_str();
    let wrong = |i: usize| bad(format!("unexpected unit {:?} in {}", unit(i), t.columns[i].name));
    let errors: Vec<(usize, f64)> = c
        .error
        .iter()
        .map(|n| {
            let i = t.column(n)?;
            match unit(i) {
                "arcsec" => Ok((i, 1.0)),
                "mas" => Ok((i, 1e-3)),
                "deg" => Ok((i, 3600.0)),
                _ => Err(wrong(i)),
            }
        })
        .collect::<Result<_, _>>()?;
    let optional = |n: &Option<String>, units: &[&str]| -> Result<Option<usize>, Error> {
        let Some(n) = n else { return Ok(None) };
        let i = t.column(n)?;
        if units.is_empty() || units.contains(&unit(i)) { Ok(Some(i)) } else { Err(wrong(i)) }
    };
    // The cone standard fixes degrees, and some services leave the unit out.
    let degrees = |i: usize| unit(i) == "deg" || (f.protocol == Protocol::Cone && unit(i).is_empty());
    if let Some(i) = [ra, dec].into_iter().find(|i| !degrees(*i)) {
        return Err(wrong(i));
    }
    let motion = ["mas/yr", "mas.yr**-1", "mas.yr-1"];
    let (class, pmra, pmdec) = (optional(&c.class, &[])?, optional(&c.pmra, &motion)?, optional(&c.pmdec, &motion)?);
    let (epoch, redshift) = (optional(&c.epoch, &["yr"])?, optional(&c.redshift, &[""])?);
    // The brightness is an extra: an answer that does not have the column (a copy kept before it was asked for) or that
    // gives it in a unit that is not a magnitude is read all the same, with no magnitude.
    let magnitude = c.magnitude.as_ref().and_then(|m| {
        let i = t.column(&m.column).ok()?;
        ["mag", ""].contains(&unit(i)).then(|| (i, m.band.clone()))
    });
    let pair = |v: &Option<[String; 2]>, units: &[&str]| -> Result<Option<(usize, usize)>, Error> {
        let Some([a, b]) = v else { return Ok(None) };
        let (a, b) = (t.column(a)?, t.column(b)?);
        match [a, b].into_iter().find(|i| !units.contains(&unit(*i))) {
            Some(i) => Err(wrong(i)),
            None => Ok(Some((a, b))),
        }
    };
    let (parallax, pm_error) = (pair(&c.parallax, &["mas"])?, pair(&c.pm_error, &motion)?);
    let s = &c.shape;
    let diameter = optional(&s.diameter, &["arcmin"])?;
    let log_diameter = optional(&s.log_diameter, &["log(0.1arcmin)"])?;
    let half_light = optional(&s.half_light_radius, &["arcsec", ""])?;
    let (ratio, log_ratio) = (optional(&s.axis_ratio, &[""])?, optional(&s.log_axis_ratio, &[""])?);
    let angle = optional(&s.angle, &["deg"])?;
    let ellipticity = match &s.ellipticity {
        Some([a, b]) => Some((t.column(a)?, t.column(b)?)),
        None => None,
    };
    if t.rows.len() > f.max_rows as usize {
        return Err(Error::Truncated(format!("more than {} rows", f.max_rows)));
    }
    let mut out = vec![];
    for (index, r) in t.rows.iter().enumerate() {
        let value = |i: usize| number(&r[i], &t.columns[i].name);
        let maybe = |i: Option<usize>| i.map(value).transpose().map(Option::flatten);
        let k = class.map(|i| r[i].clone()).filter(|s| !s.is_empty());
        let (Some(a), Some(d)) = (value(ra)?, value(dec)?) else {
            return Err(bad("row without a position"));
        };
        let mut error: Option<f64> = None;
        for (i, factor) in &errors {
            if let Some(e) = value(*i)? {
                if e < 0.0 {
                    return Err(bad("negative position error"));
                }
                error = Some(error.unwrap_or(0.0).max(e * factor));
            }
        }
        let (mut kind, mut reliable) = f.classify(k.as_deref());
        let both = |p: Option<(usize, usize)>| -> Result<Option<(f64, f64)>, Error> {
            Ok(match p {
                Some((a, b)) => value(a)?.zip(value(b)?),
                None => None,
            })
        };
        let pm = maybe(pmra)?.zip(maybe(pmdec)?);
        let mut class = k.as_deref().map(clean);
        if let (Some((plx, e)), Some((x, y)), Some((ex, ey))) = (both(parallax)?, pm, both(pm_error)?)
            && kind == Kind::Unknown
            && plx > STAR_SIGMA * e
            && (x / ex).hypot(y / ey) > STAR_SIGMA
        {
            (kind, reliable, class) = (Kind::Star, f.reliable, Some("star, by its parallax and motion".into()));
        }
        let radius = maybe(diameter)?
            .map(|d| d * 30.0)
            .or(maybe(log_diameter)?.map(|l| 10f64.powf(l) * 3.0))
            .or(maybe(half_light)?.map(|r| r * HALF_LIGHT_TO_EDGE))
            .filter(|r| *r > 0.0);
        let published_ratio =
            maybe(ratio)?.or(maybe(log_ratio)?.map(|l| 10f64.powf(-l))).filter(|q| *q > 0.0 && *q <= 1.0);
        let published_angle = maybe(angle)?;
        let outline = maybe(diameter)?
            .or(maybe(log_diameter)?.map(|l| 10f64.powf(l) * 0.1))
            .filter(|d| *d > 0.0)
            .map(|d| Outline { diameter_arcmin: Some(d), axis_ratio: published_ratio, angle: published_angle });
        let mut axes = maybe(ratio)?.or(maybe(log_ratio)?.map(|l| 10f64.powf(-l))).unwrap_or(1.0);
        let mut towards = published_angle;
        if let Some((e1, e2)) = ellipticity
            && let (Some(x), Some(y)) = (value(e1)?, value(e2)?)
        {
            let e = x.hypot(y).min(0.99);
            axes = (1.0 - e) / (1.0 + e);
            towards = Some(y.atan2(x).to_degrees() / 2.0);
        }
        if matches!(kind, Kind::Unknown | Kind::Other | Kind::Star | Kind::Variable) && is_supernova_name(&r[name]) {
            (kind, reliable) = (Kind::Supernova, f.reliable);
        }
        // PGC lists every alias in one cell, separated by runs of spaces.
        let label = if log_diameter.is_some() { r[name].split("  ").next().unwrap_or("") } else { &r[name] };
        let row = Row {
            error,
            kind,
            reliable,
            pm,
            epoch: maybe(epoch)?.or(f.epoch),
            shape: radius.map(|radius_arcsec| Shape { radius_arcsec, axis_ratio: axes, angle: towards }),
            redshift: maybe(redshift)?.filter(|z| *z > 0.0),
            outline,
            magnitude: match &magnitude {
                Some((i, band)) => maybe(Some(*i))?.map(|value| Magnitude { value, band: band.clone() }),
                None => None,
            },
            class,
            ..Row::new(
                if label.is_empty() { "(unnamed)".into() } else { clean(label) },
                Position::new(a, d).map_err(bad)?,
            )
        };
        // Dropped last: even a row we do not want must be well formed.
        if !k.is_some_and(|k| f.ignore.contains(&k)) {
            accept(index);
            out.push(row);
        }
    }
    Ok(out)
}

/// Parallax and motion this many times their errors: near enough to be a star of our Galaxy.
const STAR_SIGMA: f64 = 5.0;

/// Supernovae have names that nothing else has, whatever type the catalogue gives them.
fn is_supernova_name(name: &str) -> bool {
    let year = name.strip_prefix("SN").map(str::trim_start).unwrap_or("").as_bytes();
    year.len() > 4 && year[..4].iter().all(u8::is_ascii_digit) && year[4].is_ascii_alphabetic()
}

/// Every row must lie where we asked. Catches RA in hours or swapped columns.
pub fn inside(rows: &[Row], p: Position, radius: f64) -> Result<(), Error> {
    match rows.iter().map(|f| p.separation(&f.pos)).find(|s| *s > radius * 1.05 + 2.0) {
        Some(s) => Err(bad(format!("it returns an object {s:.0}\" away after asking for {radius:.0}\""))),
        None => Ok(()),
    }
}

/// What to say when two addresses fail. A broken contract says more than an outage; of two outages, both count:
/// a server that is gone for good must not hide behind another one that is only slow.
fn both(before: Option<Error>, now: Error) -> Error {
    match (before, now) {
        (Some(Error::Outage(a)), Error::Outage(b)) if a.contains(&b) => Error::Outage(a),
        (Some(Error::Outage(a)), Error::Outage(b)) => Error::Outage(format!("{a}; {b}")),
        (Some(e @ Error::Contract(_)), _) => e,
        (_, e) => e,
    }
}

/// Three figures are more than enough.
fn round_chance(p: f64) -> f64 {
    format!("{p:.2e}").parse().unwrap_or(p)
}

/// Repeats within one source (several observations of one object): the closest stays, and one
/// without a class gives way to one that has it.
fn without_repeats(mut v: Vec<Match>) -> Vec<Match> {
    let nearest = |a: &Match, b: &Match| a.separation_arcsec.total_cmp(&b.separation_arcsec);
    v.sort_by(|a, b| (a.kind == Kind::Unknown).cmp(&(b.kind == Kind::Unknown)).then(nearest(a, b)));
    let mut q: Vec<Match> = vec![];
    for c in v {
        let same = |x: &Match| x.kind == c.kind || c.kind == Kind::Unknown;
        if !q.iter().any(|x| same(x) && x.position.separation(&c.position) < 0.5) {
            q.push(c);
        }
    }
    q.sort_by(nearest);
    q
}

fn minimum_radius(f: &Source, q: Question) -> f64 {
    SIGMA_MARGINAL * q.error.hypot(f.error_floor) + 1.0
}

/// Sources per shared request. With more, one slow catalogue holds too many back.
const SHARED: usize = 4;
const SHARED_SECONDS: u64 = 30;

/// A backup starts at once if the main source fails, or when it takes longer than this.
const PATIENCE: Duration = Duration::from_secs(20);
/// A long run looks for a newer copy now and then.
const RENEW: Duration = Duration::from_secs(600);
/// Between one partial result and the next.
const PAUSE: Duration = Duration::from_secs(5);

/// Which catalogues cover each position, and what went wrong if that could not be known for all.
#[derive(Default)]
pub struct Coverage {
    maps: Vec<HashMap<String, bool>>,
    problem: Option<String>,
}

impl Coverage {
    /// Adds to a report about question `i` what is known of the coverage. Only an empty reply changes status. It never
    /// skips a question or hides a failure.
    pub fn qualify(&self, f: &Source, i: usize, r: &mut Report) {
        let Some(moc) = &f.moc else { return };
        if let Some(inside) = self.maps.get(i).and_then(|m| m.get(moc)) {
            r.coverage_known = true;
            r.inside_footprint = Some(*inside);
            if r.status == Status::Empty && !inside {
                r.status = Status::NotCovered;
            }
        } else if let (Status::Empty, None, Some(why)) = (r.status, &r.detail, &self.problem) {
            r.detail = Some(format!("no way to know whether it covers this point: {why}"));
        }
    }
}

/// What a source says about each question of a field. `None`: ask that one on its own.
type Answers = Vec<Option<Result<Vec<Row>, Error>>>;

/// The part of a field that belongs to one question.
fn portion(f: &Source, rows: &[Row], q: Question) -> Vec<Row> {
    let radius = f.radius.max(minimum_radius(f, q));
    let fast = f.fast_star_radius.unwrap_or(0.0);
    let near = |r: &&Row| {
        let s = q.pos.separation(&r.pos);
        s <= radius || (s <= fast && r.pm.is_some_and(|(x, y)| x.abs() > 800.0 || y.abs() > 800.0))
    };
    rows.iter().filter(near).cloned().collect()
}

/// Circle around several positions, in arcseconds. Not the smallest one, but close.
pub(crate) fn around(all: &[Question]) -> (Position, f64) {
    let first = all[0].pos;
    // On the plane that touches the first one, so neither the poles nor 0h matter.
    let flat: Vec<(f64, f64)> = all
        .iter()
        .map(|q| {
            let (s, a) = (first.separation(&q.pos) * 1000.0, first.direction(&q.pos).to_radians());
            (s * a.sin(), s * a.cos())
        })
        .collect();
    let middle = |v: Vec<f64>| {
        (v.iter().copied().fold(f64::INFINITY, f64::min) + v.iter().copied().fold(f64::NEG_INFINITY, f64::max)) / 2.0
    };
    let centre =
        first.moved(middle(flat.iter().map(|p| p.0).collect()), middle(flat.iter().map(|p| p.1).collect()), 1.0);
    (centre, all.iter().map(|q| centre.separation(&q.pos)).fold(0.0, f64::max))
}

/// Largest distance between a position and the first one of its field, in arcseconds.
const FIELD_RADIUS: f64 = 480.0;

/// Groups positions that can share their requests: close together, same date and same observatory.
pub fn fields<T>(all: Vec<(T, Question)>) -> Vec<Vec<(T, Question)>> {
    let mut out: Vec<Vec<(T, Question)>> = vec![];
    for (name, q) in all {
        let same = |g: &&mut Vec<(T, Question)>| {
            let first = g[0].1;
            first.date == q.date && first.observatory == q.observatory && first.pos.separation(&q.pos) <= FIELD_RADIUS
        };
        match out.iter_mut().find(same) {
            Some(g) => g.push((name, q)),
            None => out.push(vec![(name, q)]),
        }
    }
    out
}

/// Splits the sources into those that can share a request, in groups, and the rest, alone.
pub(crate) fn groups(sources: &[Source]) -> Vec<Vec<(usize, Source)>> {
    let numbered = sources.iter().cloned().enumerate().filter(|(_, f)| f.backup_of.is_none());
    let (sharing, alone): (Vec<_>, Vec<_>) = numbered.partition(|(_, f)| f.shares());
    let mut out: Vec<Vec<(usize, Source)>> = alone.into_iter().map(|x| vec![x]).collect();
    let mut open: Vec<Vec<(usize, Source)>> = vec![];
    for x in sharing {
        match open.iter_mut().find(|g| g.len() < SHARED && g[0].1.urls == x.1.urls) {
            Some(g) => g.push(x),
            None => open.push(vec![x]),
        }
    }
    out.append(&mut open);
    out
}

impl Engine {
    pub fn new(insist: bool) -> Result<Self, String> {
        Self::with(store::open()?, insist)
    }

    /// With a base of its own.
    pub fn with(db: Connection, insist: bool) -> Result<Self, String> {
        let (offline, renewed) = (AtomicBool::new(false), Default::default());
        Ok(Self { net: Net::new()?, db: Mutex::new(db), insist, offline, renewed })
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        f(&self.db.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Servers that were failing in earlier runs, so each lookup does not wait for them again.
    pub fn recall_down(&self) {
        let v = self.with_db(|d| -> rusqlite::Result<Vec<(String, String)>> {
            d.prepare("SELECT substr(key,6),value FROM meta WHERE key LIKE 'down:%'")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        });
        let read = |v: &str| {
            let mut v = v.splitn(4, '|');
            let (times, last) = (v.next()?.parse().ok()?, v.next()?.parse().ok()?);
            let problem = Problem::from_code(v.next()?)?;
            Some(Failing { times, last, problem, why: v.next().unwrap_or_default().into() })
        };
        self.net.recall(v.unwrap_or_default().into_iter().filter_map(|(h, v)| Some((h, read(&v)?))).collect());
    }

    pub fn save_down(&self) {
        if self.offline.load(Ordering::Relaxed) {
            return;
        }
        // Only a speed hint: if it cannot be saved, nothing is lost.
        let _ = self.with_db(|d| -> rusqlite::Result<()> {
            d.execute("DELETE FROM meta WHERE key LIKE 'down:%'", [])?;
            for (h, f) in self.net.failing().iter().filter(|(_, f)| f.recent(Utc::now())) {
                store::set_meta(
                    d,
                    &format!("down:{h}"),
                    &format!("{}|{}|{}|{}", f.times, f.last.to_rfc3339(), f.problem.code(), f.why),
                )?;
            }
            Ok(())
        });
    }

    pub fn health(&self, id: &str) -> Health {
        self.with_db(|d| store::health(d, id)).unwrap_or_default()
    }

    async fn once(&self, f: &Source, base: &str, a: Ask<'_>) -> Result<Vec<Row>, Error> {
        let r = self.net.get(address(f, base, a)?, MAX_BYTES, f.seconds, !self.insist).await?;
        let rows = Self::understand(f, a, &r);
        if let Err(e) = &rows {
            trace::spoiled(r.page, e);
        }
        rows
    }

    fn understand(f: &Source, a: Ask<'_>, r: &Answer) -> Result<Vec<Row>, Error> {
        if let Err(e) = check_status(r) {
            // A 400 with a VOTable inside tells which column is missing: use it.
            return match (r.text().map(|t| votable::read(t, true)), e) {
                (Ok(Err(Error::Contract(m))), Error::Contract(h)) => Err(bad(format!("{h}: {}", clean(&m)))),
                (_, e) => Err(e),
            };
        }
        if f.protocol == Protocol::Skybot && r.status == StatusCode::NO_CONTENT {
            return Ok(vec![]);
        }
        let mut rows = match f.protocol {
            Protocol::Jpl => skybot::jpl::read(r.text()?)?,
            Protocol::Skybot => skybot::read(r.text()?)?,
            p => interpret(f, &votable::read(r.text()?, p == Protocol::Tap)?)?,
        };
        if matches!(f.protocol, Protocol::Jpl | Protocol::Skybot) {
            // One searches in a box, and the other is asked for a wider circle.
            rows.retain(|r| a.pos.separation(&r.pos) <= a.radius);
        }
        inside(&rows, a.pos, f.fast_star_radius.unwrap_or(0.0).max(a.radius))?;
        Ok(rows)
    }

    /// Main address, then mirrors. `Ok` only with a valid answer.
    pub async fn ask(&self, f: &Source, a: Ask<'_>) -> Result<Vec<Row>, Error> {
        if f.protocol.is_local() {
            self.refresh_once(f).await?;
            return self.with_db(|d| local::search(d, &f.id, a.pos, a.radius));
        }
        let mut reason: Option<Error> = None;
        let n = f.urls.len();
        let urls = self.net.order(&f.urls);
        for base in urls {
            if let (false, Some(e)) = (self.insist, self.net.left_alone(&host_of(base))) {
                reason = Some(both(reason, e));
                continue;
            }
            let start = Instant::now();
            let mut r = self.once(f, base, a).await;
            // Without a mirror, a quick failure deserves another try. A slow one does not.
            if n == 1 && matches!(r, Err(Error::Outage(_))) && start.elapsed().as_secs() < 20 {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                r = self.once(f, base, a).await;
            }
            match r {
                Ok(v) => return Ok(v),
                Err(e @ Error::Truncated(_)) => return Err(e),
                Err(e) => reason = Some(both(reason, e)),
            }
        }
        Err(reason.unwrap_or_else(|| Error::Outage("no addresses".into())))
    }

    /// For many positions: they all wait for the first one, instead of asking for the same file each.
    async fn refresh_once(&self, f: &Source) -> Result<(), Error> {
        let mut renewed = self.renewed.lock().await;
        if let Some((_, r)) = renewed.get(&f.id).filter(|x| x.0.elapsed() < RENEW) {
            return r.clone();
        }
        let r = self.refresh(f).await;
        renewed.insert(f.id.clone(), (Instant::now(), r.clone()));
        r
    }

    /// Brings the local copy up to date. If that fails, a recent copy still counts.
    pub async fn refresh(&self, f: &Source) -> Result<(), Error> {
        let (r, limit) = if f.protocol == Protocol::Tns {
            (self.refresh_tns(&f.urls[0]).await, local::fresh_for("tns"))
        } else {
            (self.refresh_exoplanets(&f.urls[0]).await, local::fresh_for("exoplanets"))
        };
        let failure = r.as_ref().err().map(|e| clean(&e.to_string())).unwrap_or_default();
        let _ = self.with_db(|d| store::set_meta(d, &format!("{}_failure", f.id), &failure));
        self.with_db(|d| local::is_current(d, &f.id, Utc::now(), limit)).map_err(|e| r.err().unwrap_or(e))
    }

    pub(crate) async fn download(&self, url: &str, max: usize) -> Result<Vec<u8>, Error> {
        let u = Url::parse(url).map_err(|e| bad(e.to_string()))?;
        let r = self.net.get(u, max, 180, false).await?;
        check_status(&r)?;
        Ok(r.body)
    }

    pub(crate) async fn write<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        tokio::task::spawn_blocking(move || job(&mut store::open().map_err(Error::Outage)?))
            .await
            .map_err(|e| Error::Outage(e.to_string()))?
    }

    async fn refresh_tns(&self, url: &str) -> Result<(), Error> {
        let now = Utc::now();
        let until = || self.with_db(|d| store::meta_time(d, "tns_until"));
        let midnight = now.date_naive().and_hms_opt(0, 0, 0).map(|d| d.and_utc()).unwrap_or(now);
        let tried = self.with_db(|d| store::meta_time(d, "tns_tried"));
        // A copy updated by an older astrocrab has no history: the daily file starts it again.
        let behind = self.with_db(past::behind);
        if (behind || until().is_none_or(|u| u < midnight)) && tried.is_none_or(|t| now - t > TimeDelta::minutes(30)) {
            let _ = self.with_db(|d| store::set_meta(d, "tns_tried", &now.to_rfc3339()));
            let zip = self.download(url, 80_000_000).await?;
            self.write(|db| local::import_tns(db, zip, local::MIN_TNS)).await?;
        }
        // Then the hourly files of today. The newest may not be out yet: that is not a failure.
        loop {
            let last = self.with_db(|d| store::meta_time(d, "tns_hour"));
            let next = last.into_iter().chain(until()).fold(midnight, DateTime::max);
            if now - next < TimeDelta::hours(1) {
                return Ok(());
            }
            let hour = url.replace(".csv.zip", &format!("_{:02}.csv.zip", next.hour() + 1));
            let (Ok(zip), _) = trace::follow("tns", self.download(&hour, 5_000_000)).await else { return Ok(()) };
            if !self.write(move |db| local::update_tns(db, zip, next)).await? {
                return Ok(());
            }
        }
    }

    async fn refresh_exoplanets(&self, url: &str) -> Result<(), Error> {
        let last = self.with_db(|d| store::meta_time(d, "exoplanets_until"));
        if last.is_some_and(|l| Utc::now() - l < TimeDelta::days(3)) {
            return Ok(());
        }
        let csv = self.download(url, 20_000_000).await?;
        self.write(move |db| local::import_exoplanets(db, &csv, local::MIN_EXOPLANETS)).await.map(|_| ())
    }

    /// Whether each catalogue with a map covers each position. Nothing about those that could not be known.
    pub async fn coverage(&self, sources: &[Source], qs: &[Question]) -> Coverage {
        if qs.is_empty() || sources.iter().all(|f| f.moc.is_none()) {
            return Coverage::default();
        }
        let (maps, attempts) = trace::follow("(coverage)", self.coverage_maps(sources, qs)).await;
        let problem = attempts.iter().rev().find(|a| a.failed()).map(Attempt::line);
        Coverage { maps, problem }
    }

    async fn coverage_maps(&self, sources: &[Source], qs: &[Question]) -> Vec<HashMap<String, bool>> {
        let ids: Vec<&String> = sources.iter().filter_map(|f| f.moc.as_ref()).collect();
        let list = |v: &[&String]| v.iter().map(|m| format!("ID={m}")).collect::<Vec<_>>().join("||");
        let mut known = HashMap::new();
        if qs.len() > 1 {
            // First the whole field: only the catalogues whose edge crosses it need every position.
            let (centre, extent) = around(qs);
            let all = list(&ids);
            let (touching, holding) = tokio::join!(
                self.covering_within(&all, centre, extent + 5.0, "overlaps"),
                self.covering_within(&all, centre, extent + 5.0, "enclosed")
            );
            if let (Ok(touching), Ok(holding)) = (touching, holding) {
                for m in &ids {
                    if holding.contains(*m) {
                        known.insert((*m).clone(), true);
                    } else if !touching.contains(*m) {
                        known.insert((*m).clone(), false);
                    }
                }
            }
        }
        let doubtful: Vec<&String> = ids.into_iter().filter(|m| !known.contains_key(*m)).collect();
        let filter = list(&doubtful);
        let mut out = vec![known; qs.len()];
        if !doubtful.is_empty() {
            // The limit of requests per server sets the pace.
            let each = qs.iter().map(|q| self.covering(&filter, q.pos));
            for (known, r) in out.iter_mut().zip(together(each).await) {
                if let Ok(c) = r {
                    known.extend(doubtful.iter().map(|m| ((*m).clone(), c.contains(*m))));
                }
            }
        }
        out
    }

    pub async fn covering(&self, filter: &str, p: Position) -> Result<HashSet<String>, Error> {
        self.covering_within(filter, p, 5.0, "overlaps").await
    }

    async fn covering_within(
        &self,
        filter: &str,
        p: Position,
        radius: f64,
        relation: &str,
    ) -> Result<HashSet<String>, Error> {
        let mut u = Url::parse(COVERAGE).map_err(|e| bad(e.to_string()))?;
        u.query_pairs_mut().extend_pairs([
            ("RA", format!("{:.5}", p.ra).as_str()),
            ("DEC", &format!("{:.5}", p.dec)),
            ("SR", &format!("{:.4}", radius / 3600.0)),
            ("intersect", relation),
            ("get", "id"),
            ("expr", filter),
        ]);
        let r = self.net.get(u, 1_000_000, 40, false).await?;
        check_status(&r)?;
        let v: HashSet<String> = r.text()?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        if v.iter().any(|l| l.contains(['<', ' ']) || !l.contains('/')) {
            let e = bad("the coverage service did not return identifiers");
            trace::spoiled(r.page, &e);
            return Err(e);
        }
        Ok(v)
    }

    /// Asks VizieR about several sources at once. `None` for those that must be asked on their own.
    pub async fn ask_together(&self, all: &[&Source], pos: Position, radii: &[f64]) -> Vec<Option<Vec<Row>>> {
        let nothing = || all.iter().map(|_| None).collect();
        let asked = radii.iter().copied().fold(0.0, f64::max);
        let Some(first) = all.first() else { return vec![] };
        for base in self.net.order(&first.urls) {
            if !self.insist && self.net.left_alone(&host_of(base)).is_some() {
                continue;
            }
            let Ok(u) = shared_address(all, base, pos, asked) else { return nothing() };
            let Ok(r) = self.net.get(u, MAX_BYTES, SHARED_SECONDS, !self.insist).await else { continue };
            if check_status(&r).is_err() {
                continue;
            }
            match r.text().and_then(votable::read_all) {
                Ok(t) => return all.iter().zip(radii).map(|(f, radius)| share(f, &t, pos, asked, *radius)).collect(),
                Err(e) => {
                    trace::spoiled(r.page, &e);
                    if !matches!(e, Error::Outage(_)) {
                        return nothing();
                    }
                }
            }
        }
        nothing()
    }

    /// One source for a whole field. Where there are too many objects, half the field at a time.
    async fn ask_field(&self, f: &Source, qs: &[Question]) -> Answers {
        if qs.len() < 2 || f.one_by_one || f.protocol.is_local() {
            return qs.iter().map(|_| None).collect();
        }
        let (centre, extent) = around(qs);
        let wide = f.widened(extent);
        let radius = extent + qs.iter().map(|q| f.radius.max(minimum_radius(f, *q))).fold(0.0, f64::max);
        let ask = Ask { pos: centre, radius, date: qs[0].date, observatory: qs[0].observatory, kinds: &[] };
        match self.ask(&wide, ask).await {
            Ok(rows) => qs.iter().map(|q| Some(Ok(portion(f, &rows, *q)))).collect(),
            Err(Error::Truncated(_)) => {
                let mut order: Vec<usize> = (0..qs.len()).collect();
                let east = |i: &usize| {
                    let (s, a) = (centre.separation(&qs[*i].pos), centre.direction(&qs[*i].pos).to_radians());
                    (s * a.sin(), s * a.cos())
                };
                let width = |k: fn((f64, f64)) -> f64| {
                    let v: Vec<f64> = order.iter().map(|i| k(east(i))).collect();
                    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                        - v.iter().copied().fold(f64::INFINITY, f64::min)
                };
                let axis: fn((f64, f64)) -> f64 = if width(|p| p.0) >= width(|p| p.1) { |p| p.0 } else { |p| p.1 };
                order.sort_by(|a, b| axis(east(a)).total_cmp(&axis(east(b))));
                let (a, b) = order.split_at(order.len() / 2);
                let part = |v: &[usize]| v.iter().map(|i| qs[*i]).collect::<Vec<_>>();
                let (qa, qb) = (part(a), part(b));
                let (ra, rb) = tokio::join!(Box::pin(self.ask_field(f, &qa)), Box::pin(self.ask_field(f, &qb)));
                let mut out: Answers = qs.iter().map(|_| None).collect();
                for (i, r) in order.iter().zip(ra.into_iter().chain(rb)) {
                    out[*i] = r;
                }
                out
            }
            Err(e) => qs.iter().map(|_| Some(Err(e.clone()))).collect(),
        }
    }

    /// Reports of a few sources that share their requests: one for each source and question.
    async fn reports(&self, group: Vec<(usize, Source)>, qs: Vec<Question>) -> Vec<(usize, Vec<Report>)> {
        let start = Instant::now();
        let mut shared: Vec<Option<Vec<Row>>> = group.iter().map(|_| None).collect();
        let mut together_attempts = vec![];
        let (centre, extent) = around(&qs);
        if group.len() > 1 {
            let wide: Vec<Source> =
                group.iter().map(|x| if qs.len() > 1 { x.1.widened(extent) } else { x.1.clone() }).collect();
            let own = |f: &Source| qs.iter().map(|q| f.radius.max(minimum_radius(f, *q))).fold(0.0, f64::max);
            let radii: Vec<f64> = wide.iter().map(|f| extent + own(f)).collect();
            let who = group.iter().map(|x| x.1.id.as_str()).collect::<Vec<_>>().join("+");
            let wide: Vec<&Source> = wide.iter().collect();
            (shared, together_attempts) = trace::follow(&who, self.ask_together(&wide, centre, &radii)).await;
            together_attempts.iter_mut().for_each(|a| a.shared = true);
        }
        let one = async |n: usize, f: Source, rows: Option<Vec<Row>>| {
            let (answers, own) = match rows {
                Some(rows) => (qs.iter().map(|q| Some(Ok(portion(&f, &rows, *q)))).collect(), vec![]),
                None => trace::follow(&f.id, self.ask_field(&f, &qs)).await,
            };
            let before = [together_attempts.as_slice(), &own].concat();
            (n, together(qs.iter().zip(answers).map(|(q, a)| self.report(&f, *q, start, a, &before))).await)
        };
        together(group.into_iter().zip(shared).map(|((n, f), rows)| one(n, f, rows))).await
    }

    /// What a source says about one question. `shared` is what a wider request already brought.
    pub async fn report(
        &self,
        f: &Source,
        q: Question,
        start: Instant,
        shared: Option<Result<Vec<Row>, Error>>,
        before: &[Attempt],
    ) -> Report {
        let minimum = minimum_radius(f, q);
        let mut radius = f.radius.max(minimum);
        let ask = |radius| Ask { pos: q.pos, radius, date: q.date, observatory: q.observatory, kinds: &[] };
        let mut detail = None;
        let asking = async {
            let mut r = match shared {
                Some(r) => r,
                None => self.ask(f, ask(radius)).await,
            };
            if matches!(r, Err(Error::Truncated(_))) && radius > minimum {
                r = self.ask(f, ask(minimum)).await;
                radius = minimum;
                detail = Some(format!("crowded field: radius cut to {minimum:.0}\""));
            }
            r
        };
        let (r, own) = trace::follow(&f.id, asking).await;
        let attempts = [before, &own].concat();
        let mut failure = None;
        let health = self.health(&f.id);
        let (mut matches, mut galaxies) = (vec![], vec![]);
        let status = match r {
            Err(e) => {
                detail = Some(clean(&e.to_string()));
                failure = Some(self.explain(f, &attempts, &e));
                Status::Failed
            }
            Ok(rows) => {
                for x in &rows {
                    let (c, near) = cross(&f.id, x, q.pos, q.error, f.error_floor, decimal_year(q.date));
                    if Kind::Galaxy.accepts(x.kind) {
                        galaxies.push(Galaxy {
                            source: f.id.clone(),
                            name: x.name.clone(),
                            pos: x.pos,
                            shape: x.shape,
                            redshift: x.redshift,
                            reliable: x.reliable,
                        });
                    }
                    // A galaxy that is not right here can only be a host.
                    if near && (c.compatible || x.kind != Kind::Galaxy) {
                        matches.push(c);
                    }
                }
                if !matches.is_empty() {
                    for m in &mut matches {
                        let alike = rows.iter().filter(|r| !m.reliable || r.kind == m.kind);
                        m.chance = Some(round_chance(chance(m, crowd(alike, q.pos, radius), radius)));
                    }
                    Status::Match
                } else if let Some(m) = &health.quarantine {
                    detail = Some(format!("it answered empty, but it is quarantined: {m}"));
                    Status::Quarantined
                } else {
                    Status::Empty
                }
            }
        };
        if f.protocol.is_local() && status != Status::Failed {
            detail = self.with_db(|d| local::describe(d, &f.id));
        }
        Report {
            source: f.id.clone(),
            title: f.title.clone(),
            country: f.country.clone(),
            essential: f.essential.clone(),
            status,
            detail,
            coverage_known: f.all_sky,
            inside_footprint: f.all_sky.then_some(true),
            last_good_check: health.last_good,
            ms: start.elapsed().as_millis() as u64,
            failure,
            attempts,
            matches: without_repeats(matches),
            galaxies,
        }
    }

    /// Why a source gave no answer, with what the log knows about it.
    pub fn explain(&self, f: &Source, attempts: &[Attempt], e: &Error) -> trace::Failure {
        let problem = match e {
            // Nothing on the network failed, or it did and the copy was too old to do without it.
            Error::Outage(_) if f.protocol.is_local() && !attempts.iter().any(Attempt::failed) => Problem::StaleCopy,
            e => trace::main_problem(attempts, Some(e)),
        };
        let mut x = trace::failure(problem, f.essential.as_deref());
        let (since, last) = self.with_db(|d| store::streak(d, &f.id)).unwrap_or_default();
        (x.failing_since, x.last_answer) = (since, last);
        x
    }

    /// Writes down how each source did, so that `astrocrab log` can tell. It never keeps where one looked.
    pub fn log(&self, command: &str, entries: &[store::Entry]) {
        // A lookup is worth more than its log.
        if let Err(e) = self.with_db(|d| store::log(d, command, entries)) {
            eprintln!("warning: the log could not be written: {e}");
        }
    }

    /// Asks every source about a field of positions: a list of reports for each one.
    /// With `partial`, once that time has passed it hands over what there is, again and again until it ends.
    pub async fn look(
        self: Arc<Self>,
        sources: Vec<Source>,
        qs: Vec<Question>,
        partial: Option<Duration>,
        mut tell: impl FnMut(Vec<Vec<Report>>),
    ) -> Vec<Vec<Report>> {
        if qs.is_empty() {
            return vec![];
        }
        let start = tokio::time::Instant::now();
        let mut tasks = JoinSet::new();
        for group in groups(&sources) {
            let (me, qs) = (self.clone(), qs.clone());
            tasks.spawn(async move { me.reports(group, qs).await });
        }
        let mut coverage = std::pin::pin!(self.coverage(&sources, &qs));
        let mut covered: Option<Coverage> = None;
        let mut got: Vec<Option<Vec<Report>>> = vec![None; sources.len()];
        let mut backups: Vec<(usize, Option<tokio::task::AbortHandle>)> =
            (0..sources.len()).filter(|n| sources[*n].backup_of.is_some()).map(|n| (n, None)).collect();
        let mut next = partial.map(|p| start + p);
        let mut news = true;
        loop {
            // Backups: not needed, needed, or not known yet.
            backups.retain_mut(|(n, running)| {
                let main = sources.iter().position(|f| Some(&f.id) == sources[*n].backup_of.as_ref());
                let answer = main.and_then(|m| got[m].as_ref());
                let failed = answer.is_some_and(|v| v.iter().any(|r| r.status == Status::Failed));
                if answer.is_some() && !failed {
                    if let Some(x) = running {
                        x.abort();
                    }
                    return false;
                }
                if running.is_none() && (failed || main.is_none() || start.elapsed() >= PATIENCE) {
                    let (me, qs, one) = (self.clone(), qs.clone(), vec![(*n, sources[*n].clone())]);
                    *running = Some(tasks.spawn(async move { me.reports(one, qs).await }));
                }
                got[*n].is_none()
            });
            if tasks.is_empty() && covered.is_some() {
                break;
            }
            let late = backups.iter().any(|b| b.1.is_none());
            tokio::select! {
                Some(done) = tasks.join_next() => {
                    // Only a backup that is not needed any more gets cancelled.
                    for (n, r) in done.into_iter().flatten() {
                        got[n] = Some(r);
                        news = true;
                    }
                }
                c = &mut coverage, if covered.is_none() => covered = Some(c),
                () = tokio::time::sleep_until(start + PATIENCE), if late => {}
                () = tokio::time::sleep_until(next.unwrap_or(start)), if next.is_some() => {
                    next = Some(tokio::time::Instant::now() + PAUSE);
                    if std::mem::take(&mut news) {
                        let waiting = |n: usize| sources[n].backup_of.is_none() || backups.iter().any(|b| b.0 == n && b.1.is_some());
                        let so_far: Vec<_> = (0..sources.len())
                            .filter_map(|n| got[n].clone().or_else(|| {
                                waiting(n).then(|| vec![self.pending(&sources[n], start.elapsed()); qs.len()])
                            }).map(|r| (n, r)))
                            .collect();
                        tell(arrange(&sources, so_far, covered.as_ref(), qs.len()));
                    }
                }
            }
        }
        let entries: Vec<store::Entry> = got.iter().flatten().filter_map(|v| store::Entry::of(v)).collect();
        let all = got.iter().flatten().flatten().map(|r| (r.status, r.attempts.as_slice()));
        let offline = trace::nothing_works(all);
        self.offline.store(offline, Ordering::Relaxed);
        if !offline {
            self.log("look", &entries);
        }
        let all = got.into_iter().enumerate().filter_map(|(n, r)| Some((n, r?))).collect();
        arrange(&sources, all, covered.as_ref(), qs.len())
    }

    fn pending(&self, f: &Source, so_far: Duration) -> Report {
        Report {
            source: f.id.clone(),
            title: f.title.clone(),
            country: f.country.clone(),
            essential: f.essential.clone(),
            status: Status::Pending,
            detail: None,
            coverage_known: f.all_sky,
            inside_footprint: f.all_sky.then_some(true),
            last_good_check: self.health(&f.id).last_good,
            ms: so_far.as_millis() as u64,
            failure: None,
            attempts: vec![],
            matches: vec![],
            galaxies: vec![],
        }
    }
}

/// Runs them all at once on this task and keeps their order.
async fn together<T>(all: impl Iterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut left: Vec<_> = all.map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        let mut busy = false;
        for (f, out) in &mut left {
            if out.is_none() {
                match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(x) => *out = Some(x),
                    std::task::Poll::Pending => busy = true,
                }
            }
        }
        if busy { std::task::Poll::Pending } else { std::task::Poll::Ready(()) }
    })
    .await;
    left.into_iter().filter_map(|x| x.1).collect()
}

/// From "each source, all positions" to "each position, all sources", with what is known of their coverage.
fn arrange(
    sources: &[Source],
    all: Vec<(usize, Vec<Report>)>,
    covered: Option<&Coverage>,
    positions: usize,
) -> Vec<Vec<Report>> {
    let mut out: Vec<Vec<Report>> = vec![vec![]; positions];
    for (n, reports) in all {
        for (i, mut r) in reports.into_iter().enumerate() {
            if let Some(c) = covered {
                c.qualify(&sources[n], i, &mut r);
            }
            out[i].push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ra: f64, dec: f64) -> Question {
        let pos = Position { ra, dec };
        Question { pos, error: 1.0, date: DateTime::UNIX_EPOCH, observatory: Observatory::EARTH_CENTRE }
    }

    #[test]
    fn host_outside_footprint_can_still_have_a_cone_match() {
        let f: Source = toml::from_str(include_str!("../sources/sga.toml")).unwrap();
        let coverage = Coverage { maps: vec![HashMap::from([(f.moc.clone().unwrap(), false)])], problem: None };
        let mut r = Report {
            source: f.id.clone(),
            title: f.title.clone(),
            country: f.country.clone(),
            essential: None,
            status: Status::Match,
            detail: None,
            coverage_known: false,
            inside_footprint: None,
            last_good_check: None,
            ms: 0,
            failure: None,
            attempts: vec![],
            matches: vec![],
            galaxies: vec![Galaxy {
                source: f.id.clone(),
                name: "A".into(),
                pos: at(10.0001, 2.).pos,
                shape: None,
                redshift: None,
                reliable: true,
            }],
        };
        coverage.qualify(&f, 0, &mut r);
        assert_eq!(r.status, Status::Match);
        assert_eq!(r.inside_footprint, Some(false));
        let answer = decide(at(10., 2.).pos, 1., String::new(), vec![r], None);
        let doc = serde_json::to_value(answer).unwrap();
        let sga = &doc["host_evidence"]["large_galaxy_catalogues"][1];
        assert_eq!(sga["coverage"], "outside");
        assert_eq!(sga["rows"], 1);
        assert_eq!(sga["supports_preferred"], false);
        assert_eq!(serde_json::to_value(crate::host::evidence::Evidence::saved(&doc)).unwrap(), doc["host_evidence"]);
    }

    /// Neither the positions nor a second chance multiply the requests for a file that is copied here.
    #[test]
    fn a_failed_copy_is_not_asked_for_again() {
        let db = Connection::open_in_memory().unwrap();
        store::prepare(&db).unwrap();
        let e = Arc::new(Engine::with(db, false).unwrap());
        let mut copies: Vec<Source> = crate::sources::load().unwrap();
        copies.retain(|f| f.protocol.is_local());
        copies.iter_mut().for_each(|f| f.urls = vec![format!("https://{}.invalid/a.csv.zip", f.id)]);
        assert_eq!(copies.len(), 2);
        let qs: Vec<Question> = (0..50).map(|i| at(10.0 + i as f64, 20.0)).collect();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for _ in 0..2 {
            for all in [qs.clone(), qs[..1].to_vec()] {
                let r = rt.block_on(e.clone().look(copies.clone(), all, None, |_| {}));
                assert!(r.iter().flatten().all(|r| r.status == Status::Failed));
            }
            e.net.second_chance();
        }
        assert_eq!(e.net.sent.load(Ordering::Relaxed), 2, "one for each file");
    }

    #[test]
    fn every_failing_address_is_named() {
        let out = |m: &str| Error::Outage(m.into());
        let e = both(Some(both(None, out("a: 404"))), out("b: slow"));
        assert_eq!(e, out("a: 404; b: slow"));
        assert_eq!(both(Some(e.clone()), out("b: slow")), e);
        let broken = Error::Contract("c".into());
        assert_eq!((both(Some(e), broken.clone()), both(Some(broken.clone()), out("d"))), (broken.clone(), broken));
    }

    #[test]
    fn close_positions_share_a_field() {
        let later = Question { date: Utc::now(), ..at(10.0, 5.0) };
        let v = vec![(1, at(10.0, 5.0)), (2, at(50.0, 5.0)), (3, at(10.1, 5.05)), (4, later), (5, at(10.0, 5.2))];
        let names: Vec<Vec<i32>> = fields(v).into_iter().map(|g| g.into_iter().map(|x| x.0).collect()).collect();
        assert_eq!(names, [vec![1, 3], vec![2], vec![4], vec![5]]);
    }

    #[test]
    fn the_circle_holds_every_position() {
        for v in [
            vec![at(359.99, 0.0), at(0.01, 0.1), at(0.05, -0.05)],
            vec![at(10.0, 89.99), at(190.0, 89.99), at(100.0, 89.95)],
            vec![at(10.0, 5.0)],
        ] {
            let (c, r) = around(&v);
            assert!(v.iter().all(|q| c.separation(&q.pos) <= r + 1e-9));
            let widest = v.iter().flat_map(|a| v.iter().map(|b| a.pos.separation(&b.pos))).fold(0.0, f64::max);
            assert!(r <= widest * 0.8 + 1e-9, "{r} for a field of {widest}");
        }
    }

    #[test]
    fn a_portion_keeps_what_one_question_would_get() {
        let f = crate::sources::load().unwrap().into_iter().find(|f| f.id == "gaia").unwrap();
        let star = |arcsec: f64, pm: f64| Row {
            pm: Some((0.0, pm)),
            ..Row::new(format!("{arcsec} {pm}"), Position { ra: 10.0, dec: arcsec / 3600.0 })
        };
        let rows = [star(10.0, 1.0), star(100.0, 1.0), star(100.0, -900.0), star(400.0, 5000.0)];
        let kept: Vec<String> = portion(&f, &rows, at(10.0, 0.0)).into_iter().map(|r| r.name).collect();
        assert_eq!(kept, ["10 1", "100 -900"]);
    }
}
