//! `local transits`, run as a program over made-up copies of the two tables: what it says, and that it touches nothing.
use astrocrab::archive::{PLANETS, TOI, Table};
use astrocrab::ephemeris::{Agreement, Ephemeris, Measure, Thresholds, compare, time};
use astrocrab::{bulk, store, transits};
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("transits-{name}"));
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
        c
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

/// A file as the archive sends it. A row has the columns that matter; the rest stay empty.
fn csv(table: &Table, rows: &[Value]) -> Vec<u8> {
    let address = table.address();
    let columns: Vec<&str> =
        address.split("select+").nth(1).unwrap().split("+from+").next().unwrap().split(',').collect();
    let mut w = csv::Writer::from_writer(vec![]);
    w.write_record(&columns).unwrap();
    for row in rows {
        let row = row.as_object().unwrap();
        assert!(row.keys().all(|k| columns.contains(&k.as_str())), "{row:?}");
        let cell = |c: &&str| match row.get(*c) {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
        };
        w.write_record(columns.iter().map(cell)).unwrap();
    }
    w.into_inner().unwrap()
}
fn with(mut a: Value, b: Value) -> Value {
    a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
    a
}
/// A planet of 10 days, seen at BTJD 2000 in the exact system, with small errors.
fn planet(name: &str, tic: u64, more: Value) -> Value {
    let base = json!({"pl_name": name, "tic_id": format!("TIC {tic}"), "default_flag": 1, "tran_flag": 1,
        "soltype": "Published Confirmed", "ra": 100, "dec": 10, "pl_orbper": "10.0", "pl_orbpererr1": "0.00001",
        "pl_orbpererr2": "-0.00001", "pl_tranmid": "2459000.0", "pl_tranmiderr1": "0.001",
        "pl_tranmiderr2": "-0.001", "pl_tsystemref": "BJD-TDB"});
    with(base, more)
}
fn toi(name: &str, tic: u64, code: &str, more: Value) -> Value {
    let base = json!({"toi": name, "tid": tic, "tfopwg_disp": code, "ra": 100, "dec": 10, "pl_orbper": "10.0",
        "pl_orbpererr1": "0.00001", "pl_orbpererr2": "-0.00001", "pl_tranmid": "2459000.0",
        "pl_tranmiderr1": "0.001", "pl_tranmiderr2": "-0.001"});
    with(base, more)
}
/// Copies made an hour ago.
fn copies(name: &str, planets: &[Value], tois: &[Value]) -> Folder {
    let f = Folder::new(name);
    let mut c = f.open();
    let asked = Utc::now() - TimeDelta::hours(1);
    PLANETS.import(&mut c, &csv(&PLANETS, planets), asked, 0).unwrap();
    TOI.import(&mut c, &csv(&TOI, tois), asked, 0).unwrap();
    f
}

fn command(f: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    c.args(["local", "transits"]).args(args).env("ASTROCRAB_DATA", f);
    c
}
fn feed(mut c: Command, input: &[u8]) -> (Option<i32>, Vec<Value>, String) {
    let mut p = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut stdin, input) = (p.stdin.take().unwrap(), input.to_vec());
    let writer = std::thread::spawn(move || drop(stdin.write_all(&input)));
    let o = p.wait_with_output().unwrap();
    writer.join().unwrap();
    let lines = String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (o.status.code(), lines, String::from_utf8(o.stderr).unwrap())
}
/// Header and results.
fn ask_with(f: &Folder, args: &[&str], input: &[Value]) -> (Value, Vec<Value>) {
    let text: String = input.iter().map(|v| format!("{v}\n")).collect();
    let (code, mut lines, error) = feed(command(&f.0, args), text.as_bytes());
    assert_eq!((code, error.as_str()), (Some(0), ""));
    let head = lines.remove(0);
    let what = (&head["schema"], &head["version"], &head["type"]);
    assert_eq!(what, (&json!(transits::SCHEMA), &json!(1), &json!("header")));
    assert!(lines.iter().all(|l| l["snapshot"] == head["snapshot"]));
    (head, lines)
}
fn ask(f: &Folder, q: Value) -> Value {
    let v = ask_with(f, &[], &[q]).1.remove(0);
    assert_eq!(v["error"], Value::Null);
    v
}
fn seen(tic: u64, period: f64, btjd: f64) -> Value {
    json!({"id": "x", "tic": tic, "period_days": period, "period_error_days": 1e-5, "epoch": btjd,
        "epoch_system": "BTJD", "epoch_error_days": 0.001})
}
fn close(v: &Value, x: f64) -> bool {
    v.as_f64().is_some_and(|v| (v - x).abs() < 1e-9)
}
/// The three lists that are never the same thing, and the one of those that cannot be told.
fn lists(v: &Value) -> [Vec<&str>; 4] {
    ["listed", "agree_in_period", "agree_in_period_and_epoch", "undecided"]
        .map(|k| v[k].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect())
}
fn harmonic<'a>(object: &'a Value, name: &str) -> &'a Value {
    object["comparison"].as_array().unwrap().iter().find(|h| h["harmonic"] == name).unwrap()
}

#[test]
fn period_and_epoch_are_told_apart() {
    let f = copies(
        "apart",
        &[
            planet("A b", 1, json!({})),
            planet("A c", 1, json!({"pl_orbper": "23.7"})),
            planet("A d", 1, json!({"pl_orbper": "10.01", "pl_tranmid": "2459004.0"})),
        ],
        &[],
    );
    let v = ask(&f, seen(1, 10.0, 2050.0));
    let s = &v["sources"]["planets"];
    assert_eq!(s["status"], "listed");
    assert_eq!(lists(s), [vec!["A b", "A c", "A d"], vec!["A b", "A d"], vec!["A b"], vec![]]);
    let h = harmonic(&s["objects"][0], "P");
    assert!(close(&h["epoch"]["difference_days"], 0.0) && h["epoch"]["cycles"] == 5.0, "{h}");
    let h = harmonic(&s["objects"][2], "P");
    assert_eq!((&h["period"]["result"], &h["epoch"]["result"]), (&json!("agrees"), &json!("differs")));
    // It is in the list, and nothing agrees: `listed` is not a match.
    let v = ask(&f, seen(1, 3.3, 2050.0));
    assert_eq!(v["sources"]["planets"]["status"], "listed");
    assert_eq!(lists(&v["sources"]["planets"])[1..], [vec![], vec![], Vec::<&str>::new()]);
    // Absent, and only from these copies.
    let v = ask(&f, seen(2, 10.0, 2050.0));
    for s in ["planets", "toi"] {
        assert_eq!(v["sources"][s]["objects"], json!([]));
    }
    assert_eq!(v["sources"]["planets"]["status"], "absent");
    assert_eq!(v["sources"]["toi"]["status"], "error", "an empty copy proves nothing");
}

