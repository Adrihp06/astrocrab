//! `local match --known-at`: what TNS had at a past moment, over made-up files. Nothing from the future may pass as known.
use astrocrab::{bulk, local, past, store};
use bulk::KnownAt;
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("known-{name}"));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn base(&self) -> PathBuf {
        self.0.join("astrocrab.db")
    }
    fn open(&self) -> Connection {
        let c = Connection::open(self.base()).unwrap();
        store::prepare(&c).unwrap();
        // Made-up bases do not need to survive a power cut.
        c.pragma_update(None, "synchronous", "OFF").unwrap();
        c
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An object as a file of TNS has it.
#[derive(Clone, Debug, PartialEq)]
struct Thing {
    key: u32,
    prefix: &'static str,
    ra: f64,
    dec: f64,
    class: &'static str,
    aliases: String,
    received: String,
    modified: String,
}
fn thing(key: u32, received: &str) -> Thing {
    Thing {
        key,
        prefix: "AT",
        ra: 10.0,
        dec: 20.0,
        class: "",
        aliases: "ZTF1".into(),
        received: received.into(),
        modified: received.into(),
    }
}
fn at(s: &str) -> DateTime<Utc> {
    format!("{}Z", s.replace(' ', "T")).parse().unwrap()
}
fn text(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S").to_string()
}
fn csv(first: &str, things: &[Thing]) -> String {
    let mut s = format!(
        "{first}\n\"objid\",\"name_prefix\",\"name\",\"ra\",\"declination\",\"redshift\",\"type\",\"reporting_group\",\
         \"source_group\",\"discoverydate\",\"time_received\",\"internal_names\",\"creationdate\",\"lastmodified\"\n"
    );
    for t in things {
        s += &format!(
            "\"{0}\",\"{1}\",\"2026x{0}\",\"{2}\",\"{3}\",\"0.1\",\"{4}\",\"None\",\"ZTF\",\"2026-01-01 00:00:00.000\",\
             \"{5}\",\"{6}\",\"{5}\",\"{7}\"\n",
            t.key, t.prefix, t.ra, t.dec, t.class, t.received, t.aliases, t.modified
        );
    }
    s
}
fn zip(csv: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    z.start_file("tns_public_objects.csv", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(csv.as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}
fn daily(c: &mut Connection, until: &str, things: &[Thing]) {
    local::import_tns(c, zip(&csv(until, things)), 1).unwrap();
}
fn hour(c: &mut Connection, start: &str, things: &[Thing]) {
    let first = format!("{start} - later");
    let body = if things.is_empty() { first + "\n" } else { csv(&first, things) };
    assert!(local::update_tns(c, zip(&body), at(start)).unwrap());
}
fn load(f: &Folder, c: &mut Connection, until: &str, things: &[Thing]) -> Result<usize, String> {
    let path = f.0.join("old.csv");
    std::fs::write(&path, csv(until, things)).unwrap();
    let r = past::load(c, &path, 1).map(|r| r.2).map_err(|e| e.to_string());
    std::fs::remove_file(path).unwrap();
    r
}

const NOW: &str = "2027-06-01 00:00:00";
fn run(f: &Folder, known_at: KnownAt, need: &[(&'static str, DateTime<Utc>)], input: &str) -> Vec<Value> {
    let (all, past) = bulk::read_with_past(&f.base()).unwrap();
    let mut out = vec![];
    bulk::run_known_at(&all, Some((&past, known_at)), need, at(NOW), input.as_bytes(), &mut out).unwrap();
    String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}
fn line(ra: f64, dec: f64, t: &str) -> String {
    json!({"id": "x", "ra": ra, "dec": dec, "known_at": at(t)}).to_string() + "\n"
}
/// The answer about the usual place at a moment.
fn ask(f: &Folder, t: &str) -> Value {
    let v = run(f, KnownAt::Each, &[], &line(10.0, 20.0, t));
    for source in ["tns", "exoplanets"] {
        assert_eq!(v[1]["sources"][source]["status"], "error", "the present never answers");
        assert_eq!(v[1]["sources"][source]["matches"], json!([]));
    }
    v[1]["known_at"].clone()
}
fn is(a: &Value, status: &str, problems: Value) {
    assert_eq!((&a["status"], &a["problems"]), (&json!(status), &problems), "{a}");
}

#[test]
fn received_and_not_discovered_decides() {
    let f = Folder::new("received");
    let mut c = f.open();
    daily(&mut c, "2026-12-24 00:00:00", &[thing(1, "2026-12-22 00:01:03")]);
    // Discovered in January, received in December.
    is(&ask(&f, "2026-12-01 00:00:00"), "absent", json!([]));
    is(&ask(&f, "2026-12-22 00:01:02"), "absent", json!([]));
    is(&ask(&f, "2026-12-22 00:01:03"), "found", json!([]));
    // The same moment in another time zone, and a fraction of a second.
    for (t, found) in [("2026-12-22T02:01:03+02:00", true), ("2026-12-22T00:01:02.999Z", false)] {
        let v = run(&f, KnownAt::Time(t.parse().unwrap()), &[], r#"{"id":"a","ra":10,"dec":20}"#);
        assert_eq!(v[1]["known_at"]["status"] == "found", found, "{t}");
    }
}

#[test]
fn what_came_later_is_never_known() {
    let f = Folder::new("later");
    let mut c = f.open();
    let first = thing(1, "2026-12-20 10:00:00");
    daily(&mut c, "2026-12-22 00:00:00", std::slice::from_ref(&first));
    let mut second = Thing { prefix: "SN", class: "SN Ia", modified: "2026-12-22 00:30:00".into(), ..first.clone() };
    second.aliases = "ZTF1, ATLAS1".into();
    hour(&mut c, "2026-12-22 00:00:00", std::slice::from_ref(&second));
    // It moves 72": out of the usual circle.
    let third = Thing { dec: 20.02, modified: "2026-12-22 01:30:00".into(), ..second.clone() };
    hour(&mut c, "2026-12-22 01:00:00", std::slice::from_ref(&third));

    // Before the first copy, nothing is known, not even the place.
    let a = ask(&f, "2026-12-21 00:00:00");
    is(&a, "found", json!([]));
    let m = &a["matches"][0];
    assert_eq!((&a["versions"], &a["versions_as_of"]), (&json!("before_first_copy"), &Value::Null));
    assert_eq!((&m["known"], &m["listed"]), (&Value::Null, &json!("unknown")));
    assert_eq!(
        (&m["not_known_then"]["name"], &m["not_known_then"]["class"]),
        (&json!("AT 2026x1"), &json!("reported, unclassified"))
    );
    assert_eq!(m["not_known_then"]["as_of"], "2026-12-22T00:00:00Z");
    // Only these are outside: nothing that changes.
    assert_eq!(
        m.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["key", "known", "listed", "not_known_then", "time_received"]
    );

    // Between the change and the file that shows it: the old values, and as of when.
    let a = ask(&f, "2026-12-22 00:59:59");
    let m = &a["matches"][0];
    assert_eq!((&m["known"]["name"], &m["known"]["internal_names"]), (&json!("AT 2026x1"), &json!(["ZTF1"])));
    assert_eq!((&m["known"]["as_of"], &m["not_known_then"]), (&json!("2026-12-22T00:00:00Z"), &Value::Null));
    assert_eq!((&m["known"]["source_group"], &m["known"]["reporting_group"]), (&json!("ZTF"), &Value::Null));
    assert!(!a.to_string().contains("SN Ia") && !a.to_string().contains("ATLAS1"));

    let a = ask(&f, "2026-12-22 01:00:00");
    let m = &a["matches"][0]["known"];
    assert_eq!((&m["name"], &m["class"], &m["kind"]), (&json!("SN 2026x1"), &json!("SN Ia"), &json!("supernova")));
    assert_eq!(m["internal_names"], json!(["ZTF1", "ATLAS1"]));

    // Its new place counts from when it was seen there.
    let there = |t| run(&f, KnownAt::Each, &[], &line(10.0, 20.02, t))[1]["known_at"]["status"].clone();
    assert_eq!((there("2026-12-22 01:59:59"), there("2026-12-22 02:00:00")), (json!("incomplete"), json!("found")));
    is(&ask(&f, "2026-12-22 02:00:00"), "incomplete", json!(["known_at_after_cutoff"]));
}

#[test]
fn where_absent_ends() {
    let f = Folder::new("cutoff");
    let mut c = f.open();
    let far = Thing { ra: 200.0, ..thing(1, "2026-12-01 00:00:00") };
    daily(&mut c, "2026-12-22 00:00:00", std::slice::from_ref(&far));
    // Months old, and good for a moment that it covers.
    is(&ask(&f, "2026-12-21 22:59:59"), "absent", json!([]));
    is(&ask(&f, "2026-12-21 23:00:00"), "incomplete", json!(["near_cutoff"]));
    is(&ask(&f, "2026-12-22 00:00:00"), "incomplete", json!(["known_at_after_cutoff"]));
    is(&ask(&f, "2030-01-01 00:00:00"), "incomplete", json!(["known_at_after_cutoff"]));
    hour(&mut c, "2026-12-22 00:00:00", &[]);
    is(&ask(&f, "2026-12-21 23:59:59"), "absent", json!([]));
    let need = [("tns", at("2026-12-22 05:00:00"))];
    let v = run(&f, KnownAt::Each, &need, &line(10.0, 20.0, "2026-12-01 00:00:00"));
    is(&v[1]["known_at"], "incomplete", json!(["before_required_cutoff"]));

    // The daily file of the 23rd is late: hours of that day after a hole.
    hour(&mut c, "2026-12-23 00:00:00", &[Thing { ra: 201.0, ..thing(2, "2026-12-23 00:10:00") }]);
    for t in ["2026-12-22 01:00:00", "2026-12-22 12:00:00", "2026-12-23 00:30:00", "2026-12-23 09:00:00"] {
        is(&ask(&f, t), "incomplete", json!(["known_at_after_cutoff", "hourly_gap"]));
    }
    is(&ask(&f, "2026-12-21 12:00:00"), "absent", json!([]));
    // When it arrives, presence is whole again, but the versions of the hole are lost for good.
    daily(&mut c, "2026-12-23 00:00:00", std::slice::from_ref(&far));
    hour(&mut c, "2026-12-23 00:00:00", &[]);
    let a = ask(&f, "2026-12-22 12:00:00");
    is(&a, "absent", json!([]));
    assert_eq!((&a["versions"], &a["versions_as_of"]), (&json!("gap"), &json!("2026-12-22T01:00:00Z")));
    assert_eq!(ask(&f, "2026-12-23 00:00:00")["versions"], "continuous");
    let h = &run(&f, KnownAt::Each, &[], "")[0]["known_at"];
    assert_eq!(
        h["versions_within"],
        json!([{"from": "2026-12-22T00:00:00Z", "to": "2026-12-22T01:00:00Z"},
               {"from": "2026-12-23T00:00:00Z", "to": "2026-12-23T01:00:00Z"}])
    );
    assert_eq!((&h["until"], &h["presence_before"]), (&json!("2026-12-23T01:00:00Z"), &json!("2026-12-23T00:00:00Z")));
}

#[test]
fn vanished_and_late() {
    let f = Folder::new("vanished");
    let mut c = f.open();
    let (gone, stays) = (thing(1, "2026-12-01 00:00:00"), Thing { ra: 50.0, ..thing(2, "2026-12-01 00:00:00") });
    daily(&mut c, "2026-12-20 00:00:00", &[gone.clone(), stays.clone()]);
    daily(&mut c, "2026-12-21 00:00:00", &[gone.clone(), stays.clone()]);
    daily(&mut c, "2026-12-22 00:00:00", std::slice::from_ref(&stays));
    daily(&mut c, "2026-12-23 00:00:00", std::slice::from_ref(&stays));
    let m = |t: &str| ask(&f, t)["matches"][0].clone();
    assert_eq!(m("2026-12-21 12:00:00")["listed"], "listed");
    let v = m("2026-12-22 12:00:00");
    assert_eq!((&v["listed"], &v["known"]["as_of"]), (&json!("withdrawn"), &json!("2026-12-21T00:00:00Z")));
    assert_eq!(m("2026-12-23 12:00:00"), v);
    // The usual answer is about the present, and there it is no longer.
    let mut out = vec![];
    let q = br#"{"id":"a","ra":10,"dec":20}"#;
    bulk::run(&bulk::read(&f.base()).unwrap(), &[], at("2026-12-23 01:00:00"), &q[..], &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains(r#""status":"absent","problems":[],"matches":[]}}}"#));
    // It comes back.
    daily(&mut c, "2026-12-24 00:00:00", &[gone, stays.clone()]);
    assert_eq!(m("2026-12-24 00:00:00")["listed"], "listed");
    assert_eq!(m("2026-12-23 12:00:00")["listed"], "withdrawn");
    // Received on the 1st and not shown until the 25th.
    let late = Thing { ra: 80.0, ..thing(3, "2026-12-01 00:00:00") };
    daily(&mut c, "2026-12-25 00:00:00", &[stays, late]);
    let v = run(&f, KnownAt::Each, &[], &line(80.0, 20.0, "2026-12-24 12:00:00"));
    let v = &v[1]["known_at"]["matches"][0];
    assert_eq!((&v["listed"], &v["known"]), (&json!("not_yet_listed"), &Value::Null));
}

#[test]
fn without_a_date_nothing_is_guessed() {
    let f = Folder::new("undated");
    let mut c = f.open();
    let near = Thing { dec: 20.001, ..thing(3, "2026-12-01 00:00:00") };
    daily(&mut c, "2026-12-24 00:00:00", &[thing(1, ""), thing(2, "0000-00-00 00:00:00"), near]);
    let a = ask(&f, "2026-11-01 00:00:00");
    is(&a, "incomplete", json!(["undated_object"]));
    assert_eq!(
        a["undated"],
        json!([{"key": "1", "time_received": ""}, {"key": "2", "time_received": "0000-00-00 00:00:00"}])
    );
    let a = ask(&f, "2026-12-02 00:00:00");
    is(&a, "found", json!(["undated_object"]));
    assert_eq!(a["matches"].as_array().unwrap().len(), 1);
    assert_eq!(run(&f, KnownAt::Each, &[], "")[0]["known_at"]["undated"], 2);
}

#[test]
fn bases_of_the_old_program() {
    let f = Folder::new("old");
    let mut c = f.open();
    // As 0.6.0 leaves it: no tables of the history.
    daily(&mut c, "2026-12-22 00:00:00", &[thing(1, "2026-12-01 00:00:00")]);
    c.execute_batch(
        "DROP TABLE tns_copy; DROP TABLE tns_seen; DROP TABLE tns_state; DELETE FROM meta WHERE key='tns_history'",
    )
    .unwrap();
    assert_eq!(bulk::read(&f.base()).unwrap().len(), 2);
    let a = ask(&f, "2026-12-10 00:00:00");
    is(&a, "error", json!(["no_copy"]));
    assert_eq!(a["versions"], "no_copy");
    store::prepare(&c).unwrap();
    is(&ask(&f, "2026-12-10 00:00:00"), "error", json!(["no_copy"]));
    assert!(past::behind(&c), "so that the next update asks for the daily file");
    // An old file alone does not make up for what is missing.
    load(&f, &mut c, "2026-12-20 00:00:00", &[thing(1, "2026-12-01 00:00:00")]).unwrap();
    is(&ask(&f, "2026-11-10 00:00:00"), "incomplete", json!(["out_of_step"]));
    daily(&mut c, "2026-12-22 00:00:00", &[thing(1, "2026-12-01 00:00:00")]);
    assert!(!past::behind(&c));
    is(&ask(&f, "2026-11-10 00:00:00"), "absent", json!([]));

    // Then 0.6.0 adds an hour: with rows, or only its date.
    let old = "INSERT OR REPLACE INTO local VALUES('tns','9','AT 2026x9',10.0,20.0,'','2026-01-01 00:00:00.000')";
    for change in [old, "UPDATE meta SET value='2026-12-22T01:00:00+00:00' WHERE key='tns_until'"] {
        c.execute_batch(change).unwrap();
        is(&ask(&f, "2026-11-10 00:00:00"), "incomplete", json!(["out_of_step"]));
        is(&ask(&f, "2026-12-10 00:00:00"), "found", json!(["out_of_step"]));
    }
    assert!(past::behind(&c));
    // The new one goes on from there: the hour that the history lacks stays a gap.
    hour(&mut c, "2026-12-22 01:00:00", &[]);
    is(&ask(&f, "2026-11-10 00:00:00"), "absent", json!([]));
    is(&ask(&f, "2026-12-22 01:30:00"), "found", json!(["known_at_after_cutoff", "hourly_gap"]));
    assert!(past::behind(&c));
}

#[test]
fn an_old_file_by_hand() {
    let f = Folder::new("load");
    let mut c = f.open();
    let old = thing(1, "2026-12-01 00:00:00");
    let new = Thing { class: "SN II", prefix: "SN", modified: "2026-12-21 00:00:00".into(), ..old.clone() };
    let same = Thing { ra: 90.0, ..thing(2, "2026-12-01 00:00:00") };
    let withdrawn = Thing { ra: 100.0, ..thing(3, "2026-12-01 00:00:00") };
    daily(&mut c, "2026-12-24 00:00:00", &[new.clone(), same.clone()]);
    let present = || bulk::read(&f.base()).unwrap()["tns"].fingerprint().to_string();
    let before = present();
    assert_eq!(ask(&f, "2026-12-20 12:00:00")["matches"][0]["known"], Value::Null);
    assert_eq!(load(&f, &mut c, "2026-12-20 00:00:00", &[old.clone(), same.clone(), withdrawn.clone()]), Ok(0));
    let states: i64 = c.query_row("SELECT count(*) FROM tns_state", [], |r| r.get(0)).unwrap();
    assert_eq!(states, 4, "what did not change is kept once");
    let a = ask(&f, "2026-12-20 12:00:00");
    is(&a, "found", json!([]));
    assert_eq!((&a["matches"][0]["known"]["name"], &a["versions"]), (&json!("AT 2026x1"), &json!("gap")));
    assert_eq!(ask(&f, "2026-12-24 00:00:00")["matches"][0]["known"]["name"], "SN 2026x1");
    let third = |t| run(&f, KnownAt::Each, &[], &line(100.0, 20.0, t))[1]["known_at"]["matches"][0]["listed"].clone();
    assert_eq!((third("2026-12-23 23:59:59"), third("2026-12-24 00:00:00")), (json!("listed"), json!("withdrawn")));
    // In the middle, with a state that did not last: the next file says so.
    let odd = Thing { class: "SN Ia", ..new.clone() };
    load(&f, &mut c, "2026-12-22 00:00:00", &[odd, same.clone(), withdrawn.clone()]).unwrap();
    assert_eq!(ask(&f, "2026-12-23 00:00:00")["matches"][0]["known"]["class"], "SN Ia");
    assert_eq!(ask(&f, "2026-12-24 00:00:00")["matches"][0]["known"]["class"], "SN II");
    assert_eq!(present(), before, "the present copy is not touched");
    is(&ask(&f, "2026-11-01 00:00:00"), "absent", json!([]));

    // A file without part of the objects is refused, and leaves nothing behind.
    let many: Vec<_> = (10..260).map(|k| Thing { ra: f64::from(k), ..thing(k, "2026-12-01 00:00:00") }).collect();
    load(&f, &mut c, "2026-12-23 00:00:00", &[&[new, same, withdrawn], &many[..]].concat()).unwrap();
    let fingerprint = || run(&f, KnownAt::Each, &[], "")[0]["known_at"]["fingerprint"].clone();
    let before = fingerprint();
    assert!(load(&f, &mut c, "2026-12-19 00:00:00", &many[..100]).unwrap_err().contains("incomplete"));
    assert!(load(&f, &mut c, "2036-12-19 00:00:00", &many).unwrap_err().contains("future"));
    assert_eq!(fingerprint(), before);
}

/// Numbers that are the same every time.
fn random(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 33) as usize
}

/// Whether it is whole, its start, its end and what it has.
type File = (bool, DateTime<Utc>, DateTime<Utc>, Vec<Thing>);

/// Two weeks of files over a crowded place, and each answer worked out again from the files alone.
#[test]
fn against_brute_force_and_in_any_order() {
    let mut seed = 11;
    let start = at("2026-12-01 00:00:00");
    let mut world: BTreeMap<u32, Thing> = BTreeMap::new();
    let place = |s: &mut u64| (10.0 + random(s) as f64 % 100.0 / 1000.0, 20.0 + random(s) as f64 % 100.0 / 1000.0);
    let mut files: Vec<File> = vec![];
    let mut key = 0;
    let mut step = |world: &mut BTreeMap<u32, Thing>, from: DateTime<Utc>, n: usize, seed: &mut u64| {
        let mut touched = vec![];
        for _ in 0..n {
            let t = text(from + TimeDelta::seconds((random(seed) % 3600) as i64));
            let k = if world.len() > 20 && random(seed).is_multiple_of(2) {
                *world.keys().nth(random(seed) % world.len()).unwrap()
            } else {
                key += 1;
                let (ra, dec) = place(seed);
                world.insert(key, Thing { ra, dec, ..thing(key, &t) });
                key
            };
            let x = world.get_mut(&k).unwrap();
            match random(seed) % 4 {
                0 => (x.prefix, x.class) = ("SN", ["SN Ia", "SN II"][random(seed) % 2]),
                1 => x.aliases += ", A",
                2 => (x.ra, x.dec) = place(seed),
                _ => {}
            }
            x.modified = t;
            touched.push(k);
        }
        touched
    };
    step(&mut world, start - TimeDelta::days(30), 60, &mut seed);
    for day in 0..14 {
        let midnight = start + TimeDelta::days(day);
        files.push((true, midnight, midnight, world.values().cloned().collect()));
        for h in 0..24 {
            let from = midnight + TimeDelta::hours(h);
            let touched = step(&mut world, from, 2, &mut seed);
            // From some hour on, nobody updates until the next day.
            if h < 6 + day % 5 {
                let list = world.values().filter(|x| touched.contains(&x.key)).cloned().collect();
                files.push((false, from, from + TimeDelta::hours(1), list));
            }
        }
        let k = *world.keys().nth(random(&mut seed) % world.len()).unwrap();
        world.remove(&k);
    }

    let f = Folder::new("brute");
    let mut c = f.open();
    for (whole, from, _, list) in &files {
        if *whole { daily(&mut c, &text(*from), list) } else { hour(&mut c, &text(*from), list) }
    }
    let last = files.last().unwrap().2;
    let mut asked = vec![];
    for n in 0..600 {
        let (ra, dec) = place(&mut seed);
        let mut t = start + TimeDelta::seconds((random(&mut seed) % (16 * 86400)) as i64) - TimeDelta::days(1);
        if n % 5 == 0 {
            t = files[random(&mut seed) % files.len()].2;
        }
        asked.push((ra, dec, t));
    }
    let input: String = asked.iter().map(|(ra, dec, t)| line(*ra, *dec, &text(*t))).collect();
    let answers = run(&f, KnownAt::Each, &[], &input);
    let (mut known, mut unknown, mut withdrawn, mut absent) = (0, 0, 0, 0);
    for ((ra, dec, t), a) in asked.iter().zip(&answers[1..]) {
        // For each object, the files in order: the last state up to `t`, or else the first one after it.
        let mut state: BTreeMap<u32, (Option<Thing>, bool, bool)> = BTreeMap::new();
        for (whole, _, until, list) in &files {
            if until <= t {
                if *whole {
                    state.values_mut().for_each(|s| s.1 = false);
                }
                for x in list {
                    state.insert(x.key, (Some(x.clone()), true, true));
                }
            } else {
                for x in list {
                    state.entry(x.key).or_insert((Some(x.clone()), false, false));
                }
            }
        }
        let mut expected: Vec<(String, String, String, bool, bool)> = vec![];
        for (k, (x, listed, was_known)) in state {
            let x = x.unwrap();
            // Flat sky: enough for circles of 30", away from the edge.
            let far = ((x.ra - ra) * dec.to_radians().cos()).hypot(x.dec - dec) * 3600.0;
            assert!((far - 30.0).abs() > 1e-3);
            if far < 30.0 && at(&x.received) <= *t {
                expected.push((k.to_string(), format!("{} 2026x{k}", x.prefix), x.aliases, listed, was_known));
            }
        }
        let a = &a["known_at"];
        let mut got: Vec<_> = a["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let was_known = m["not_known_then"].is_null();
                assert_eq!(m["known"].is_null(), !was_known);
                let v = &m[if was_known { "known" } else { "not_known_then" }];
                assert_eq!(v["as_of"].as_str().unwrap().parse::<DateTime<Utc>>().unwrap() <= *t, was_known);
                let names: Vec<_> =
                    v["internal_names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
                let text = |v: &Value| v.as_str().unwrap().to_string();
                (text(&m["key"]), text(&v["name"]), names.join(", "), m["listed"] == "listed", was_known)
            })
            .collect();
        got.sort();
        expected.sort();
        assert_eq!(got, expected, "{ra} {dec} {t}");
        known += got.iter().filter(|g| g.4).count();
        unknown += got.iter().filter(|g| !g.4).count();
        withdrawn += got.iter().filter(|g| g.4 && !g.3).count();
        let sure = *t < last - TimeDelta::hours(1);
        let status = if !got.is_empty() {
            "found"
        } else if sure {
            "absent"
        } else {
            "incomplete"
        };
        assert_eq!(a["status"], status, "{t}");
        absent += usize::from(status == "absent");
    }
    assert!(known > 100 && unknown > 20 && withdrawn > 5 && absent > 30, "{known} {unknown} {withdrawn} {absent}");

    // The whole files alone, by hand, in order and in disorder: the same answers.
    let mut whole: Vec<_> = files.iter().filter(|x| x.0).collect();
    let mut all = vec![];
    for n in 0..3 {
        let f = Folder::new(&format!("order{n}"));
        let mut c = f.open();
        for x in &whole {
            load(&f, &mut c, &text(x.1), &x.3).unwrap();
        }
        let answers = run(&f, KnownAt::Each, &[], &input);
        all.push(answers[1..].iter().map(|a| a["known_at"].clone()).collect::<Vec<_>>());
        (0..whole.len()).for_each(|i| whole.swap(i, random(&mut seed) % 14));
    }
    assert!(all[0] == all[1] && all[1] == all[2]);
}

fn command(f: &Folder, args: &[&str], input: &str) -> (Option<i32>, Vec<Value>, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    feed(c.args(["local", "match"]).args(args).env("ASTROCRAB_DATA", &f.0), input)
}
fn feed(c: &mut Command, input: &str) -> (Option<i32>, Vec<Value>, String) {
    let mut p = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // It may stop before reading anything.
    let _ = p.stdin.take().unwrap().write_all(input.as_bytes());
    let o = p.wait_with_output().unwrap();
    let lines = String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (o.status.code(), lines, String::from_utf8(o.stderr).unwrap())
}

#[test]
fn the_program() {
    let f = Folder::new("program");
    let mut c = f.open();
    daily(&mut c, "2026-12-22 00:00:00", &[thing(1, "2026-12-01 00:00:00")]);
    drop(c);
    let before = std::fs::read(f.base()).unwrap();
    let plain = r#"{"id":"same","ra":10,"dec":20}"#.to_string() + "\n";
    let own = r#"{"id":"same","ra":10,"dec":20,"known_at":"2026-11-01T00:00:00Z"}"#.to_string() + "\n";
    let lost = r#"{"id":"same","ra":10,"dec":20,"known_at":null}"#.to_string() + "\n";
    let naive = r#"{"id":"same","ra":10,"dec":20,"known_at":"2026-11-01"}"#.to_string() + "\n";
    let input = [&plain, &own, &lost, &naive, &plain].map(String::as_str).concat();
    let statuses = |v: &[Value]| -> Vec<Value> { v[1..].iter().map(|l| l["known_at"]["status"].clone()).collect() };

    let (code, v, _) = command(&f, &["--known-at", "2026-12-02T00:00:00Z"], &input);
    assert_eq!(
        (code, statuses(&v)),
        (Some(0), vec![json!("found"), json!("absent"), json!("error"), json!("error"), json!("found")])
    );
    assert!(
        v[1..]
            .iter()
            .enumerate()
            .all(|(n, l)| l["line"] == n + 1 && l["id"] == "same" && l["snapshot"] == v[0]["snapshot"])
    );
    assert_eq!(v[3]["known_at"]["problems"], json!(["bad_request"]));
    let (_, each, _) = command(&f, &["--known-at", "each"], &input);
    assert_eq!(statuses(&each), [json!("error"), json!("absent"), json!("error"), json!("error"), json!("error")]);

    // Without the option nothing is new, and a line with a date is refused as before.
    let (_, v, _) = command(&f, &[], &input);
    assert!(v.iter().all(|l| l.get("known_at").is_none()));
    let tns: Vec<_> = v[1..].iter().map(|l| l["sources"]["tns"]["status"].clone()).collect();
    assert_eq!(tns, [json!("found"), json!("error"), json!("error"), json!("error"), json!("found")]);

    for wrong in ["yesterday", "2026-12-02", "2026-12-02T00:00:00"] {
        assert_eq!(command(&f, &["--known-at", wrong], "").0, Some(2), "{wrong}");
    }
    let o = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(["local", "load-tns", "/not/there.csv"])
        .env("ASTROCRAB_DATA", &f.0)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(std::fs::read(f.base()).unwrap() == before && std::fs::read_dir(&f.0).unwrap().count() == 1);

    #[cfg(target_os = "linux")]
    if Command::new("unshare").args(["-rn", "true"]).output().is_ok_and(|o| o.status.success()) {
        let mut inside = Command::new("unshare");
        inside.args(["-rn", env!("CARGO_BIN_EXE_astrocrab"), "local", "match", "--known-at", "each"]);
        let (code, v, _) = feed(inside.env("ASTROCRAB_DATA", &f.0), &input);
        assert_eq!((code, &v[1..]), (Some(0), &each[1..]));
    } else {
        eprintln!("not tested without network: this system does not allow `unshare -rn`");
    }
}

#[test]
fn an_update_at_the_same_time() {
    let f = Folder::new("writer");
    let start = at("2016-12-01 00:00:00");
    let write = |n: i64| {
        let day = start + TimeDelta::days(n);
        let list: Vec<_> =
            (0..100).map(|k| Thing { aliases: n.to_string(), ..thing(k, "2026-11-01 00:00:00") }).collect();
        daily(&mut f.open(), &text(day), &list);
    };
    write(0);
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            for n in (1..).take_while(|_| !stop.load(std::sync::atomic::Ordering::Relaxed)) {
                write(n);
                // Longer than a read: a base that never rests is refused, not answered.
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
        let mut seen = std::collections::BTreeSet::new();
        // Any failure ends the loop before it is reported, so that the writer always stops.
        let problem = (0..15).find_map(|_| {
            // As another program: inside this one, closing the file would drop the locks of the writer.
            let q = json!({"id": "", "ra": 10, "dec": 20, "known_at": "2099-01-01T00:00:00Z"}).to_string();
            let (code, v, e) = command(&f, &["--known-at", "each"], &q);
            if code != Some(0) {
                return Some(e);
            }
            let until: DateTime<Utc> = v[0]["known_at"]["until"].as_str().unwrap().parse().unwrap();
            let n = (until - start).num_days().to_string();
            seen.insert(n.clone());
            let m = v[1]["known_at"]["matches"].as_array().unwrap();
            let whole = m.len() == 100 && m.iter().all(|m| m["known"]["internal_names"] == json!([n]));
            let step = v[1]["known_at"]["problems"] == json!(["known_at_after_cutoff"]);
            (!whole || !step).then(|| format!("not one moment: {}", v[1]))
        });
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(problem, None);
        assert!(seen.len() > 1, "it was written meanwhile");
    });
}

#[test]
fn the_fingerprint_covers_everything() {
    let f = Folder::new("fingerprint");
    let mut c = f.open();
    daily(&mut c, "2026-12-22 00:00:00", &[thing(1, "2026-12-01 00:00:00")]);
    let of = || run(&f, KnownAt::Each, &[], "")[0]["known_at"]["fingerprint"].as_str().unwrap().to_string();
    let mut seen = vec![of()];
    assert!(seen[0].starts_with("history1-sha256:") && seen[0] == of());
    for change in [
        "tns_state SET name='z'",
        "tns_state SET ra=11",
        "tns_state SET dec=21",
        "tns_state SET class='z'",
        "tns_state SET redshift='z'",
        "tns_state SET internal_names='z'",
        "tns_state SET reporting_group='z'",
        "tns_state SET source_group='z'",
        "tns_state SET discovered='z'",
        "tns_state SET received='z'",
        "tns_state SET created='z'",
        "tns_state SET modified='z'",
        "tns_seen SET at=at-1",
        "tns_seen SET key='z'",
        "tns_seen SET state=NULL",
        "tns_copy SET until=until+1",
    ] {
        c.execute_batch(&format!("UPDATE {change}")).unwrap();
        let now = of();
        assert!(!seen.contains(&now), "{change}");
        seen.push(now);
    }
}

#[test]
fn an_object_twice_in_a_file() {
    let f = Folder::new("twice");
    let mut c = f.open();
    let first = thing(1, "2026-12-01 00:00:00");
    let second = Thing { class: "SN II", ..first.clone() };
    daily(&mut c, "2026-12-22 00:00:00", &[first, second]);
    let a = ask(&f, "2026-12-22 00:00:00");
    // The last one stands, as in the present copy.
    assert_eq!((a["matches"].as_array().unwrap().len(), &a["matches"][0]["known"]["class"]), (1, &json!("SN II")));
    let class: String = c.query_row("SELECT class FROM local", [], |r| r.get(0)).unwrap();
    assert_eq!(class, "SN II");
}
