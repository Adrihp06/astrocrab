//! `local match`, run as a program over made-up bases: what it says, and that it touches nothing.
use astrocrab::geo::Position;
use astrocrab::{bulk, local, store};
use chrono::{DateTime, NaiveTime, TimeDelta, Utc};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn base(&self) -> PathBuf {
        self.0.join("astrocrab.db")
    }
    fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
            .collect();
        v.sort();
        v
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(f: &Folder) -> Connection {
    let c = Connection::open(f.base()).unwrap();
    store::prepare(&c).unwrap();
    c
}
fn put(c: &Connection, source: &str, key: &str, ra: f64, dec: f64) {
    let class = if source == "tns" { "SN Ia" } else { "Transit" };
    c.execute(
        "INSERT INTO local VALUES(?1,?2,?3,?4,?5,?6,'2023-01-02 03:04:05.000')",
        params![source, key, format!("name {key}"), ra, dec, class],
    )
    .unwrap();
}
fn set(c: &Connection, key: &str, t: DateTime<Utc>) {
    store::set_meta(c, key, &t.to_rfc3339()).unwrap();
}
/// Both copies complete until an hour ago, with one object each.
fn good(name: &str) -> (Folder, Connection) {
    let f = Folder::new(name);
    let c = open(&f);
    let recent = Utc::now() - TimeDelta::hours(1);
    for k in ["tns_until", "tns_hour", "exoplanets_until"] {
        set(&c, k, recent);
    }
    put(&c, "tns", "1", 10.0, 20.0);
    put(&c, "exoplanets", "b", 200.0, -20.0);
    (f, c)
}

fn command(f: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    c.args(["local", "match"]).args(args).env("ASTROCRAB_DATA", f);
    c
}
fn feed(mut c: Command, input: &[u8]) -> (Option<i32>, Vec<Value>, String) {
    let mut p = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut stdin, input) = (p.stdin.take().unwrap(), input.to_vec());
    // Apart, because both pipes can fill up. It may stop before reading anything.
    let writer = std::thread::spawn(move || drop(stdin.write_all(&input)));
    let o = p.wait_with_output().unwrap();
    writer.join().unwrap();
    let lines = String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (o.status.code(), lines, String::from_utf8(o.stderr).unwrap())
}
/// Header and results.
fn ask(f: &Folder, args: &[&str], input: &str) -> (Value, Vec<Value>) {
    let (code, mut lines, error) = feed(command(&f.0, args), input.as_bytes());
    assert_eq!((code, error.as_str()), (Some(0), ""));
    let head = lines.remove(0);
    assert_eq!((&head["schema"], &head["version"], &head["type"]), (&json!(bulk::SCHEMA), &json!(1), &json!("header")));
    (head, lines)
}
fn at(ra: f64, dec: f64) -> String {
    json!({"id": "x", "ra": ra, "dec": dec}).to_string() + "\n"
}
const HIT: (f64, f64) = (10.0, 20.0);
const MISS: (f64, f64) = (100.0, 0.0);