#[test]
fn both_halves_at_the_harmonics() {
    let f = copies("halves", &[planet("A b", 1, json!({}))], &[]);
    for (period, epoch, name, half, cycles) in [
        (5.0, 2030.0, "P/2", "same", 3.0),
        (5.0, 2035.0, "P/2", "other", 3.5),
        (5.0, 1995.0, "P/2", "other", -0.5),
        (20.0, 2040.0, "2P", "same", 4.0),
        (20.0, 2050.0, "2P", "other", 5.0),
        (20.0, 1990.0, "2P", "other", -1.0),
    ] {
        let v = ask(&f, seen(1, period, epoch));
        let s = &v["sources"]["planets"];
        assert_eq!(lists(s)[2], ["A b"], "{period} {epoch}");
        let h = harmonic(&s["objects"][0], name);
        assert_eq!((&h["epoch"]["half"], &h["epoch"]["cycles"]), (&json!(half), &json!(cycles)), "{period} {epoch}");
        assert_eq!(harmonic(&s["objects"][0], "P")["epoch"]["half"], Value::Null);
    }
    // At 2P there is no transit between two of the catalogue.
    let v = ask(&f, seen(1, 20.0, 2045.0));
    let [_, period, both, undecided] = lists(&v["sources"]["planets"]);
    assert_eq!((period, both.len(), undecided.len()), (vec!["A b"], 0, 0));
}

#[test]
fn a_phase_that_means_nothing() {
    // 1000 cycles of 10 days with an error of 0.01 days: 10 days, the whole period.
    let lost = json!({"pl_orbpererr1": "0.01", "pl_orbpererr2": "-0.01", "pl_tranmid": "2449000.0"});
    let f = copies("lost", &[planet("A b", 1, lost)], &[]);
    for epoch in [2000.0, 2003.0, 2005.0] {
        let v = ask(&f, seen(1, 10.0, epoch));
        let s = &v["sources"]["planets"];
        assert_eq!(lists(s), [vec!["A b"], vec!["A b"], vec![], vec!["A b"]], "neither match nor mismatch");
        let e = &harmonic(&s["objects"][0], "P")["epoch"];
        assert_eq!((&e["result"], &e["phase_lost"]), (&json!("undetermined"), &json!(true)));
        assert!((e["error_days"].as_f64().unwrap() - 10.0).abs() < 0.02, "{e}");
        assert_eq!(harmonic(&s["objects"][0], "P/2")["epoch"]["half"], Value::Null);
    }
}

#[test]
fn what_is_missing() {
    let (no_period, no_epoch) = (json!({"pl_orbper": ""}), json!({"pl_tranmid": ""}));
    let no_errors = json!({"pl_orbpererr1": "", "pl_orbpererr2": "", "pl_tranmiderr1": "0.0", "pl_tranmiderr2": "0"});
    let limit = json!({"pl_orbperlim": "-1", "pl_tranmidlim": "1"});
    let f = copies(
        "missing",
        &[],
        &[
            toi("1.01", 1, "PC", no_period.clone()),
            toi("2.01", 2, "PC", no_epoch.clone()),
            toi("3.01", 3, "PC", no_errors),
            toi("4.01", 4, "PC", limit),
            toi("5.01", 5, "PC", json!({})),
            toi("6.01", 6, "PC", json!({"pl_tranmid": "2000.5"})),
        ],
    );
    let get = |q: Value| ask(&f, q)["sources"]["toi"].clone();
    let notes = |v: &Value| v["objects"][0]["notes"].clone();

    // One transit, folded with the period that was observed. No period agrees, because there is none.
    let v = get(seen(1, 7.0, 2070.0));
    let h = &v["objects"][0]["comparison"];
    assert_eq!((h.as_array().unwrap().len(), &h[0]["period"]), (1, &Value::Null));
    assert_eq!(
        (&h[0]["epoch"]["result"], &h[0]["epoch"]["folded_with"]),
        (&json!("agrees"), &json!("observed_period"))
    );
    assert_eq!(lists(&v), [vec!["1.01"], vec![], vec![], vec!["1.01"]]);
    assert_eq!(notes(&v)[0], "period_missing");
    assert_eq!(lists(&get(seen(1, 7.0, 2073.0)))[3].len(), 0, "the epoch speaks against it");

    let v = get(seen(2, 10.0, 2070.0));
    assert_eq!(lists(&v), [vec!["2.01"], vec!["2.01"], vec![], vec!["2.01"]]);
    assert_eq!((&harmonic(&v["objects"][0], "P")["epoch"], notes(&v)), (&Value::Null, json!(["epoch_missing"])));

    // Assumed: 1e-4 of the period, and 0.01 days.
    let v = get(seen(3, 10.0, 2100.0));
    assert_eq!(notes(&v), json!(["period_error_assumed", "epoch_error_assumed", "epoch_system_not_exact"]));
    let e = harmonic(&v["objects"][0], "P")["epoch"]["error_days"].as_f64().unwrap();
    assert!((e - (0.01_f64.powi(2) * 2.0 + 0.001_f64.powi(2) + (69.184_f64 / 86400.0).powi(2)).sqrt()).abs() < 1e-9);
    assert_eq!(v["objects"][0]["period"]["error_up_days"], Value::Null, "the original says that it had none");

    let v = get(seen(4, 10.0, 2100.0));
    assert_eq!(lists(&v), [vec!["4.01"], vec![], vec![], vec!["4.01"]], "a limit is not a value");
    assert_eq!(notes(&v), json!(["period_is_a_limit", "epoch_is_a_limit"]));
    assert_eq!(notes(&get(seen(6, 10.0, 2100.0))), json!(["epoch_is_not_a_julian_date"]));

    // Now it is the caller who has only one transit, or nothing at all.
    let one = |tic: u64, epoch: f64| get(json!({"id": "", "tic": tic, "epoch": epoch, "epoch_system": "BTJD"}));
    let v = one(5, 2070.001);
    assert_eq!(lists(&v), [vec!["5.01"], vec![], vec![], vec!["5.01"]]);
    assert_eq!(v["objects"][0]["comparison"][0]["epoch"]["result"], "agrees");
    assert_eq!(lists(&one(5, 2075.0))[3].len(), 0);
    // Two single transits: the same one, or perhaps another of the same planet.
    assert_eq!(one(1, 2000.001)["objects"][0]["comparison"][0]["epoch"]["result"], "agrees");
    let v = one(1, 2900.0);
    let e = &v["objects"][0]["comparison"][0]["epoch"];
    assert_eq!(
        (&e["result"], &e["step_days"], &e["difference_days"]),
        (&json!("undetermined"), &Value::Null, &json!(900.0))
    );
    let v = get(json!({"id": "", "tic": 5}));
    assert_eq!(lists(&v), [vec!["5.01"], vec![], vec![], vec!["5.01"]]);
}

