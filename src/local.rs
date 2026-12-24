//! Copies kept on this computer: TNS (daily file plus hourly updates) and the NASA Exoplanet Archive.
use crate::geo::Position;
use crate::model::{Error, Kind, Row};
use crate::{past, store};
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use std::io::{BufRead, BufReader, Cursor, Read};

pub const MAX_CSV: u64 = 400_000_000;
/// These lists never shrink: fewer rows mean an incomplete file.
pub const MIN_TNS: usize = 200_000;
pub const MIN_EXOPLANETS: usize = 5_000;

fn bad(e: impl std::fmt::Display) -> Error {
    Error::Contract(e.to_string())
}
pub fn time(s: &str) -> Result<DateTime<Utc>, Error> {
    NaiveDateTime::parse_from_str(s.trim_matches('"').trim(), "%Y-%m-%d %H:%M:%S")
        .map(|d| d.and_utc())
        .map_err(|_| bad(format!("unreadable date {s:?}")))
}

struct Fields {
    key: &'static str,
    name: &'static [&'static str],
    ra: &'static str,
    dec: &'static str,
    class: &'static str,
    date: &'static str,
}
const TNS: Fields = Fields {
    key: "objid",
    name: &["name_prefix", "name"],
    ra: "ra",
    dec: "declination",
    class: "type",
    date: "discoverydate",
};
const EXO: Fields =
    Fields { key: "pl_name", name: &["pl_name"], ra: "ra", dec: "dec", class: "discoverymethod", date: "disc_year" };

