//! `astrocrab identify` and the reports, on real and synthetic FITS, with no network. A case that needs the services
//! uses a saved real answer (`tests/samples/identify_d6_answer.json`) or services that cannot be reached.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SKY: &str = "site/sky.fits";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("identify-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .arg("identify")
        .args(args)
        // Whatever the reader's computer says, no data folder of theirs is touched
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap()
}

fn json_of(args: &[&str]) -> Value {
    let mut a = args.to_vec();
    a.push("--json");
    let r = run(&a);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    serde_json::from_slice(&r.stdout).unwrap()
}

fn text(r: &Output) -> String {
    String::from_utf8_lossy(&r.stderr).to_string()
}

#[test]
fn thread_budget_preserves_the_measured_source_and_wcs() {
    let at = |n: &str| json_of(&[SKY, "--pixel", "50", "35", "--threads", n, "--offline"]);
    let (a, b) = (at("1"), at("4"));
    assert!(a["measurement"].is_object(), "{a:#}");
    for key in ["measurement", "image", "query"] {
        assert_eq!(a[key], b[key], "{key}");
    }
    let bad = run(&[SKY, "--pixel", "50", "35", "--threads", "0", "--offline"]);
    assert!(!bad.status.success() && text(&bad).contains("--threads"));
}

/// A FITS file with a TAN image: noise, stars at known places, and the extra header cards given.
fn fits(dir: &Path, name: &str, size: usize, stars: &[(f64, f64, f64)], cards: &[String]) -> String {
    let mut seed = 12345u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut pixels = vec![0f32; size * size];
    for v in pixels.iter_mut() {
        let (a, b) = (next(), next());
        *v = (100.0 + (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32;
    }
    let sigma = 4.0 / 2.355;
    for &(sx, sy, amp) in stars {
        for y in 0..size {
            for x in 0..size {
                let r2 = (x as f64 + 1.0 - sx).powi(2) + (y as f64 + 1.0 - sy).powi(2);
                if r2 < 400.0 {
                    pixels[y * size + x] += (amp * (-r2 / (2.0 * sigma * sigma)).exp()) as f32;
                }
            }
        }
    }
    let mut header: Vec<String> = vec![
        "SIMPLE  =                    T".into(),
        "BITPIX  =                  -32".into(),
        "NAXIS   =                    2".into(),
        format!("NAXIS1  = {size:>20}"),
        format!("NAXIS2  = {size:>20}"),
    ];
    header.extend(cards.iter().cloned());
    header.push("END".into());
    let mut bytes = vec![];
    for card in &header {
        bytes.extend(format!("{card:<80}").bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(b' ');
    }
    for v in &pixels {
        bytes.extend(v.to_be_bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(0);
    }
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.display().to_string()
}

fn wcs() -> Vec<String> {
    let c = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    vec![
        c("CTYPE1", "'RA---TAN'"),
        c("CTYPE2", "'DEC--TAN'"),
        c("CRVAL1", "150.0"),
        c("CRVAL2", "2.0"),
        c("CRPIX1", "100.5"),
        c("CRPIX2", "100.5"),
        c("CD1_1", "-0.0001"),
        c("CD1_2", "0.0"),
        c("CD2_1", "0.0"),
        c("CD2_2", "0.0001"),
    ]
}

const STARS: [(f64, f64, f64); 8] = [
    (30.2, 40.7, 300.0),
    (160.4, 35.1, 400.0),
    (50.6, 150.3, 350.0),
    (170.9, 170.2, 500.0),
    (20.5, 100.4, 250.0),
    (120.7, 60.9, 450.0),
    (80.2, 20.4, 300.0),
    (140.1, 120.8, 350.0),
];

// ---------------------------------------------------------------------------------------------------------------------
// The published example

#[test]
fn d6_of_the_web_image_is_found_and_the_click_is_not_the_centre() {
    let d = json_of(&[SKY, "--pixel", "50", "35", "--offline"]);
    let m = &d["measurement"];
    assert_eq!(m["status"], "single");
    let s = &m["source"];
    // `astrocrab detect` says x 50.263, y 34.660, RA 150.1056981, Dec +2.1931705
    assert!((s["x"].as_f64().unwrap() - 50.263).abs() < 0.1 && (s["y"].as_f64().unwrap() - 34.660).abs() < 0.1);
    assert!(
        (s["ra"].as_f64().unwrap() - 150.1056981).abs() < 2e-7 && (s["dec"].as_f64().unwrap() - 2.1931705).abs() < 2e-7
    );
    assert_eq!(s["name"], "d6");
    // The pixel that was given is another place from the centre, and both are in the report.
    let clicked = (d["request"]["sky"]["ra"].as_f64().unwrap(), d["request"]["sky"]["dec"].as_f64().unwrap());
    assert!((clicked.0 - 150.1056981).abs() > 1e-5);
    assert!((s["offset_pixels"].as_f64().unwrap() - 0.43).abs() < 0.02);
    assert_eq!(d["query"]["basis"], "measured");
    assert!(d["image"]["date"]["utc"].is_null(), "the image has no date");
    assert!(d["query"]["solar_system"].as_str().unwrap().starts_with("not asked"));
    assert_eq!(d["sky"]["status"], "not_asked");
    assert_eq!(d["analysis"]["verdict"]["value"], "not_asked");
    assert!(d["image"]["wcs"]["roundtrip_pixels"].as_f64().unwrap() < 1e-6);
    assert_eq!(d["image"]["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn the_first_pixel_can_be_zero_or_one() {
    let one = json_of(&[SKY, "--pixel", "50", "35", "--offline"]);
    let zero = json_of(&[SKY, "--pixel", "49", "34", "--origin", "0", "--offline"]);
    assert_eq!(one["request"]["fits"], zero["request"]["fits"]);
    assert_eq!(one["request"]["sky"], zero["request"]["sky"]);
    // The first pixel of a FITS file is at its centre 1,1
    let first = json_of(&[SKY, "--pixel", "1", "1", "--offline"]);
    assert!(first["request"]["warnings"][0].as_str().unwrap().contains("edge"));
    let r = run(&[SKY, "--pixel", "0", "0", "--offline"]);
    assert!(!r.status.success() && text(&r).contains("outside the image"), "{}", text(&r));
    assert!(run(&[SKY, "--pixel", "0", "0", "--origin", "0", "--offline"]).status.success());
}

#[test]
fn bad_pixels_fail_before_any_work() {
    for args in [["300", "10"], ["10", "256.6"], ["nan", "10"], ["-3", "10"]] {
        let r = run(&[SKY, "--pixel", args[0], args[1]]);
        assert_eq!(r.status.code(), Some(1), "{args:?}");
        let e = text(&r);
        assert!(e.contains("outside the image") || e.contains("not a number") || e.contains("invalid"), "{e}");
    }
    let r = run(&["site/nothing.fits", "--pixel", "1", "1"]);
    assert!(!r.status.success());
}

#[test]
fn a_pixel_without_a_source_is_none_and_is_asked_as_given() {
    let d = json_of(&[SKY, "--pixel", "10", "245", "--offline", "--search", "2"]);
    assert_eq!(d["measurement"]["status"], "none");
    assert!(d["measurement"]["source"].is_null());
    assert_eq!(d["query"]["basis"], "requested_pixel");
    assert!(d["measurement"]["summary"].as_str().unwrap().contains("not that nothing exists"));
}

#[test]
fn several_sources_are_listed_and_none_is_chosen() {
    let d = json_of(&[SKY, "--pixel", "100", "40", "--offline", "--search", "50"]);
    assert_eq!(d["measurement"]["status"], "multiple");
    assert!(d["measurement"]["candidates"].as_array().unwrap().len() >= 2);
    assert!(d["measurement"]["source"].is_null());
    assert_eq!(d["query"]["basis"], "requested_pixel");
}

// ---------------------------------------------------------------------------------------------------------------------
// Synthetic images with a known truth

#[test]
fn an_injected_star_is_recovered_inside_a_tenth_of_a_pixel() {
    let dir = scratch("injected");
    let mut stars = STARS.to_vec();
    stars.push((100.37, 80.62, 600.0));
    let path = fits(&dir, "a.fits", 200, &stars, &wcs());
    let d = json_of(&[&path, "--pixel", "100", "81", "--offline"]);
    let s = &d["measurement"]["source"];
    assert_eq!(d["measurement"]["status"], "single", "{}", d["measurement"]["summary"]);
    assert!((s["x"].as_f64().unwrap() - 100.37).abs() < 0.1 && (s["y"].as_f64().unwrap() - 80.62).abs() < 0.1, "{s}");
    // The measured position is where the WCS puts that pixel: 0.0001 degrees per pixel on both axes
    let truth = (150.0 + (100.5 - 100.37) * 0.0001 / 2.0f64.to_radians().cos(), 2.0 + (80.62 - 100.5) * 0.0001);
    assert!((s["ra"].as_f64().unwrap() - truth.0).abs() < 2e-5 && (s["dec"].as_f64().unwrap() - truth.1).abs() < 2e-5);
    assert!(s["error_pixels"].as_f64().unwrap() < 0.1);
    // Not the whole image: a window, and the report says so
    assert!(d["image"]["date"]["utc"].is_null());
}

#[test]
fn a_date_in_the_header_is_used_and_said_where_from() {
    let dir = scratch("dated");
    let mut cards = wcs();
    cards.push(format!("{:<8}= {:>20}", "DATE-OBS", "'2024-05-06T01:02:03'"));
    cards.push(format!("{:<8}= {:>20}", "EXPTIME", "60.0"));
    cards.push(format!("{:<8}= {:>20}", "OBSCODE", "'I41'"));
    let path = fits(&dir, "d.fits", 200, &STARS, &cards);
    let d = json_of(&[&path, "--pixel", "120", "61", "--offline"]);
    assert_eq!(d["image"]["date"]["utc"], "2024-05-06T01:02:33.000Z");
    assert_eq!(d["image"]["date"]["source"], "DATE-OBS");
    assert_eq!(d["image"]["date"]["meaning"], "middle of the exposure");
    assert!(d["query"]["observatory"].as_str().unwrap().starts_with("I41 (header OBSCODE"));
    assert_eq!(d["query"]["solar_system"], "not asked: --offline", "nothing is asked offline, whatever the date");
    // A date given by the user wins over none
    let path = fits(&dir, "n.fits", 200, &STARS, &wcs());
    let d = json_of(&[&path, "--pixel", "120", "61", "--offline", "--date", "2024-01-02T03:04:05Z"]);
    assert!(d["query"]["date_source"].as_str().unwrap().starts_with("supplied with --date"));
    assert_eq!(d["image"]["date"]["supplied"]["utc"], "2024-01-02T03:04:05.000Z");
    assert!(d["image"]["date"]["utc"].is_null(), "what the file says is not changed by what the user supplies");
    assert_eq!(d["query"]["solar_system"], "not asked: --offline");
}

#[test]
fn two_stars_in_the_search_radius_are_ambiguous() {
    let dir = scratch("merged");
    let mut stars = STARS.to_vec();
    stars.push((100.0, 100.0, 600.0));
    stars.push((106.0, 100.0, 500.0));
    let path = fits(&dir, "m.fits", 200, &stars, &wcs());
    let d = json_of(&[&path, "--pixel", "103", "100", "--search", "4", "--offline"]);
    assert_eq!(d["measurement"]["status"], "multiple", "{}", d["measurement"]["summary"]);
    assert_eq!(d["measurement"]["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(d["query"]["basis"], "requested_pixel");
}

#[test]
fn a_wrong_wcs_is_refused_with_its_reason() {
    let dir = scratch("wcs");
    let mut cases: Vec<(&str, Vec<String>, &str)> = vec![];
    let mut no_place = wcs();
    no_place.retain(|c| !c.starts_with("CTYPE") && !c.starts_with("CRVAL"));
    cases.push(("none", no_place, "where it points"));
    let mut arc = wcs();
    arc[0] = format!("{:<8}= {:>20}", "CTYPE1", "'RA---ARC'");
    cases.push(("arc", arc, "projection"));
    let mut singular = wcs();
    singular.retain(|c| !c.starts_with("CD"));
    singular.extend(["CD1_1", "CD1_2", "CD2_1", "CD2_2"].map(|k| format!("{k:<8}= {:>20}", "0.0")));
    cases.push(("singular", singular, ""));
    let mut pole = wcs();
    pole[3] = format!("{:<8}= {:>20}", "CRVAL2", "95.0");
    cases.push(("pole", pole, ""));
    for (name, cards, said) in cases {
        let path = fits(&dir, &format!("{name}.fits"), 64, &[], &cards);
        let r = run(&[&path, "--pixel", "10", "10", "--offline"]);
        assert_eq!(r.status.code(), Some(1), "{name}: {}", String::from_utf8_lossy(&r.stdout));
        assert!(text(&r).contains(said), "{name}: {}", text(&r));
    }
}

#[test]
fn an_image_that_cannot_be_measured_is_still_asked_at_the_pixel() {
    let dir = scratch("flat");
    let path = fits(&dir, "flat.fits", 64, &[], &wcs());
    // Every pixel the same value
    let mut bytes = std::fs::read(&path).unwrap();
    let start = 2880;
    for chunk in bytes[start..].chunks_mut(4).take(64 * 64) {
        chunk.copy_from_slice(&1.0f32.to_be_bytes());
    }
    std::fs::write(&path, bytes).unwrap();
    let d = json_of(&[&path, "--pixel", "30", "30", "--offline"]);
    assert_eq!(d["measurement"]["status"], "unavailable");
    assert_eq!(d["query"]["basis"], "requested_pixel");
}

// ---------------------------------------------------------------------------------------------------------------------
// Reports

fn answer() -> Value {
    serde_json::from_str(&std::fs::read_to_string("tests/samples/identify_d6_answer.json").unwrap()).unwrap()
}

#[test]
fn a_saved_answer_gives_three_reports_with_the_evidence() {
    let dir = scratch("reports");
    let (html, md, js) = (dir.join("r.html"), dir.join("r.md"), dir.join("r.json"));
    let r = run(&[
        SKY,
        "--pixel",
        "50",
        "35",
        "--replay",
        "tests/samples/identify_d6_answer.json",
        "--report",
        html.to_str().unwrap(),
        "--report",
        md.to_str().unwrap(),
        "--report",
        js.to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", text(&r));
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&js).unwrap()).unwrap();
    assert_eq!((doc["schema"].as_str(), doc["version"].as_u64()), (Some("astrocrab.report"), Some(1)));
    let a = &doc["analysis"];
    assert_eq!(a["verdict"]["value"], "identified");
    assert_eq!(doc["sky"]["status"], "replayed");
    // Four services give objects here, and they are listed as names of one thing
    let first = &a["groups"][0];
    assert!(first["aliases"].as_array().unwrap().len() >= 3);
    assert!(first["members"][0]["separation_measured_arcsec"].as_f64().is_some());
    assert!(first["members"][0]["separation_clicked_arcsec"].as_f64().is_some());
    // The three outcomes of a service that did not match are apart
    let classes: Vec<&str> = a["services"].as_array().unwrap().iter().map(|s| s["class"].as_str().unwrap()).collect();
    for want in ["match", "no_match", "no_match_coverage_unknown", "not_covered", "no_answer"] {
        assert!(classes.contains(&want), "{want} is missing");
    }
    assert!(a["coverage"]["no_answer"].as_u64().unwrap() >= 1);
    // The answer is carried unchanged
    assert_eq!(doc["sky"]["outcome"], answer());
    for l in a["links"].as_array().unwrap() {
        assert!(l["url"].as_str().unwrap().starts_with("https://"));
    }
    let html = std::fs::read_to_string(&html).unwrap();
    let md = std::fs::read_to_string(&md).unwrap();
    for t in [&html, &md] {
        for needle in ["IDENTIFIED", "COSMOS 1622959", "not covering", "50.263", "MISSING"] {
            let found = t.contains(needle) || t.replace("\\", "").contains(needle);
            assert!(found, "{needle}");
        }
    }
    assert!(html.starts_with("<!doctype html>") && !html.contains("<script") && !html.contains("http://"));
    assert!(html.contains("Content-Security-Policy"));
}

#[test]
fn no_catalogue_with_no_date_is_inconclusive_and_never_a_discovery() {
    let dir = scratch("empty");
    let mut a = answer();
    a["verdict"] = json!("not_found");
    a["reason"] = json!("every essential source answered and none has it");
    a["matches"] = json!([]);
    a["host"] = Value::Null;
    a["possible_hosts"] = json!([]);
    a["essential_unanswered"] = json!([]);
    for s in a["sources"].as_array_mut().unwrap() {
        s["status"] = json!("empty");
        s["failure"] = Value::Null;
    }
    let file = dir.join("a.json");
    std::fs::write(&file, a.to_string()).unwrap();
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", file.to_str().unwrap()]);
    assert_eq!(d["analysis"]["verdict"]["value"], "inconclusive");
    assert_eq!(d["analysis"]["verdict"]["engine_value"], "not_found");
    let words = ["identified", "listed", "uncertain", "not_found", "inconclusive", "not_asked"];
    assert!(words.contains(&d["analysis"]["verdict"]["value"].as_str().unwrap()));
    // With a date, the verdict is the one of the answer, and still not a discovery
    let f = file.to_str().unwrap();
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", f, "--date", "2026-12-26T14:30:01Z"]);
    assert_eq!(d["analysis"]["verdict"]["value"], "not_found");
    assert!(d["analysis"]["verdict"]["meaning"].as_str().unwrap().contains("not a discovery"));
    assert!(
        d["query"]["solar_system"]
            .as_str()
            .unwrap()
            .starts_with("not asked now; the replayed answer was asked for 2026-12-26")
    );
    assert_eq!(d["sky"]["asked_now"], false);
    // The same answer is not the answer for another night
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", f, "--date", "2024-01-02T03:04:05Z"]);
    assert_eq!(d["analysis"]["verdict"]["value"], "inconclusive");
    assert!(d["query"]["solar_system"].as_str().unwrap().contains("not the date of this image"));
    // With --offline nothing is asked, and the report says it whatever the date
    let d = json_of(&[SKY, "--pixel", "50", "35", "--offline", "--date", "2026-01-15T21:15:00Z"]);
    assert_eq!(d["query"]["solar_system"], "not asked: --offline");
    assert_eq!(d["query"]["sent"], "no: --offline");
    assert_eq!(d["image"]["date"]["supplied"]["utc"], "2026-01-15T21:15:00.000Z");
}

#[test]
fn a_replay_of_another_place_is_flagged_and_a_wrong_file_is_refused() {
    let dir = scratch("replay");
    let mut a = answer();
    a["position"]["ra"] = json!(150.2);
    let file = dir.join("far.json");
    std::fs::write(&file, a.to_string()).unwrap();
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", file.to_str().unwrap()]);
    assert!(d["sky"]["why"].as_str().unwrap().contains("WARNING"));
    for bad in ["not json", "{}", "{\"schema_version\": 1}"] {
        let f = dir.join("bad.json");
        std::fs::write(&f, bad).unwrap();
        let r = run(&[SKY, "--pixel", "50", "35", "--replay", f.to_str().unwrap()]);
        assert_eq!(r.status.code(), Some(1), "{bad}");
        assert!(text(&r).contains("look --json") || text(&r).contains("schema version"), "{}", text(&r));
    }
}

#[test]
fn text_from_files_and_services_never_becomes_code() {
    let dir = scratch("inject");
    let evil =
        "<script>alert(1)</script><img src=x onerror=alert(2)>\u{202e}[click](javascript:alert(3)) **b** `c` | @all";
    let mut cards = wcs();
    for k in ["TELESCOP", "INSTRUME", "OBSERVAT", "FILTER"] {
        cards.push(format!("{k:<8}= '{}'", "<script>alert(1)</script> [x](https://evil.example) \"quoted\""));
    }
    let path = fits(&dir, "x.fits", 200, &STARS, &cards);
    let mut a = answer();
    for m in a["matches"].as_array_mut().unwrap() {
        m["name"] = json!(evil);
        m["class"] = json!(evil);
    }
    for s in a["sources"].as_array_mut().unwrap() {
        s["title"] = json!(evil);
        s["detail"] = json!(evil);
    }
    a["reason"] = json!(evil);
    let file = dir.join("a.json");
    std::fs::write(&file, a.to_string()).unwrap();
    let (html, md) = (dir.join("r.html"), dir.join("r.md"));
    let r = run(&[
        &path,
        "--pixel",
        "120",
        "61",
        "--replay",
        file.to_str().unwrap(),
        "--report",
        html.to_str().unwrap(),
        "--report",
        md.to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", text(&r));
    let html = std::fs::read_to_string(&html).unwrap();
    // The words may stay as text, but never as a tag, a link or an attribute
    for needle in ["<script", "<img src=x", "href=\"javascript", "href=\"https://evil", "<a href=\"//", "\u{202e}"] {
        assert!(!html.contains(needle), "html has {needle:?}");
    }
    assert_eq!(html.matches("<a href").count(), html.matches("rel=\"noopener noreferrer\"").count());
    assert!(html.contains("&lt;script&gt;"));
    let md = std::fs::read_to_string(&md).unwrap();
    // Active markup is escaped when each of its marks has a backslash before it
    for needle in ["<script", "<img", "](javascript", "](https://evil", "**b**", "`c`"] {
        let loose = md.match_indices(needle).any(|(i, _)| !md[..i].ends_with('\\'));
        assert!(!loose, "markdown has {needle:?} without a backslash");
    }
    assert!(!md.contains('\u{202e}'));
    // Every link of the markdown is one that this program made
    for line in md.lines().filter(|l| l.contains("](")) {
        assert!(line.starts_with("- [") && line.contains("](https://"), "{line}");
    }
}

#[test]
fn names_that_are_not_safe_get_no_link() {
    let dir = scratch("links");
    let mut a = answer();
    for (i, m) in a["matches"].as_array_mut().unwrap().iter_mut().enumerate() {
        m["name"] = json!(format!("x\"><a href=//evil> {i}"));
    }
    let file = dir.join("a.json");
    std::fs::write(&file, a.to_string()).unwrap();
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", file.to_str().unwrap()]);
    let kinds: Vec<&str> =
        d["analysis"]["links"].as_array().unwrap().iter().map(|l| l["kind"].as_str().unwrap()).collect();
    assert!(kinds.iter().all(|k| *k == "position"), "{kinds:?}");
}

#[test]
fn mixed_objects_are_shown_as_a_disagreement() {
    let dir = scratch("mixed");
    let mut a = answer();
    let star = json!({"source": "gaia", "name": "Gaia DR3 1", "class": "STAR", "kind": "star", "reliable": true,
        "position": {"ra": 150.1056981, "dec": 2.1931705}, "epoch": null, "date": null, "separation_arcsec": 0.1,
        "separation_sigma": 0.2, "compatible": true, "error_arcsec": 0.5, "chance": 0.01});
    let mut galaxy = star.clone();
    galaxy["source"] = json!("ned");
    galaxy["name"] = json!("NGC 1");
    galaxy["kind"] = json!("galaxy");
    galaxy["class"] = json!("G");
    galaxy["position"]["dec"] = json!(2.19319);
    a["matches"] = json!([star, galaxy]);
    a["verdict"] = json!("uncertain");
    a["reason"] = json!("some sources say star and others say galaxy or active nucleus");
    let file = dir.join("a.json");
    std::fs::write(&file, a.to_string()).unwrap();
    let d = json_of(&[SKY, "--pixel", "50", "35", "--replay", file.to_str().unwrap()]);
    let dis = d["analysis"]["disagreements"].as_array().unwrap();
    assert_eq!(dis.len(), 1);
    assert!(
        dis[0]["what"].as_str().unwrap().contains("star and galaxy")
            || dis[0]["what"].as_str().unwrap().contains("galaxy and star")
    );
    assert_eq!(d["analysis"]["verdict"]["value"], "uncertain");
}

#[test]
fn a_report_needs_a_known_extension_before_any_work() {
    let r = run(&[SKY, "--pixel", "50", "35", "--offline", "--report", "x.txt"]);
    assert_eq!(r.status.code(), Some(1));
    assert!(text(&r).contains(".html, .md or .json"));
    let r =
        Command::new(env!("CARGO_BIN_EXE_astrocrab")).args(["look", "10", "10", "--report", "x.txt"]).output().unwrap();
    assert_eq!(r.status.code(), Some(1));
    assert!(text(&r).contains(".html, .md or .json"));
}

#[test]
fn the_cutout_is_made_and_its_failure_does_not_hide_the_report() {
    let dir = scratch("cutout");
    let (png, js) = (dir.join("c.png"), dir.join("r.json"));
    let r = run(&[
        SKY,
        "--pixel",
        "50",
        "35",
        "--offline",
        "--cutout",
        png.to_str().unwrap(),
        "--report",
        js.to_str().unwrap(),
        "--report",
        dir.join("r.html").to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", text(&r));
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&js).unwrap()).unwrap();
    assert_eq!(doc["cutout"]["file"], "c.png");
    assert!(std::fs::read_to_string(dir.join("r.html")).unwrap().contains("<img src=\"c.png\""));
    let bad = run(&[
        SKY,
        "--pixel",
        "50",
        "35",
        "--offline",
        "--cutout",
        dir.join("c.txt").to_str().unwrap(),
        "--report",
        dir.join("b.json").to_str().unwrap(),
    ]);
    assert!(bad.status.success());
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("b.json")).unwrap()).unwrap();
    assert!(doc["cutout"]["file"].is_null() && doc["cutout"]["error"].as_str().unwrap().contains("PNG"));
}

// ---------------------------------------------------------------------------------------------------------------------
// Services that do not answer

#[tokio::test(flavor = "current_thread")]
async fn services_that_cannot_be_reached_never_say_not_found() {
    use astrocrab::engine::Engine;
    use astrocrab::geo::{Observatory, Position};
    use astrocrab::identify::{Query, ask_with};
    use astrocrab::report::{Context, Sky, analyse};
    use std::sync::Arc;
    let mut dead: Vec<_> = astrocrab::sources::load()
        .unwrap()
        .into_iter()
        .filter(|s| matches!(s.id.as_str(), "gaia_vizier" | "ned"))
        .collect();
    for s in &mut dead {
        s.urls = vec!["https://services-that-do-not-exist.invalid/ask".into()];
    }
    let db = rusqlite::Connection::open_in_memory().unwrap();
    astrocrab::store::prepare(&db).unwrap();
    let engine = Arc::new(Engine::with(db, false).unwrap());
    let pos = Position { ra: 150.1, dec: 2.2 };
    let q = Query { pos, error: 0.5, date: None, observatory: Observatory::EARTH_CENTRE, kinds: vec![] };
    let outcome = ask_with(engine, dead, &q).await;
    assert_ne!(outcome["verdict"], "not_found", "{outcome}");
    assert!(outcome["sources"].as_array().unwrap().iter().all(|s| s["status"] == "failed"));
    let ctx = Context {
        sky: Sky::Asked,
        why: None,
        solar_system_asked: true,
        query: Some(pos),
        clicked: None,
        measured: None,
    };
    let a = analyse(Some(&outcome), &ctx);
    assert_eq!(a["verdict"]["value"], "inconclusive");
    assert!(a["services"].as_array().unwrap().iter().all(|s| s["class"] == "no_answer"));
    assert!(a["coverage"]["no_answer"].as_u64().unwrap() >= 2);
    assert!(!a["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn an_extended_position_query_stays_separate_from_standard_catalogue_evidence() {
    let dir = scratch(&format!("extended-{}", std::process::id()));
    let mut doc = answer();
    let mut row = doc["matches"][0].clone();
    row["source"] = json!("vizier:sample/table");
    row["name"] = json!("VizieR sample <row>");
    // Standard record fields are independent of a nearby VO candidate.
    doc["matches"][0]["published"] = json!({"magnitude":{"value":15.714, "band":"example G"},
        "redshift":0.01491,"error_arcsec":0.015,
        "outline":{"diameter_arcmin":0.54,"axis_ratio":0.37,"angle":13.75}});
    doc["sweep"] = json!({"asked":3, "with_records":1,"empty":1,"failed":1,"seconds":12,
        "records":[row],"missing_parts":["Stale registry"],
        "failures":[{"service":"Unavailable table","reason":"Time limit"}]});
    let source = dir.join("answer.json");
    std::fs::write(&source, doc.to_string()).unwrap();
    let (page, md, report) = (dir.join("e.html"), dir.join("e.md"), dir.join("e.json"));
    let r = run(&[
        SKY,
        "--pixel",
        "50",
        "35",
        "--replay",
        source.to_str().unwrap(),
        "--report",
        page.to_str().unwrap(),
        "--report",
        md.to_str().unwrap(),
        "--report",
        report.to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", text(&r));
    let saved: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(saved["sky"]["outcome"]["matches"], doc["matches"]);
    assert_eq!(saved["sky"]["outcome"]["sweep"], doc["sweep"]);
    for path in [page, md] {
        let s = std::fs::read_to_string(path).unwrap();
        assert!(s.contains("Catalogue measurements") && s.contains("15.714 mag") && s.contains("example G"));
        assert!(s.contains("0.01491") && s.contains("Major diameter") && s.contains("13.75"));
        assert!(s.contains("Extended position search") && s.contains("VizieR sample"));
        assert!(s.contains("Stale registry") && s.contains("Unavailable table") && s.contains("Time limit"));
        assert!(!s.contains("VizieR sample <row>"));
    }
    let html = dir.join("view.html");
    let r = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args([
            "view",
            SKY,
            "--offline",
            "--identify",
            report.to_str().unwrap(),
            "--no-open",
            "-o",
            html.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", text(&r));
    let content = std::fs::read_to_string(html).unwrap();
    assert!(content.contains("vizier:sample/table") && content.contains("Stale registry"));
    assert!(!content.contains("VizieR sample <row>"));
    assert_eq!(content.matches("15.714 mag").count(), 1);
    assert!(content.contains("Redshift z") && content.contains("0.01491"));
    for problem in ["coordinates", "counts"] {
        let mut bad = saved.clone();
        let data = &mut bad["sky"]["outcome"];
        if problem == "coordinates" {
            data["sweep"]["records"][0]["position"] = json!({"ra": 0.1, "dec": 84.});
            data["sweep"]["records"][0]["separation_arcsec"] = json!(0.001);
        } else {
            data["sweep"]["empty"] = json!(0);
        }
        let wrong = dir.join(format!("wrong-{problem}.json"));
        std::fs::write(&wrong, data.to_string()).unwrap();
        let bad_lookup = run(&[SKY, "--pixel", "50", "35", "--replay", wrong.to_str().unwrap()]);
        assert!(!bad_lookup.status.success() && text(&bad_lookup).contains("sweep"), "{}", text(&bad_lookup));
        std::fs::write(&wrong, bad.to_string()).unwrap();
        let output = dir.join(format!("bad-{problem}.html"));
        let r = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
            .args([
                "view",
                SKY,
                "--offline",
                "--identify",
                wrong.to_str().unwrap(),
                "--no-open",
                "-o",
                output.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(r.status.success());
        let v = std::fs::read_to_string(output).unwrap();
        assert!(v.contains("sweep") && v.contains("\"joined\":false") && !v.contains("vizier:sample/table"));
    }
    assert!(!run(&[SKY, "--pixel", "50", "35", "--offline", "--all"]).status.success());
    assert!(!run(&[SKY, "--pixel", "50", "35", "--replay", source.to_str().unwrap(), "--all"]).status.success());
    std::fs::remove_dir_all(dir).unwrap();
}