#[test]
fn every_time_system() {
    let f = copies("systems", &[planet("A b", 1, json!({}))], &[]);
    let (utc, sun, light) = (69.184 / 86400.0, 4.0 / 86400.0, 503.0 / 86400.0);
    for (system, zero, shift, doubt) in [
        ("BTJD", 0.0, 0.0, 0.0),
        ("BJD_TDB", 2457000.0, 0.0, 0.0),
        ("BJD_UTC", 2457000.0, utc, 0.0),
        ("HJD_TDB", 2457000.0, 0.0, sun),
        ("HJD_UTC", 2457000.0, utc, sun),
        ("JD_UTC", 2457000.0, utc, light),
        ("BJD", 2457000.0, 0.0, utc),
        ("HJD", 2457000.0, 0.0, utc + sun),
        ("JD", 2457000.0, 0.0, utc + light),
    ] {
        let q = |epoch: f64| with(seen(1, 10.0, epoch), json!({"epoch_system": system}));
        let v = ask(&f, q(zero + 2050.0));
        let e = &v["request"]["epoch"];
        assert_eq!((&e["system"], &e["value"]), (&json!(system), &json!(zero + 2050.0)));
        assert!(close(&e["shift_days"], shift) && close(&e["system_error_days"], doubt), "{e}");
        assert!(close(&e["btjd"], 2050.0 + shift) && close(&e["bjd_tdb"], 2459050.0 + shift), "{e}");
        let exact = shift == 0.0 && doubt == 0.0;
        assert_eq!(v["request"]["notes"], if exact { json!([]) } else { json!(["epoch_system_not_exact"]) });
        let d = &harmonic(&v["sources"]["planets"]["objects"][0], "P")["epoch"];
        assert!(close(&d["difference_days"], shift), "{d}");
        let error = (0.001_f64.powi(2) * 2.0 + 0.00005_f64.powi(2) + doubt * doubt).sqrt();
        assert!(close(&d["error_days"], error), "{d}");
        // The number of the other family is refused, never understood.
        let other = if zero == 0.0 { 2459050.0 } else { 2050.0 };
        let (_, v) = ask_with(&f, &[], &[q(other)]);
        assert!(v[0]["error"].as_str().unwrap().contains("another system"), "{}", v[0]);
    }
    // The archive writes them in its own way.
    let labels = ["BJD-TDB", "BJD/TDB", "BJD-UTC", "UTC-BJD", "HJD", "JD", ""];
    let rows: Vec<_> =
        labels.iter().enumerate().map(|(n, s)| planet(&format!("P{n}"), 1, json!({"pl_tsystemref": s}))).collect();
    let f = copies("labels", &rows, &[]);
    let v = ask(&f, seen(1, 10.0, 2050.0));
    for (o, (system, shift, doubt)) in v["sources"]["planets"]["objects"].as_array().unwrap().iter().zip([
        ("BJD-TDB", 0.0, 0.0),
        ("BJD/TDB", 0.0, 0.0),
        ("BJD-UTC", utc, 0.0),
        ("UTC-BJD", utc, 0.0),
        ("HJD", 0.0, utc + sun),
        ("JD", 0.0, utc + light),
        ("not given", 0.0, utc + light),
    ]) {
        let e = &o["epoch"];
        assert_eq!((&e["system"], &e["value"]), (&json!(system), &json!("2459000.0")));
        assert!(close(&e["shift_days"], shift) && close(&e["system_error_days"], doubt), "{e}");
    }
}

#[test]
fn errors_that_are_not_symmetric() {
    let lopsided = json!({"pl_tranmiderr1": "0.03", "pl_tranmiderr2": "-0.002", "pl_orbpererr1": "0.0001",
        "pl_orbpererr2": "-0.001"});
    let f = copies("lopsided", &[planet("A b", 1, lopsided)], &[]);
    let error = |epoch: f64| {
        let v = ask(&f, seen(1, 10.0, epoch));
        let e = &harmonic(&v["sources"]["planets"]["objects"][0], "P")["epoch"];
        (e["error_days"].as_f64().unwrap(), e["cycles"].as_f64().unwrap())
    };
    let sum = |a: f64, b: f64| (a * a + b * b + 1e-6).sqrt();
    // Seen after the expected transit: that one can be late if its epoch is, and its period is longer (or, going
    // back in time, shorter).
    for (epoch, cycles, expected) in [
        (2100.02, 10.0, sum(0.03, 0.001)),
        (2099.98, 10.0, sum(0.002, 0.01)),
        (1900.02, -10.0, sum(0.03, 0.01)),
        (1899.98, -10.0, sum(0.002, 0.001)),
    ] {
        let (e, n) = error(epoch);
        assert!((e - expected).abs() < 1e-9 && n == cycles, "{epoch}: {e} {n}, expected {expected}");
    }
}