#[test]
fn what_a_line_says() {
    let (f, c) = good("line");
    put(&c, "tns", "2", 10.0, 20.001);
    drop(c);
    let (head, v) = ask(&f, &[], &(at(HIT.0, HIT.1) + &at(MISS.0, MISS.1)));
    assert!(head["scope"].as_str().unwrap().contains("Gaia"));
    let tns = &v[0]["sources"]["tns"];
    assert_eq!((&tns["status"], &v[0]["line"], &v[0]["id"]), (&json!("found"), &json!(1), &json!("x")));
    assert_eq!(v[0]["sources"]["exoplanets"]["status"], "absent", "sources are never merged");
    let keys: Vec<_> = tns["matches"].as_array().unwrap().iter().map(|m| m["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["1", "2"], "all of them, the nearest first");
    assert_eq!(
        tns["matches"][0],
        json!({"source": "tns", "key": "1", "name": "name 1", "class": "SN Ia", "kind": "supernova",
            "discovery_date": "2023-01-02 03:04:05.000", "position": {"ra": 10.0, "dec": 20.0}, "separation_arcsec": 0.0})
    );
    assert_eq!(v[1]["sources"]["tns"], json!({"status": "absent", "problems": [], "matches": []}));
    assert!(v.iter().all(|l| l["snapshot"] == head["snapshot"]));
    let (_, none) = ask(&f, &[], "");
    assert!(none.is_empty(), "no lines, no results, but there is a header");
}

#[test]
fn one_by_one_or_together_and_against_brute_force() {
    let (f, c) = good("brute");
    // A small generator of our own: the same numbers every time.
    let mut seed = 7_u64;
    let mut random = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 11) as f64 / (1_u64 << 53) as f64
    };
    // Crowded places: the poles, both sides of 0h and an ordinary one.
    let mut place = |n: usize| match n % 4 {
        0 => (random() * 360.0, 90.0 - random() * 0.03),
        1 => (random() * 360.0, -90.0 + random() * 0.03),
        2 => ((359.98 + random() * 0.04) % 360.0, 60.0 + random() * 0.02),
        _ => (150.0 + random() * 0.03, -45.0 + random() * 0.03),
    };
    let rows: Vec<_> = (0..1200).map(&mut place).collect();
    c.execute_batch("BEGIN").unwrap();
    for (n, (ra, dec)) in rows.iter().enumerate() {
        put(&c, if n % 3 == 0 { "exoplanets" } else { "tns" }, &format!("r{n}"), *ra, *dec);
    }
    c.execute_batch("COMMIT").unwrap();
    drop(c);
    // Another formula: the angle between two vectors.
    let angle = |a: (f64, f64), b: (f64, f64)| {
        let v = |(ra, dec): (f64, f64)| {
            let ((sa, ca), (sd, cd)) = (ra.to_radians().sin_cos(), dec.to_radians().sin_cos());
            [cd * ca, cd * sa, sd]
        };
        let (a, b) = (v(a), v(b));
        let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let length = cross.iter().map(|x| x * x).sum::<f64>().sqrt();
        length.atan2(a.iter().zip(b).map(|(x, y)| x * y).sum()).to_degrees() * 3600.0
    };
    let radii = [0.5, 5.0, 30.0, 90.0];
    let asked: Vec<_> = (0..200).map(|n| (place(n), radii[n / 4 % 4])).collect();
    // Every id comes twice.
    let line = |n: usize| {
        let ((ra, dec), r) = asked[n];
        json!({"id": format!("é\"{}", n % 100), "ra": ra, "dec": dec, "radius_arcsec": r}).to_string() + "\n"
    };
    let (_, all) = ask(&f, &[], &(0..200).map(line).collect::<String>());
    assert_eq!(all.len(), 200);
    let (mut found, mut ambiguous) = (0, 0);
    for (n, r) in all.iter().enumerate() {
        assert_eq!((&r["line"], &r["id"]), (&json!(n + 1), &json!(format!("é\"{}", n % 100))));
        let (p, radius) = asked[n];
        for source in bulk::SOURCES {
            let got = r["sources"][source]["matches"].as_array().unwrap();
            let far = |m: &Value| m["separation_arcsec"].as_f64().unwrap();
            assert!(got.is_sorted_by_key(far));
            for m in got {
                let there = (m["position"]["ra"].as_f64().unwrap(), m["position"]["dec"].as_f64().unwrap());
                assert!((far(m) - angle(p, there)).abs() < 1e-6);
            }
            let mut got: Vec<_> = got.iter().map(|m| m["key"].as_str().unwrap().to_string()).collect();
            let mine = rows.iter().enumerate().filter(|(i, _)| (i % 3 == 0) == (source == "exoplanets"));
            let mut brute: Vec<_> =
                mine.filter(|(_, x)| angle(p, **x) <= radius).map(|(i, _)| format!("r{i}")).collect();
            got.sort();
            brute.sort();
            assert_eq!(got, brute, "{p:?} {radius}");
            found += usize::from(!got.is_empty());
            ambiguous += usize::from(got.len() > 1);
        }
    }
    assert!(found > 100 && ambiguous > 50, "{found} {ambiguous}");
    // One at a time only the number of the line changes.
    for n in (0..200).step_by(9) {
        let (_, mut one) = ask(&f, &[], &line(n));
        one[0]["line"] = json!(n + 1);
        assert_eq!(one[0], all[n]);
    }
}