/// `history` is the kind, the start and the end of a file whose versions are kept too.
type History = Option<(&'static str, DateTime<Utc>, DateTime<Utc>)>;

fn insert(t: &Transaction, source: &str, f: &Fields, from: impl Read, history: History) -> Result<usize, Error> {
    let mut csv = csv::Reader::from_reader(from);
    let head = csv.headers().map_err(bad)?.clone();
    let i = |n: &str| head.iter().position(|c| c == n).ok_or_else(|| bad(format!("missing column {n}")));
    let names = f.name.iter().map(|n| i(n)).collect::<Result<Vec<_>, _>>()?;
    let (key, ra, dec, class, date) = (i(f.key)?, i(f.ra)?, i(f.dec)?, i(f.class)?, i(f.date)?);
    let mut s = t.prepare("INSERT OR REPLACE INTO local VALUES(?1,?2,?3,?4,?5,?6,?7)").map_err(bad)?;
    let mut history = history.map(|(kind, a, b)| past::Recorder::new(t, kind, a, b, &head)).transpose()?;
    let (mut n, mut r) = (0, csv::StringRecord::new());
    while csv.read_record(&mut r).map_err(bad)? {
        let num = |k: usize| r[k].parse::<f64>().map_err(bad);
        let p = Position::new(num(ra)?, num(dec)?).map_err(bad)?;
        let name = names.iter().map(|k| &r[*k]).collect::<Vec<_>>().join(" ");
        s.execute(params![source, &r[key], name.trim(), p.ra, p.dec, &r[class], &r[date]]).map_err(bad)?;
        if let Some(h) = &mut history {
            h.row(&r)?;
        }
        n += 1;
    }
    if let Some(h) = history {
        h.finish(usize::MAX)?;
    }
    Ok(n)
}

fn unzip(zip: Vec<u8>) -> Result<Vec<u8>, Error> {
    let mut z = zip::ZipArchive::new(Cursor::new(zip)).map_err(bad)?;
    let mut out = vec![];
    z.by_index(0).map_err(bad)?.take(5_000_000).read_to_end(&mut out).map_err(bad)?;
    Ok(out)
}

/// Replaces the copy in one transaction: if anything fails, the previous one stays.
pub fn import_tns(db: &mut Connection, zip: Vec<u8>, minimum: usize) -> Result<usize, Error> {
    let mut z = zip::ZipArchive::new(Cursor::new(zip)).map_err(bad)?;
    let mut reader = BufReader::new(z.by_name("tns_public_objects.csv").map_err(bad)?.take(MAX_CSV));
    let mut day = String::new();
    reader.read_line(&mut day).map_err(bad)?;
    // The file ends when the day in its first line starts (checked against the row numbers).
    let until = time(day.trim())?;
    let t = db.transaction().map_err(bad)?;
    t.execute("DELETE FROM local WHERE source='tns'", []).map_err(bad)?;
    let n = insert(&t, "tns", &TNS, reader, Some(("daily", until, until)))?;
    if n < minimum {
        return Err(bad(format!("only {n} rows: incomplete file")));
    }
    store::set_meta(&t, "tns_until", &until.to_rfc3339()).map_err(bad)?;
    t.execute("DELETE FROM meta WHERE key='tns_hour'", []).map_err(bad)?;
    past::in_step(&t)?;
    t.commit().map_err(bad)?;
    Ok(n)
}

/// Adds the hourly file that starts at `expected`. `false` if this file is for another hour.
///
/// `tns_until` only moves without gaps: when the daily file is late, yesterday's hours are gone
/// for good, so today's are added but the copy does not claim to be complete up to them.
pub fn update_tns(db: &mut Connection, zip: Vec<u8>, expected: DateTime<Utc>) -> Result<bool, Error> {
    let body = unzip(zip)?;
    let mut reader = BufReader::new(body.as_slice());
    let mut span = String::new();
    reader.read_line(&mut span).map_err(bad)?;
    let start = time(span.trim().trim_matches('"').split(" - ").next().unwrap_or(""))?;
    if start != expected {
        return Ok(false);
    }
    let until = start + TimeDelta::hours(1);
    let end = until.to_rfc3339();
    let mut rest = String::new();
    reader.read_to_string(&mut rest).map_err(bad)?;
    let t = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(bad)?;
    // An hour without reports carries its date and nothing else, not even column names.
    if rest.trim().is_empty() {
        past::quiet_hour(&t, start, until)?;
    } else {
        insert(&t, "tns", &TNS, rest.as_bytes(), Some(("hour", start, until)))?;
    }
    store::set_meta(&t, "tns_hour", &end).map_err(bad)?;
    if store::meta_time(&t, "tns_until") == Some(start) {
        store::set_meta(&t, "tns_until", &end).map_err(bad)?;
    }
    past::in_step(&t)?;
    t.commit().map_err(bad)?;
    Ok(true)
}

/// What the copy holds, in words.
pub fn describe(db: &Connection, source: &str) -> Option<String> {
    let show = |t: DateTime<Utc>| t.format("%Y-%m-%d %H:%M").to_string();
    let until = store::meta_time(db, &format!("{source}_until"))?;
    let failure = store::meta(db, &format!("{source}_failure")).filter(|f| !f.is_empty());
    let mut text = match store::meta_time(db, "tns_hour").filter(|h| source == "tns" && *h > until) {
        Some(h) => {
            let day = h - TimeDelta::seconds(1);
            format!("complete up to {} UTC, plus {} up to {}", show(until), day.format("%Y-%m-%d"), h.format("%H:%M"))
        }
        None => format!("up to {} UTC", show(until)),
    };
    if let Some(f) = failure {
        text += &format!(" (last update failed: {f})");
    }
    Some(text)
}

pub fn import_exoplanets(db: &mut Connection, csv: &[u8], minimum: usize) -> Result<usize, Error> {
    let t = db.transaction().map_err(bad)?;
    t.execute("DELETE FROM local WHERE source='exoplanets'", []).map_err(bad)?;
    let n = insert(&t, "exoplanets", &EXO, csv, None)?;
    if n < minimum {
        return Err(bad(format!("only {n} rows: incomplete table")));
    }
    store::set_meta(&t, "exoplanets_until", &Utc::now().to_rfc3339()).map_err(bad)?;
    t.commit().map_err(bad)?;
    Ok(n)
}

/// How long a copy is recent enough to say that something is not listed.
pub fn fresh_for(source: &str) -> TimeDelta {
    if source == "tns" { TimeDelta::hours(72) } else { TimeDelta::days(30) }
}

/// An old copy cannot claim that something is not listed.
pub fn is_current(db: &Connection, source: &str, now: DateTime<Utc>, limit: TimeDelta) -> Result<(), Error> {
    match store::meta_time(db, &format!("{source}_until")) {
        Some(c) if now - c <= limit => Ok(()),
        Some(c) => Err(Error::Outage(format!("the local copy ends on {}", c.format("%Y-%m-%d %H:%M")))),
        None => Err(Error::Outage("there is no local copy".into())),
    }
}

/// Class in words, kind, and whether the class says what it is.
pub fn classify(source: &str, class: &str) -> (String, Kind, bool) {
    if source == "exoplanets" {
        return (format!("exoplanet ({class})"), Kind::Exoplanet, true);
    }
    if class.is_empty() {
        return ("reported, unclassified".into(), Kind::Transient, false);
    }
    let sn = class.starts_with("SN") || class.starts_with("SLSN");
    let kind = match class {
        _ if sn => Kind::Supernova,
        "AGN" | "QSO" => Kind::ActiveNucleus,
        "Galaxy" => Kind::Galaxy,
        "CV" | "Varstar" | "M dwarf" | "WR" => Kind::Variable,
        "Other" | "Std-spec" | "Light-Echo" => Kind::Other,
        _ => Kind::Transient,
    };
    (class.into(), kind, kind != Kind::Other)
}

fn to_row(source: &str, r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let pos = Position { ra: r.get("ra")?, dec: r.get("dec")? };
    let (class, date): (String, String) = (r.get("class")?, r.get("date")?);
    let (class, kind, reliable) = classify(source, &class);
    let date = Some(date).filter(|d| !d.is_empty());
    Ok(Row { class: Some(class), kind, reliable, date, ..Row::new(r.get("name")?, pos) })
}

pub fn search(db: &Connection, source: &str, p: Position, radius: f64) -> Result<Vec<Row>, Error> {
    let g = radius / 3600.0;
    let mut s = db
        .prepare_cached("SELECT name,ra,dec,class,date FROM local WHERE source=?1 AND dec BETWEEN ?2 AND ?3")
        .map_err(bad)?;
    let rows = s.query_map(params![source, p.dec - g, p.dec + g], |r| to_row(source, r)).map_err(bad)?;
    let mut v = vec![];
    for r in rows {
        let r = r.map_err(bad)?;
        if p.separation(&r.pos) <= radius {
            v.push(r);
        }
    }
    Ok(v)
}

/// By name, with or without its SN/AT prefix.
pub fn by_name(db: &Connection, name: &str) -> Option<Row> {
    let bare = name.trim();
    let mut s = db
        .prepare("SELECT source,name,ra,dec,class,date FROM local WHERE name COLLATE NOCASE IN (?1, 'SN '||?1, 'AT '||?1) LIMIT 1")
        .ok()?;
    s.query_row([bare], |r| to_row(&r.get::<_, String>("source")?, r)).ok()
}