#[test]
fn dispositions_and_neighbours() {
    let codes = ["PC", "CP", "KP", "APC", "FP", "FA", ""];
    let mut rows: Vec<_> =
        codes.iter().enumerate().map(|(n, c)| toi(&format!("1.0{}", n + 1), 1, c, json!({}))).collect();
    // 20" to the north, and 100".
    rows.push(toi("2.01", 2, "FP", json!({"dec": 10.0 + 20.0 / 3600.0})));
    rows.push(toi("3.01", 3, "PC", json!({"dec": 10.0 + 100.0 / 3600.0})));
    let nameless = planet("N b", 9, json!({"tic_id": "", "pl_tranmid": ""}));
    let f = copies("codes", &[planet("A b", 1, json!({"pl_controv_flag": 1})), nameless], &rows);
    let v = ask(&f, seen(1, 10.0, 2050.0));
    let s = &v["sources"]["toi"];
    let got: Vec<_> = s["objects"].as_array().unwrap().iter().map(|o| o["disposition"].clone()).collect();
    let text = |n: usize| (got[n]["code"].clone(), got[n]["meaning"].as_str().unwrap().to_string());
    assert_eq!(text(4), (json!("FP"), "false positive".into()));
    assert_eq!(text(5), (json!("FA"), "false alarm".into()));
    assert_eq!(text(6), (Value::Null, "none given".into()));
    assert_eq!(lists(s)[2].len(), 7, "a false positive that agrees is evidence too: all of them are given");
    assert_eq!(s["neighbours"], Value::Null, "not asked");
    assert_eq!(v["sources"]["planets"]["objects"][0]["controversial"], true);

    let near = |more: Value| ask(&f, with(with(seen(1, 10.0, 2050.0), json!({"ra": 100, "dec": 10})), more));
    let v = near(json!({}));
    let s = &v["sources"]["toi"];
    let n = s["neighbours"].as_array().unwrap();
    assert_eq!((n.len(), &n[0]["key"], &n[0]["tic"]), (1, &json!("2.01"), &json!(2)));
    assert!((n[0]["separation_arcsec"].as_f64().unwrap() - 20.0).abs() < 1e-6);
    assert_eq!(harmonic(&n[0], "P")["epoch"]["result"], "agrees");
    assert!(lists(s).iter().all(|l| !l.contains(&"2.01")), "a neighbour is never in the lists of the TIC");
    // Without a TIC it cannot be known whether it is the same star.
    let n = &v["sources"]["planets"]["neighbours"];
    assert_eq!((&n[0]["key"], &n[0]["tic"]), (&json!("N b"), &Value::Null));
    assert_eq!(near(json!({"radius_arcsec": 100.1}))["sources"]["toi"]["neighbours"].as_array().unwrap().len(), 2);
    // An unknown TIC next to a known object is still absent.
    let v = ask(&f, json!({"id": "", "tic": 77, "ra": 100, "dec": 10}));
    assert_eq!(v["sources"]["toi"]["status"], "absent");
    assert_eq!(v["sources"]["toi"]["neighbours"].as_array().unwrap().len(), 8);
    let (head, _) = ask_with(&f, &[], &[]);
    let p = &head["sources"]["planets"];
    assert_eq!((&p["objects"], &p["objects_without_tic"]), (&json!(2), &json!(1)));
}

#[test]
fn bad_lines_stay_alone() {
    let f = copies("bad", &[planet("A b", 1, json!({}))], &[toi("1.01", 1, "PC", json!({}))]);
    let ok = seen(1, 10.0, 2050.0);
    let change = |more: Value| with(ok.clone(), more).to_string();
    let bad = [
        "".to_string(),
        "not json".into(),
        r#"{"id":"x","tic":1,"period_days":NaN}"#.into(),
        r#"{"id":"x","tic":1,"period_days":1e999}"#.into(),
        change(json!({"tic": "TIC 1"})),
        change(json!({"tic": 0})),
        change(json!({"tic": -1})),
        change(json!({"tic": 1.5})),
        change(json!({"tic": 1e12 as u64})),
        change(json!({"tic": null})),
        change(json!({"period_days": 0})),
        change(json!({"period_days": -10})),
        change(json!({"period_days": 1e6})),
        change(json!({"period_error_days": -1e-5})),
        change(json!({"period_error_days": 0})),
        change(json!({"period_error_days": 11})),
        change(json!({"period_days": null})),
        change(json!({"epoch_system": null})),
        change(json!({"epoch_system": "bjd"})),
        change(json!({"epoch_system": "MJD"})),
        change(json!({"epoch": null})),
        change(json!({"epoch": -60000})),
        change(json!({"epoch_error_days": 0})),
        change(json!({"duration_hours": -3})),
        change(json!({"duration_hours": 241})),
        change(json!({"duration_error_hours": 1})),
        change(json!({"ra": 10})),
        change(json!({"ra": 400, "dec": 0})),
        change(json!({"radius_arcsec": 10})),
        change(json!({"ra": 0, "dec": 0, "radius_arcsec": 7201})),
        change(json!({"period": 10})),
    ];
    let mut input = String::new();
    for b in &bad {
        input += &format!("{b}\n{ok}\n");
    }
    input += ok.to_string().as_str();
    let (code, v, _) = feed(command(&f.0, &[]), input.as_bytes());
    assert_eq!((code, v.len()), (Some(0), 2 + 2 * bad.len()));
    for (n, r) in v[1..].iter().enumerate() {
        assert_eq!(r["line"], n + 1);
        let s = &r["sources"]["toi"];
        if n % 2 == 0 && n < 2 * bad.len() {
            assert!(r["error"].is_string() && r["request"].is_null(), "{}", bad[n / 2]);
            assert_eq!((&s["status"], &s["problems"]), (&json!("error"), &json!(["bad_request"])));
            assert_eq!(r["id"], if n / 2 < 4 { Value::Null } else { json!("x") }, "{}", bad[n / 2]);
        } else {
            assert_eq!((&r["error"], &s["status"], &r["id"]), (&Value::Null, &json!("listed"), &json!("x")));
        }
    }
    let no_system = v[1 + 2 * 17]["error"].as_str().unwrap();
    assert!(no_system.contains("never guessed"), "{no_system}");
}