#[test]
fn poles_and_zero_hours() {
    let (f, c) = good("edges");
    put(&c, "tns", "north", 0.0, 89.9999);
    put(&c, "tns", "zero", 359.9999, 0.0);
    drop(c);
    let near = |ra, dec, r: f64| {
        let (_, v) = ask(&f, &[], &(json!({"id": "", "ra": ra, "dec": dec, "radius_arcsec": r}).to_string() + "\n"));
        v[0]["sources"]["tns"]["matches"][0]["key"].as_str().map(str::to_string)
    };
    assert_eq!(near(180.0, 89.9999, 0.73).as_deref(), Some("north"));
    assert_eq!(near(180.0, 89.9999, 0.71), None);
    assert_eq!(near(77.0, 90.0, 0.361).as_deref(), Some("north"));
    assert_eq!(near(0.0001, 0.0, 0.73).as_deref(), Some("zero"));
    assert_eq!(near(0.0001, 0.0, 0.71), None);
    assert_eq!(near(360.0, 0.0, 0.361).as_deref(), Some("zero"));
}

#[test]
fn bad_lines_stay_alone() {
    let (f, c) = good("bad");
    drop(c);
    let bad: [(&[u8], Value); 14] = [
        (b"", Value::Null),
        (b"not json", Value::Null),
        (b"\xff\xfe", Value::Null),
        (br#"{"id":"n","ra":NaN,"dec":0}"#, Value::Null),
        (br#"{"id":"n","ra":1e999,"dec":0}"#, Value::Null),
        (br#"{"id":"n","ra":"10","dec":0}"#, json!("n")),
        (br#"{"id":"n","ra":-0.1,"dec":0}"#, json!("n")),
        (br#"{"id":"n","ra":0,"dec":90.1}"#, json!("n")),
        (br#"{"id":"n","ra":0}"#, json!("n")),
        (br#"{"id":7,"ra":0,"dec":0}"#, Value::Null),
        (br#"{"id":"n","ra":0,"dec":0,"radius_arcsec":0}"#, json!("n")),
        (br#"{"id":"n","ra":0,"dec":0,"radius_arcsec":7201}"#, json!("n")),
        (br#"{"id":"n","ra":0,"dec":0,"error_arcsec":-1}"#, json!("n")),
        (br#"{"id":"n","ra":0,"dec":0,"radius":5}"#, json!("n")),
    ];
    let good = at(HIT.0, HIT.1);
    let mut input = vec![];
    for (line, _) in &bad {
        input.extend_from_slice(line);
        input.push(b'\n');
        input.extend_from_slice(good.as_bytes());
    }
    // The last line has no end, and still counts.
    input.extend_from_slice(good.trim_end().as_bytes());
    let (code, v, _) = feed(command(&f.0, &[]), &input);
    assert_eq!((code, v.len()), (Some(0), 1 + 2 * bad.len() + 1));
    for (n, r) in v[1..].iter().enumerate() {
        assert_eq!(r["line"], n + 1);
        let tns = &r["sources"]["tns"];
        if n % 2 == 1 || n == 2 * bad.len() {
            assert_eq!((&tns["status"], &r["error"]), (&json!("found"), &Value::Null));
        } else {
            assert_eq!(r["id"], bad[n / 2].1, "{r}");
            assert!(r["error"].is_string());
            assert_eq!(*tns, json!({"status": "error", "problems": ["bad_request"], "matches": []}));
        }
    }
    let wide = json!({"id": "w", "ra": 0, "dec": 0, "error_arcsec": 60, "radius_arcsec": null}).to_string();
    assert!(ask(&f, &[], &wide).1[0]["radius_arcsec"].as_f64().unwrap() > 300.0, "a poor position widens the circle");
}

#[test]
fn what_each_copy_may_claim() {
    let (f, c) = good("states");
    let now = Utc::now();
    let both = at(HIT.0, HIT.1) + &at(MISS.0, MISS.1);
    // A match is always shown; the rest depends on the copy. The exoplanets never change.
    let check = |args: &[&str], status: &str, problems: Value| {
        let (head, v) = ask(&f, args, &both);
        let tns = |n: usize| &v[n]["sources"]["tns"];
        assert_eq!((&tns(0)["status"], &tns(0)["problems"]), (&json!("found"), &problems));
        assert_eq!((&tns(1)["status"], &tns(1)["problems"]), (&json!(status), &problems));
        assert_eq!(head["sources"]["tns"]["status_without_match"], status);
        assert_eq!(v[1]["sources"]["exoplanets"]["status"], "absent");
        head["sources"]["tns"].clone()
    };
    check(&[], "absent", json!([]));

    let need = |t: DateTime<Utc>| format!("tns={}", t.to_rfc3339().replace("+00:00", "Z"));
    check(&["--need", &need(now - TimeDelta::hours(2))], "absent", json!([]));
    let late = need(now - TimeDelta::minutes(30));
    let s = check(
        &["--need", &late, "--need", &need(now - TimeDelta::days(9))],
        "incomplete",
        json!(["before_required_cutoff"]),
    );
    assert!(s["required_until"].is_string());

    // The daily file is late: complete until yesterday at noon, and then only the hours of today.
    let midnight = now.date_naive().and_time(NaiveTime::MIN).and_utc();
    let (noon, hour) = (midnight - TimeDelta::hours(12), midnight + TimeDelta::hours(3));
    set(&c, "tns_until", noon);
    set(&c, "tns_hour", hour);
    let s = check(&[], "incomplete", json!(["hourly_gap"]));
    let time = |v: &Value| v.as_str().unwrap().parse::<DateTime<Utc>>().unwrap();
    assert_eq!((time(&s["until"]), time(&s["hour"])), (noon, hour));
    assert_eq!((time(&s["gaps"][0]["from"]), time(&s["gaps"][0]["to"])), (noon, midnight));

    set(&c, "tns_until", now - TimeDelta::hours(73));
    check(&["--need", &late], "stale", json!(["stale", "hourly_gap", "before_required_cutoff"]));
    c.execute("DELETE FROM meta WHERE key='tns_hour'", []).unwrap();
    check(&[], "stale", json!(["stale"]));
    set(&c, "tns_until", now + TimeDelta::hours(5));
    check(&[], "error", json!(["cutoff_in_the_future"]));
    c.execute("DELETE FROM meta WHERE key='tns_until'", []).unwrap();
    check(&[], "error", json!(["no_copy"]));

    // A cutoff without any row proves nothing.
    set(&c, "tns_until", now);
    c.execute("DELETE FROM local WHERE source='tns'", []).unwrap();
    assert_eq!(ask(&f, &[], &both).1[0]["sources"]["tns"]["status"], "error");
    store::set_meta(&c, "tns_until", "yesterday").unwrap();
    let (code, v, e) = feed(command(&f.0, &[]), both.as_bytes());
    assert!(code == Some(1) && v.is_empty() && e.contains("not a date"), "{e}");
    for wrong in ["gaia=2026-01-01T00:00:00Z", "tns", "tns=today"] {
        assert_eq!(feed(command(&f.0, &["--need", wrong]), b"").0, Some(2));
    }
}

#[test]
fn the_recorded_files_of_tns() {
    let f = Folder::new("recorded");
    let mut c = open(&f);
    let sample =
        |n: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples").join(n)).unwrap();
    let zip = |name: &str, csv: &str| {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(csv.as_bytes()).unwrap();
        z.finish().unwrap().into_inner()
    };
    local::import_tns(&mut c, zip("tns_public_objects.csv", &sample("tns.csv")), 1).unwrap();
    let day: DateTime<Utc> = "2026-12-23T00:00:00Z".parse().unwrap();
    let run = |now: DateTime<Utc>| {
        let mut out = vec![];
        let ixf = at(210.910674637, 54.3116510708);
        bulk::run(&bulk::read(&f.base()).unwrap(), &[], now, ixf.as_bytes(), &mut out).unwrap();
        let v: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (v[0]["sources"]["tns"].clone(), v[1]["sources"].clone())
    };
    let (before, line) = run(day);
    assert_eq!((&before["rows"], &before["status_without_match"]), (&json!(4), &json!("absent")));
    assert_eq!((&line["tns"]["status"], &line["exoplanets"]["status"]), (&json!("found"), &json!("error")));
    assert_eq!(line["tns"]["matches"][0]["name"], "SN 2023ixf");
    // The hours of the 23rd without those of the 22nd.
    assert!(local::update_tns(&mut c, zip("x.csv", &sample("tns_01.csv")), day).unwrap());
    let (after, _) = run(day);
    assert_eq!(after["gaps"], json!([{"from": "2026-12-22T00:00:00Z", "to": "2026-12-23T00:00:00Z"}]));
    assert!(after["status_without_match"] == "incomplete" && after["fingerprint"] != before["fingerprint"]);
}

#[test]
fn the_fingerprint_is_that_of_the_rows() {
    let (f, c) = good("fingerprint");
    let (g, d) = good("fingerprint2");
    // The same rows, written in another order.
    for (c, keys) in [(&c, ["5", "6"]), (&d, ["6", "5"])] {
        for k in keys {
            put(c, "tns", k, 30.0, 40.0);
        }
    }
    let of = |f: &Folder| ask(f, &[], "").0["sources"]["tns"]["fingerprint"].as_str().unwrap().to_string();
    let first = of(&f);
    assert!(first.starts_with("rows1-sha256:") && first == of(&f) && first == of(&g));
    let mut seen = vec![first.clone()];
    for change in ["name='z'", "class='z'", "date='z'", "ra=30.0000001", "dec=40.0000001", "key='7'"] {
        c.execute_batch(&format!("BEGIN; UPDATE local SET {change} WHERE source='tns' AND key='5'")).unwrap();
        c.execute_batch("COMMIT").unwrap();
        let now = of(&f);
        assert!(!seen.contains(&now), "{change}");
        seen.push(now);
    }
    c.execute("UPDATE local SET name='other' WHERE source='exoplanets'", []).unwrap();
    assert_eq!(&of(&f), seen.last().unwrap(), "each source has its own");
}

#[test]
fn it_touches_nothing() {
    let (f, c) = good("untouched");
    let input = at(HIT.0, HIT.1);
    // While somebody has it open, with data still in the log.
    assert!(f.files().iter().any(|(n, b)| n.ends_with("-wal") && !b.is_empty()));
    let before = f.files();
    assert_eq!(ask(&f, &[], &input).1[0]["sources"]["tns"]["status"], "found");
    assert!(f.files() == before);
    drop(c);
    let before = f.files();
    assert_eq!(before.len(), 1, "closed: only the base is left");
    ask(&f, &[], &input);
    assert!(f.files() == before);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        mode(&f.base(), 0o444);
        mode(&f.0, 0o555);
        let (_, v) = ask(&f, &[], &input);
        mode(&f.0, 0o755);
        assert_eq!(v[0]["sources"]["tns"]["status"], "found");
        assert!(f.files() == before);
    }
}

#[cfg(unix)]
#[test]
fn a_log_left_behind_in_a_read_only_folder() {
    use std::os::unix::fs::PermissionsExt;
    let (f, c) = good("left");
    let g = Folder::new("left2");
    // As after a power cut: a copy of the three files while they are in use.
    for (name, body) in f.files() {
        std::fs::write(g.0.join(&name), body).unwrap();
        std::fs::set_permissions(g.0.join(&name), std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    let mode = |m| std::fs::set_permissions(&g.0, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let before = g.files();
    let (_, v) = ask(&g, &[], &at(HIT.0, HIT.1));
    mode(0o755);
    assert_eq!(v[0]["sources"]["tns"]["status"], "found", "what is only in the log counts");
    assert!(g.files() == before);
    // Without -shm it is an error that says what to do, never an answer without the log.
    std::fs::remove_file(g.0.join("astrocrab.db-shm")).unwrap();
    let (code, v, e) = feed(command(&g.0, &[]), at(HIT.0, HIT.1).as_bytes());
    assert!(code == Some(1) && v.is_empty() && e.contains("local update"), "{e}");
    drop(c);
}

#[test]
fn no_base_and_a_broken_one() {
    let f = Folder::new("none");
    let missing = f.0.join("not here");
    let (code, v, e) = feed(command(&missing, &[]), at(HIT.0, HIT.1).as_bytes());
    assert!(code == Some(1) && v.is_empty() && e.contains("no local copies"), "{e}");
    assert!(!missing.exists());

    let fails = |body: &[u8]| {
        std::fs::write(f.base(), body).unwrap();
        let (code, v, e) = feed(command(&f.0, &[]), at(HIT.0, HIT.1).as_bytes());
        assert!(code == Some(1) && v.is_empty() && e.contains("cannot be read"), "{e}");
        assert_eq!(f.files().len(), 1);
    };
    fails(b"");
    fails(&[7; 9000]);
    let (g, c) = good("broken");
    c.execute_batch("BEGIN").unwrap();
    for n in 0..2000 {
        put(&c, "tns", &format!("k{n}"), 1.0, 1.0);
    }
    c.execute_batch("COMMIT").unwrap();
    drop(c);
    let whole = std::fs::read(g.base()).unwrap();
    fails(&whole[..whole.len() / 2]);
    // One page in the middle, wiped.
    let mut hole = whole.clone();
    let middle = whole.len() / 2 / 4096 * 4096;
    hole[middle..middle + 4096].fill(0);
    fails(&hole);
}

#[test]
fn an_update_at_the_same_time() {
    let (f, c) = good("writer");
    drop(c);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let start = Utc::now().date_naive().and_time(NaiveTime::MIN).and_utc() - TimeDelta::days(1);
    let write = |n: i64| {
        // As the real import: everything goes and comes back, with its cutoff, in one transaction. Then it closes.
        let mut c = open(&f);
        let t = c.transaction().unwrap();
        t.execute("DELETE FROM local WHERE source='tns'", []).unwrap();
        for k in 0..3000 {
            put(&t, "tns", &format!("{k}"), HIT.0, HIT.1);
        }
        t.execute("UPDATE local SET name=?1 WHERE source='tns'", [n.to_string()]).unwrap();
        set(&t, "tns_until", start + TimeDelta::seconds(n));
        t.commit().unwrap();
    };
    write(0);
    std::thread::scope(|s| {
        s.spawn(|| {
            for n in 1.. {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                write(n);
            }
        });
        let mut seen = std::collections::BTreeSet::new();
        let problem = (0..40).find_map(|_| {
            let mut out = vec![];
            let r = bulk::read(&f.base())
                .and_then(|x| bulk::run(&x, &[], Utc::now(), at(HIT.0, HIT.1).as_bytes(), &mut out));
            if let Err(e) = r {
                return Some(e);
            }
            let text = String::from_utf8(out).unwrap();
            let v: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            let until: DateTime<Utc> = v[0]["sources"]["tns"]["until"].as_str().unwrap().parse().unwrap();
            let n = (until - start).num_seconds().to_string();
            let m = v[1]["sources"]["tns"]["matches"].as_array().unwrap();
            let whole = m.len() == 3000 && m.iter().all(|m| m["name"] == *n);
            seen.insert(n.clone());
            (!whole).then(|| format!("{} rows that are not those of {n}", m.len()))
        });
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(problem, None);
        assert!(seen.len() > 1, "it was written meanwhile");
    });
}

/// Where the system lets us, in a network namespace without any network.
#[cfg(target_os = "linux")]
#[test]
fn without_network() {
    let able = Command::new("unshare").args(["-rn", "true"]).output().is_ok_and(|o| o.status.success());
    if !able {
        eprintln!("not tested: this system does not allow `unshare -rn`");
        return;
    }
    let (f, c) = good("network");
    drop(c);
    let input = at(HIT.0, HIT.1) + &at(MISS.0, MISS.1);
    let mut inside = Command::new("unshare");
    inside.args(["-rn", env!("CARGO_BIN_EXE_astrocrab"), "local", "match"]).env("ASTROCRAB_DATA", &f.0);
    let (code, v, _) = feed(inside, input.as_bytes());
    assert_eq!((code, &v[1..]), (Some(0), &ask(&f, &[], &input).1[..]));
}

#[test]
fn the_same_separation_as_everywhere_else() {
    let (a, b) = (Position::new(10.0, 20.0).unwrap(), Position::new(10.001, 20.0).unwrap());
    let (f, c) = good("same");
    drop(c);
    let (_, v) = ask(&f, &[], &at(b.ra, b.dec));
    assert_eq!(v[0]["sources"]["tns"]["matches"][0]["separation_arcsec"], a.separation(&b));
}
