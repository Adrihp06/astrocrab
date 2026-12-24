//! Asks every source and turns each answer into an honest status.
use crate::geo::{Observatory, Position, decimal_year, julian_date};
use crate::host::{Galaxy, Shape};
use crate::model::*;
use crate::net::{Failing, Net, check_status, host_of};
use crate::sources::{Protocol, Source};
use crate::store::{self, Health};
use crate::{local, skybot, votable};
use chrono::{DateTime, TimeDelta, Timelike, Utc};
use reqwest::{StatusCode, Url};
use rusqlite::Connection;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::task::JoinSet;

pub const MAX_BYTES: usize = 8_000_000;
pub const COVERAGE: &str = "https://alasky.cds.unistra.fr/MocServer/query";

pub struct Engine {
    pub net: Net,
    pub db: Mutex<Connection>,
    /// Checks ask failing servers every time; lookups leave them alone for a while.
    pub insist: bool,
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
                ("-rd", &format!("{:.6}", a.radius / 3600.0)),
                ("-mime", "text"),
                ("-output", "basic"),
                ("-observer", a.observatory.code()),
            ]);
        }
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
    for r in &t.rows {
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
        let mut axes = maybe(ratio)?.or(maybe(log_ratio)?.map(|l| 10f64.powf(-l))).unwrap_or(1.0);
        let mut towards = maybe(angle)?;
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
            class,
            ..Row::new(
                if label.is_empty() { "(unnamed)".into() } else { clean(label) },
                Position::new(a, d).map_err(bad)?,
            )
        };
        // Dropped last: even a row we do not want must be well formed.
        if !k.is_some_and(|k| f.ignore.contains(&k)) {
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

/// Splits the sources into those that can share a request, in groups, and the rest, alone.
fn groups(sources: &[Source]) -> Vec<Vec<(usize, Source)>> {
    let numbered = sources.iter().cloned().enumerate();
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
        Ok(Self { net: Net::new()?, db: Mutex::new(store::open()?), insist })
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
            let (times, last) = v.split_once('|')?;
            Some(Failing { times: times.parse().ok()?, last: last.parse().ok()? })
        };
        self.net.recall(v.unwrap_or_default().into_iter().filter_map(|(h, v)| Some((h, read(&v)?))).collect());
    }

    pub fn save_down(&self) {
        // Only a speed hint: if it cannot be saved, nothing is lost.
        let _ = self.with_db(|d| -> rusqlite::Result<()> {
            d.execute("DELETE FROM meta WHERE key LIKE 'down:%'", [])?;
            for (h, f) in self.net.failing().iter().filter(|(_, f)| f.recent(Utc::now())) {
                store::set_meta(d, &format!("down:{h}"), &format!("{}|{}", f.times, f.last.to_rfc3339()))?;
            }
            Ok(())
        });
    }

    pub fn health(&self, id: &str) -> Health {
        self.with_db(|d| store::health(d, id)).unwrap_or_default()
    }

    async fn once(&self, f: &Source, base: &str, a: Ask<'_>) -> Result<Vec<Row>, Error> {
        let r = self.net.get(address(f, base, a)?, MAX_BYTES, f.seconds, !self.insist).await?;
        if let Err(e) = check_status(&r) {
            // A 400 with a VOTable inside tells which column is missing: use it.
            return match (r.text().map(|t| votable::read(t, true)), e) {
                (Ok(Err(Error::Contract(m))), Error::Contract(h)) => Err(bad(format!("{h}: {}", clean(&m)))),
                (_, e) => Err(e),
            };
        }
        if f.protocol == Protocol::Skybot && r.status == StatusCode::NO_CONTENT {
            return Ok(vec![]);
        }
        let rows = match f.protocol {
            Protocol::Skybot => skybot::read(r.text()?)?,
            p => interpret(f, &votable::read(r.text()?, p == Protocol::Tap)?)?,
        };
        inside(&rows, a.pos, f.fast_star_radius.unwrap_or(0.0).max(a.radius))?;
        Ok(rows)
    }

    /// Main address, then mirrors. `Ok` only with a valid answer.
    pub async fn ask(&self, f: &Source, a: Ask<'_>) -> Result<Vec<Row>, Error> {
        if f.protocol.is_local() {
            self.refresh(f).await?;
            return self.with_db(|d| local::search(d, &f.id, a.pos, a.radius));
        }
        let mut reason: Option<Error> = None;
        let n = f.urls.len();
        let urls = self.net.order(&f.urls);
        for base in urls {
            let host = host_of(base);
            if !self.insist && self.net.is_hopeless(&host) {
                reason.get_or_insert(Error::Outage(format!("{host}: left alone, it keeps failing")));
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
                // A broken contract says more than an outage: that is the one to report.
                Err(e) if !matches!(reason, Some(Error::Contract(_))) => reason = Some(e),
                Err(_) => {}
            }
        }
        Err(reason.unwrap_or_else(|| Error::Outage("no addresses".into())))
    }

    /// Brings the local copy up to date. If that fails, a recent copy still counts.
    pub async fn refresh(&self, f: &Source) -> Result<(), Error> {
        let (r, limit) = if f.protocol == Protocol::Tns {
            (self.refresh_tns(&f.urls[0]).await, TimeDelta::hours(72))
        } else {
            (self.refresh_exoplanets(&f.urls[0]).await, TimeDelta::days(30))
        };
        let failure = r.as_ref().err().map(|e| clean(&e.to_string())).unwrap_or_default();
        let _ = self.with_db(|d| store::set_meta(d, &format!("{}_failure", f.id), &failure));
        self.with_db(|d| local::is_current(d, &f.id, Utc::now(), limit)).map_err(|e| r.err().unwrap_or(e))
    }

    async fn download(&self, url: &str, max: usize) -> Result<Vec<u8>, Error> {
        let u = Url::parse(url).map_err(|e| bad(e.to_string()))?;
        let r = self.net.get(u, max, 180, false).await?;
        check_status(&r)?;
        Ok(r.body)
    }

    async fn write<T: Send + 'static>(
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
        if until().is_none_or(|u| u < midnight) && tried.is_none_or(|t| now - t > TimeDelta::minutes(30)) {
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
            let Ok(zip) = self.download(&hour, 5_000_000).await else { return Ok(()) };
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

    /// Catalogues covering the point, according to the CDS. `None` if it could not be known.
    async fn coverage(&self, sources: &[Source], p: Position) -> Option<HashSet<String>> {
        let ids: Vec<String> = sources.iter().filter_map(|f| f.moc.as_ref()).map(|m| format!("ID={m}")).collect();
        self.covering(&ids.join("||"), p).await.ok()
    }

    pub async fn covering(&self, filter: &str, p: Position) -> Result<HashSet<String>, Error> {
        let mut u = Url::parse(COVERAGE).map_err(|e| bad(e.to_string()))?;
        u.query_pairs_mut().extend_pairs([
            ("RA", format!("{:.5}", p.ra).as_str()),
            ("DEC", &format!("{:.5}", p.dec)),
            ("SR", "0.0014"),
            ("get", "id"),
            ("expr", filter),
        ]);
        let r = self.net.get(u, 1_000_000, 40, false).await?;
        check_status(&r)?;
        let v: HashSet<String> = r.text()?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        if v.iter().any(|l| l.contains(['<', ' ']) || !l.contains('/')) {
            return Err(bad("the coverage service did not return identifiers"));
        }
        Ok(v)
    }

    /// Asks VizieR about several sources at once. `None` for those that must be asked on their own.
    pub async fn ask_together(&self, all: &[&Source], pos: Position, radii: &[f64]) -> Vec<Option<Vec<Row>>> {
        let nothing = || all.iter().map(|_| None).collect();
        let asked = radii.iter().copied().fold(0.0, f64::max);
        let Some(first) = all.first() else { return vec![] };
        for base in self.net.order(&first.urls) {
            if !self.insist && self.net.is_hopeless(&host_of(base)) {
                continue;
            }
            let Ok(u) = shared_address(all, base, pos, asked) else { return nothing() };
            let Ok(r) = self.net.get(u, MAX_BYTES, SHARED_SECONDS, !self.insist).await else { continue };
            if check_status(&r).is_err() {
                continue;
            }
            match r.text().and_then(votable::read_all) {
                Ok(t) => return all.iter().zip(radii).map(|(f, radius)| share(f, &t, pos, asked, *radius)).collect(),
                Err(Error::Outage(_)) => continue,
                Err(_) => return nothing(),
            }
        }
        nothing()
    }

    /// Reports of a few sources that share one request.
    async fn reports(&self, group: Vec<(usize, Source)>, q: Question) -> Vec<(usize, Report)> {
        let start = Instant::now();
        let mut shared = vec![None];
        if group.len() > 1 {
            let all: Vec<&Source> = group.iter().map(|x| &x.1).collect();
            let radii: Vec<f64> = all.iter().map(|f| f.radius.max(minimum_radius(f, q))).collect();
            shared = self.ask_together(&all, q.pos, &radii).await;
        }
        let mut out = vec![];
        for ((n, f), rows) in group.into_iter().zip(shared) {
            out.push((n, self.report(&f, q, start, rows).await));
        }
        out
    }

    async fn report(&self, f: &Source, q: Question, start: Instant, shared: Option<Vec<Row>>) -> Report {
        let minimum = minimum_radius(f, q);
        let radius = f.radius.max(minimum);
        let ask = |radius| Ask { pos: q.pos, radius, date: q.date, observatory: q.observatory, kinds: &[] };
        let mut r = match shared {
            Some(rows) => Ok(rows),
            None => self.ask(f, ask(radius)).await,
        };
        let mut detail = None;
        if matches!(r, Err(Error::Truncated(_))) && radius > minimum {
            r = self.ask(f, ask(minimum)).await;
            detail = Some(format!("crowded field: radius cut to {minimum:.0}\""));
        }
        let health = self.health(&f.id);
        let (mut matches, mut galaxies) = (vec![], vec![]);
        let status = match r {
            Err(e) => {
                detail = Some(clean(&e.to_string()));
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
                        });
                    }
                    // A galaxy that is not right here can only be a host.
                    if near && (c.compatible || x.kind != Kind::Galaxy) {
                        matches.push(c);
                    }
                }
                if !matches.is_empty() {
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
            last_good_check: health.last_good,
            ms: start.elapsed().as_millis() as u64,
            matches: without_repeats(matches),
            galaxies,
        }
    }

    pub async fn look(self: Arc<Self>, sources: Vec<Source>, q: Question) -> Vec<Report> {
        let mut tasks = JoinSet::new();
        for group in groups(&sources) {
            let me = self.clone();
            tasks.spawn(async move { me.reports(group, q).await });
        }
        let (covered, reports) = tokio::join!(self.coverage(&sources, q.pos), tasks.join_all());
        let mut reports: Vec<_> = reports.into_iter().flatten().collect();
        reports.sort_by_key(|r| r.0);
        let mut out = vec![];
        for (n, mut r) in reports {
            if let (Some(c), Some(m)) = (&covered, &sources[n].moc) {
                r.coverage_known = true;
                // Coverage only qualifies an empty answer; it never skips a question or hides a failure.
                if r.status == Status::Empty && !c.contains(m) {
                    r.status = Status::NotCovered;
                }
            }
            out.push(r);
        }
        out
    }
}