#[test]
fn one_by_one_or_together() {
    let planets: Vec<_> =
        (0..30).map(|n| planet(&format!("P{n}"), n % 11, json!({"pl_orbper": 1.5 + n as f64 / 7.0}))).collect();
    let f = copies("together", &planets, &[toi("1.01", 1, "PC", json!({}))]);
    // The ids repeat, and all are different requests.
    let asked: Vec<_> = (0..60)
        .map(|n| {
            with(seen(n % 13 + 1, 1.5 + n as f64 / 9.0, 1500.3 + n as f64), json!({"id": format!("é\"{}", n % 5)}))
        })
        .collect();
    let (_, all) = ask_with(&f, &[], &asked);
    for (n, (q, r)) in asked.iter().zip(&all).enumerate() {
        assert_eq!((&r["line"], &r["id"]), (&json!(n + 1), &q["id"]));
        if n % 6 == 0 {
            let mut one = ask(&f, q.clone());
            one["line"] = json!(n + 1);
            assert_eq!(&one, r);
        }
    }
}

#[test]
fn what_each_copy_may_claim() {
    let f = copies("states", &[planet("A b", 1, json!({}))], &[toi("1.01", 1, "PC", json!({}))]);
    let c = f.open();
    let now = Utc::now();
    let set = |k: &str, t: DateTime<Utc>| store::set_meta(&c, k, &t.to_rfc3339()).unwrap();
    let check = |args: &[&str], source: &str, status: &str, problems: Value| {
        let (head, v) = ask_with(&f, args, &[seen(1, 10.0, 2050.0), seen(2, 10.0, 2050.0)]);
        let s = |n: usize| &v[n]["sources"][source];
        assert_eq!((&s(0)["status"], &s(0)["problems"]), (&json!("listed"), &problems), "whatever the copy");
        assert_eq!((&s(1)["status"], &s(1)["problems"]), (&json!(status), &problems));
        assert_eq!(head["sources"][source]["status_if_not_listed"], status);
        head["sources"][source].clone()
    };
    check(&[], "planets", "absent", json!([]));
    let need = |s: &str, t: DateTime<Utc>| format!("{s}={}", t.to_rfc3339().replace("+00:00", "Z"));
    let late = need("toi", now);
    check(&["--need", &late], "toi", "incomplete", json!(["before_required_cutoff"]));
    check(&["--need", &late], "planets", "absent", json!([]));

    // Astrocrab 0.6.0 renews its own list with this very statement, and knows nothing of the new tables.
    for name in ["A b", "New b"] {
        c.execute("INSERT OR REPLACE INTO local VALUES('exoplanets',?1,?1,1.0,2.0,'Transit','2026')", [name]).unwrap();
    }
    set("exoplanets_until", now);
    let s = check(&[], "planets", "incomplete", json!(["out_of_step"]));
    assert_eq!(s["local_match_exoplanets"]["planets_missing_here"], 1);
    check(&[], "toi", "absent", json!([]));
    set("exoplanets_until", now - TimeDelta::days(2));
    check(&[], "planets", "absent", json!([]));

    set("toi_until", now - TimeDelta::days(31));
    check(&["--need", &late], "toi", "stale", json!(["stale", "before_required_cutoff"]));
    set("toi_until", now + TimeDelta::hours(5));
    check(&[], "toi", "error", json!(["cutoff_in_the_future"]));
    c.execute("DELETE FROM meta WHERE key='toi_until'", []).unwrap();
    check(&[], "toi", "error", json!(["no_copy"]));
    for wrong in [&["--need", "tns=2026-01-01T00:00:00Z"][..], &["--sigmas", "0"], &["--period-tolerance", "NaN"]] {
        assert_eq!(feed(command(&f.0, wrong), b"").0, Some(2), "{wrong:?}");
    }
}

#[test]
fn a_base_without_these_tables() {
    let f = Folder::new("old");
    let c = f.open();
    c.execute("INSERT INTO local VALUES('exoplanets','A b','A b',1.0,2.0,'Transit','2026')", []).unwrap();
    store::set_meta(&c, "exoplanets_until", &Utc::now().to_rfc3339()).unwrap();
    drop(c);
    let before = f.files();
    let (head, v) = ask_with(&f, &[], &[seen(1, 10.0, 2050.0)]);
    for s in ["planets", "toi"] {
        assert_eq!(
            (&v[0]["sources"][s]["status"], &v[0]["sources"][s]["problems"]),
            (&json!("error"), &json!(["no_copy"]))
        );
        assert_eq!(head["sources"][s]["rows"], 0);
    }
    let mut old = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    old.args(["local", "match"]).env("ASTROCRAB_DATA", &f.0);
    let (code, v, _) = feed(old, b"{\"id\":\"a\",\"ra\":1,\"dec\":2}\n");
    assert_eq!((code, &v[1]["sources"]["exoplanets"]["status"]), (Some(0), &json!("found")));
    assert!(f.files() == before);

    let missing = f.0.join("not here");
    let (code, v, e) = feed(command(&missing, &[]), b"{}\n");
    assert!(code == Some(1) && v.is_empty() && e.contains("no local copies") && !missing.exists(), "{e}");
}

#[test]
fn a_bad_download_leaves_the_previous_copy() {
    let f = copies("cut", &[planet("A b", 1, json!({}))], &[toi("1.01", 1, "PC", json!({}))]);
    let mut c = f.open();
    let before = ask_with(&f, &[], &[]).0["sources"].clone();
    let good = csv(&PLANETS, &[planet("B b", 1, json!({})), planet("C b", 2, json!({}))]);
    let text = String::from_utf8(good.clone()).unwrap();
    let mut fails = |body: &[u8], minimum: usize, why: &str| {
        let e = PLANETS.import(&mut c, body, Utc::now(), minimum).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!(ask_with(&f, &[], &[]).0["sources"], before);
    };
    fails(&good, 3, "only 2 objects");
    fails(&good[..good.len() - 1], 0, "cut");
    fails(&good[..good.len() - 40], 0, "cut");
    fails(format!("{}\n", &text[..text.len() - 40]).as_bytes(), 0, "");
    fails(b"", 0, "cut");
    fails(b"<html>Service unavailable</html>\n", 0, "missing column");
    fails(text.replace("tic_id", "tic").as_bytes(), 0, "missing column tic_id");
    fails(text.replace("TIC 1", "Gaia 1").as_bytes(), 0, "tic");
    fails(text.replace("10.0,", "ten,").as_bytes(), 0, "period");
    fails(text.replace("10.0,", "NaN,").as_bytes(), 0, "period");
    fails(text.replace(",100,10,", ",100,95,").as_bytes(), 0, "out of range");
    // The names must be different: many solutions of a few planets are not a whole table.
    fails(&csv(&PLANETS, &vec![planet("B b", 1, json!({})); 9]), 2, "only 1 objects");
    PLANETS.import(&mut c, &good, Utc::now(), 2).unwrap();
    let after = ask_with(&f, &[], &[]).0["sources"].clone();
    assert!(after["planets"]["objects"] == 2 && after["planets"]["fingerprint"] != before["planets"]["fingerprint"]);
    assert_eq!(after["toi"], before["toi"]);
}

#[test]
fn several_solutions_of_a_planet() {
    let paper = |name: &str, more: Value| {
        let link = format!("<a refstr=X href=https://a.org/{name} target=ref>{name}</a>");
        planet("A b", 1, with(json!({"pl_refname": link, "default_flag": 0}), more))
    };
    let shown = |name: &str, rows: &[Value]| {
        let v = ask(&copies(name, rows, &[]), seen(1, 10.0, 2050.0));
        v["sources"]["planets"]["objects"].as_array().unwrap().to_vec()
    };
    // The default one has no epoch, and mixing papers is what `pscomppars` does. The latest with both is shown.
    let rows = [
        paper("Default", json!({"default_flag": 1, "pl_tranmid": ""})),
        paper("Old", json!({"pl_pubdate": "2019-01", "pl_tranmid": "2459003.0"})),
        paper("New", json!({"pl_pubdate": "2024-05"})),
        paper("Project", json!({"pl_pubdate": "2025-01", "soltype": "Kepler Project Candidate (q1_q8_koi)"})),
    ];
    let v = shown("solutions", &rows);
    assert_eq!(v.len(), 1, "one object, however many papers");
    assert_eq!((&v[0]["reference"], &v[0]["reference_url"]), (&json!("New"), &json!("https://a.org/New")));
    assert_eq!(v[0]["default_solution"], false);
    assert_eq!(v[0]["other_solutions"], json!({"count": 3, "agree_in_period": 3, "agree_in_period_and_epoch": 1}));
    let whole =
        shown("solutions2", &[paper("New", json!({"pl_pubdate": "2024-05"})), paper("D", json!({"default_flag": 1}))]);
    assert_eq!((&whole[0]["reference"], &whole[0]["default_solution"]), (&json!("D"), &json!(true)));
}

#[test]
fn the_recorded_tables() {
    let f = Folder::new("recorded");
    let mut c = f.open();
    let sample = |n: &str| std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples").join(n)).unwrap();
    PLANETS.import(&mut c, &sample("transits_ps.csv"), Utc::now(), 9).unwrap();
    TOI.import(&mut c, &sample("transits_toi.csv"), Utc::now(), 7).unwrap();
    drop(c);
    // WASP-95 b, also TOI-105.01, seven years later.
    let v = ask(&f, seen(144065872, 2.1846669, 3904.4127));
    assert_eq!(lists(&v["sources"]["planets"])[2], ["WASP-95 b"]);
    assert_eq!(lists(&v["sources"]["toi"])[2], ["105.01"]);
    let toi = &v["sources"]["toi"]["objects"][0];
    assert_eq!((&toi["epoch"]["value"], &toi["epoch"]["system"]), (&json!("2460904.4126750"), &json!("BJD")));
    // Four planets around TOI-700, and one that is asked for.
    let v = ask(&f, json!({"id": "", "tic": 150428135, "period_days": 37.42}));
    assert_eq!(lists(&v["sources"]["planets"])[0].len(), 4);
    assert_eq!(lists(&v["sources"]["planets"])[1], ["TOI-700 d"]);
    let v = ask(&f, json!({"id": "", "tic": 384549882}));
    assert_eq!(v["sources"]["toi"]["objects"][0]["disposition"]["code"], "FP");
}

#[test]
fn against_exact_decimals() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/transits_exact.csv"))
        .unwrap();
    let rows: Vec<Vec<String>> = text.lines().skip(1).map(|l| l.split(',').map(str::to_string).collect()).collect();
    let planets: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(n, r)| {
            let minus = |s: &str| format!("-{s}");
            planet(
                &format!("P{n}"),
                n as u64 + 1,
                json!({"pl_orbper": r[0], "pl_orbpererr1": r[1], "pl_orbpererr2": minus(&r[1]), "pl_tranmid": r[2],
                    "pl_tranmiderr1": r[3], "pl_tranmiderr2": minus(&r[3])}),
            )
        })
        .collect();
    let f = copies("exact", &planets, &[]);
    let number = |s: &str| s.parse::<f64>().unwrap();
    let asked: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(n, r)| {
            json!({"id": "", "tic": n + 1, "period_days": number(&r[4]), "epoch": number(&r[5]),
                "epoch_system": "BTJD", "epoch_error_days": number(&r[6])})
        })
        .collect();
    let (_, v) = ask_with(&f, &[], &asked);
    let mut worst = 0.0_f64;
    for (v, r) in v.iter().zip(&rows) {
        let ratio = number(&r[7]);
        let all = v["sources"]["planets"]["objects"][0]["comparison"].as_array().unwrap();
        let h = all.iter().find(|h| h["observed_over_catalogue"] == ratio).unwrap();
        assert_eq!(h["epoch"]["cycles"].as_f64().unwrap(), number(&r[8]));
        for (got, exact) in [
            (&h["epoch"]["difference_days"], &r[9]),
            (&h["epoch"]["error_days"], &r[10]),
            (&h["period"]["relative_difference"], &r[11]),
        ] {
            worst = worst.max((got.as_f64().unwrap() - number(exact)).abs());
        }
    }
    println!("worst difference with exact decimals: {worst:e}");
    assert!(rows.len() == 300 && worst < 1e-11, "{worst:e}");
}

/// What Yozora does, ported word by word from the Python it pasted on 2026-12-24.
fn recover(seen_period: f64, seen_epoch: f64, p: f64, epoch: f64) -> Option<f64> {
    [1.0, 0.5, 2.0].into_iter().find(|h| {
        let step = p.min(h * p);
        (seen_period / (p * h) - 1.0).abs() <= 0.005
            && ((seen_epoch - epoch + step / 2.0).rem_euclid(step) - step / 2.0).abs() <= 0.05
    })
}

#[test]
fn against_the_reference_of_yozora() {
    let mut state = 7_u64;
    let mut random = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1_u64 << 53) as f64
    };
    // Its thresholds: no limit in phase, and nothing for the errors.
    let same = Thresholds { epoch_tolerance_phase: 0.5, sigmas: 1e-3, ..Thresholds::default() };
    let ours = Thresholds::default();
    let measure = |value: f64, error: f64| Some(Measure { value, up: error, low: error });
    let (mut equal, mut agreed, mut kinds) = (0, [0; 3], BTreeMap::<&str, usize>::new());
    for n in 0..200_000 {
        let ratio: f64 = [1.0, 0.5, 2.0][n % 3];
        let p = 0.15 * (3000.0_f64).powf(random());
        let epoch = 1300.0 - 4000.0 * random();
        let step = p * ratio.min(1.0);
        let seen_period = p * ratio * (1.0 + (random() - 0.5) * 0.014);
        let cycles = ((1300.0 + 2700.0 * random() - epoch) / step).round();
        // Half of them near an expected transit, and half anywhere.
        let off = if n % 2 == 0 { (random() - 0.5) * 0.16 } else { (random() - 0.5) * step };
        let at = epoch + cycles * step + off;
        let theirs = recover(seen_period, at, p, epoch);
        let first = |seen: Ephemeris, known: Ephemeris, t: &Thresholds| {
            let v = compare(&seen, &known, t);
            let both = v.iter().find(|h| h.both_agree()).map(|h| h.observed_over_catalogue);
            (both, v.into_iter().find(|h| h.observed_over_catalogue == ratio).unwrap())
        };

        // With errors of nothing and its own thresholds it must be the same, always.
        let tiny = 1e-12;
        let known = Ephemeris { period: measure(p, tiny), epoch: measure(epoch, tiny) };
        let seen = Ephemeris { period: measure(seen_period, tiny), epoch: measure(at, tiny) };
        let (mine, _) = first(seen, known, &same);
        assert_eq!(mine, theirs, "case {n}: {seen:?} {known:?}");
        equal += 1;
        if let Some(h) = theirs {
            agreed[[1.0, 0.5, 2.0].iter().position(|x| *x == h).unwrap()] += 1;
        }

        // With real errors and our thresholds they part, and only in these ways.
        let known = Ephemeris {
            period: measure(p, p * 10.0_f64.powf(-7.0 + 4.0 * random())),
            epoch: measure(epoch, 0.0005 + 0.005 * random()),
        };
        let seen = Ephemeris {
            period: measure(seen_period, seen_period * 10.0_f64.powf(-5.0 + 3.0 * random())),
            epoch: measure(at, 0.0005 + 0.005 * random()),
        };
        let (mine, h) = first(seen, known, &ours);
        let (period, epoch) = (h.period.clone().unwrap(), h.epoch.clone().unwrap());
        let kind = match (theirs.is_some(), mine.is_some()) {
            (true, true) | (false, false) if theirs == mine && !(mine.is_none() && h.possible()) => "the same",
            (true, false) if epoch.phase_lost => "theirs agrees, ours says that the phase is lost",
            (true, false) if epoch.result == Agreement::Differs => "theirs agrees, ours differs: short step",
            (true, false) if epoch.difference_days.abs() > epoch.tolerance_days => {
                "theirs agrees, ours cannot tell: short step"
            }
            (true, false) if epoch.result == Agreement::Undetermined => {
                "theirs agrees, ours cannot tell: error of the epoch over the tolerance"
            }
            (true, false) if period.result == Agreement::Undetermined => {
                "theirs agrees, ours cannot tell: error of the period over the tolerance"
            }
            (false, false) if epoch.phase_lost => "theirs does not, ours says that the phase is lost",
            (false, false) if epoch.result == Agreement::Undetermined => {
                "theirs does not, ours cannot tell: the epoch is within the errors"
            }
            (false, false) => "theirs does not, ours cannot tell: the period is within the errors",
            _ => panic!("case {n}: theirs {theirs:?}, ours {mine:?}: {h:?}"),
        };
        *kinds.entry(kind).or_default() += 1;
    }
    println!("{equal} equal with the same thresholds; agreements at P, P/2 and 2P: {agreed:?}\n{kinds:#?}");
    assert!(agreed.iter().all(|n| *n > 5000), "{agreed:?}");
    assert_eq!(kinds.len(), 9, "every kind of difference appears: {kinds:#?}");
}

#[test]
fn where_the_reference_misses_or_agrees_by_chance() {
    let t = Thresholds::default();
    let measure = |value: f64, error: f64| Some(Measure { value, up: error, low: error });
    let signal = |p: f64, dp: f64, e: f64| Ephemeris { period: measure(p, dp), epoch: measure(e, 0.002) };
    let at_p = |seen: &Ephemeris, known: &Ephemeris| compare(seen, known, &t)[0].clone();
    // The same planet, 700 cycles later, whose period was known to 0.0003 days: 0.21 days late.
    let (known, seen) = (signal(4.0, 0.0003, -900.0), signal(4.0003, 0.0001, -900.0 + 700.0 * 4.0003));
    assert_eq!(recover(4.0003, 1900.21, 4.0, -900.0), None, "missed");
    let h = at_p(&seen, &known);
    assert!(h.period_agrees() && h.possible() && !h.both_agree(), "{h:?}");
    // With a better period the same distance is a real difference.
    let h = at_p(&seen, &signal(4.0, 0.00001, -900.0));
    assert!(h.period_agrees() && !h.possible(), "{h:?}");
    // An agreement that says nothing: the error covers the whole period.
    let known = signal(4.0, 0.003, -900.0);
    assert_eq!(recover(4.0, 1900.0, 4.0, -900.0), Some(1.0));
    let e = at_p(&signal(4.0, 0.0001, 1900.0), &known).epoch.unwrap();
    assert!(e.phase_lost && e.result == Agreement::Undetermined, "{e:?}");
    // A step of 0.1 days: everything agrees there, and here only 1 part in 10.
    let everywhere = (0..100).filter(|n| recover(0.1, 1000.0 + *n as f64 * 0.001, 0.1, 1000.0).is_some()).count();
    let known = Ephemeris { period: measure(0.1, 1e-8), epoch: measure(1000.0, 1e-5) };
    let here = (0..100)
        .filter(|n| {
            let seen = Ephemeris { period: measure(0.1, 1e-8), epoch: measure(1000.0 + *n as f64 * 0.001, 1e-5) };
            at_p(&seen, &known).both_agree()
        })
        .count();
    assert!(everywhere == 100 && (9..=11).contains(&here), "{everywhere} {here}");
    // It takes 2457000 away whatever the system is. In UTC that is 69 s, and it is told.
    let utc = time(2_459_000.0, 0.5, "BJD_UTC").unwrap();
    assert!((utc.btjd - 2000.5 - 69.184 / 86400.0).abs() < 1e-12 && utc.shift > 0.0);
}

#[test]
fn it_touches_nothing() {
    let f = copies("untouched", &[planet("A b", 1, json!({}))], &[]);
    let q = seen(1, 10.0, 2050.0);
    let before = f.files();
    assert_eq!(before.len(), 1, "closed: only the base is left");
    ask(&f, q.clone());
    assert!(f.files() == before);
    // While somebody has it open, with data still in the log.
    let mut c = f.open();
    PLANETS.import(&mut c, &csv(&PLANETS, &[planet("B b", 1, json!({}))]), Utc::now(), 0).unwrap();
    assert!(f.files().iter().any(|(n, b)| n.ends_with("-wal") && !b.is_empty()));
    let before = f.files();
    assert_eq!(lists(&ask(&f, q)["sources"]["planets"])[0], ["B b"]);
    assert!(f.files() == before);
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
    let f = copies("network", &[planet("A b", 1, json!({}))], &[toi("1.01", 1, "PC", json!({}))]);
    let inside = |args: &[&str]| {
        let mut c = Command::new("unshare");
        c.args(["-rn", env!("CARGO_BIN_EXE_astrocrab"), "local"]).args(args).env("ASTROCRAB_DATA", &f.0);
        c
    };
    let q = seen(1, 10.0, 2050.0);
    let (code, v, _) = feed(inside(&["transits"]), q.to_string().as_bytes());
    assert_eq!((code, &v[1..]), (Some(0), &ask_with(&f, &[], std::slice::from_ref(&q)).1[..]));
    // An update that cannot connect fails, says so, and keeps what there was.
    let c = f.open();
    let old = (Utc::now() - TimeDelta::days(5)).to_rfc3339();
    for k in ["planets_until", "toi_until"] {
        store::set_meta(&c, k, &old).unwrap();
    }
    drop(c);
    let rows = |v: &Value| [v["planets"]["fingerprint"].clone(), v["toi"]["fingerprint"].clone()];
    let before = rows(&ask_with(&f, &[], &[]).0["sources"]);
    let o = inside(&["update"]).output().unwrap();
    let text = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(3), "{text}");
    assert_eq!(text.matches("last update failed").count(), 2, "{text}");
    assert_eq!(rows(&ask_with(&f, &[], &[]).0["sources"]), before);
}

#[test]
fn an_update_at_the_same_time() {
    let f = copies("writer", &[planet("A b", 1, json!({}))], &[]);
    let start = Utc::now() - TimeDelta::days(1);
    let write = |n: i64| {
        let rows: Vec<_> = (0..300).map(|k| planet(&format!("{n} {k}"), 1, json!({}))).collect();
        PLANETS.import(&mut f.open(), &csv(&PLANETS, &rows), start + TimeDelta::seconds(n), 0).unwrap();
    };
    write(0);
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| (1..).take_while(|_| !stop.load(std::sync::atomic::Ordering::Relaxed)).for_each(write));
        let mut seen = std::collections::BTreeSet::new();
        let problem = (0..40).find_map(|_| {
            let mut out = vec![];
            let q = b"{\"id\":\"\",\"tic\":1}\n";
            let r = transits::read(&f.base())
                .and_then(|x| transits::run(&x, &[], &Thresholds::default(), Utc::now(), &q[..], &mut out));
            if let Err(e) = r {
                return Some(e);
            }
            let v: Vec<Value> =
                String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            let until: DateTime<Utc> = v[0]["sources"]["planets"]["until"].as_str().unwrap().parse().unwrap();
            let n = format!("{} ", (until - start).num_seconds());
            let all = lists(&v[1]["sources"]["planets"])[0].iter().map(|k| k.to_string()).collect::<Vec<_>>();
            seen.insert(n.clone());
            (all.len() != 300 || !all.iter().all(|k| k.starts_with(&n))).then(|| format!("{} not of {n}", all.len()))
        });
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(problem, None);
        assert!(seen.len() > 1, "it was written meanwhile");
    });
    assert!(bulk::read(&f.base()).is_ok(), "and `local match` still reads the same base");
}
