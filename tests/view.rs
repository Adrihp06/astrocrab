//! `astrocrab view`: the page is made from real images, keeps its inputs safe, joins saved reports only when they are checked,
//! and carries nothing from the machine that made it. Nothing here asks the network. How the page behaves in a browser is
//! checked by scripts/view-check, with a real Chromium.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SKY: &str = "site/sky.fits";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("view-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    c.args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("CI");
    c
}

fn view(args: &[&str]) -> Output {
    let mut a = vec!["view", "--no-open"];
    a.extend_from_slice(args);
    command(&a).output().unwrap()
}

fn ok(args: &[&str]) -> Output {
    let r = view(args);
    assert!(r.status.success(), "{args:?}: {}", String::from_utf8_lossy(&r.stderr));
    r
}

fn err(args: &[&str]) -> String {
    let r = view(args);
    assert_eq!(r.status.code(), Some(1), "{args:?} should fail: {}", String::from_utf8_lossy(&r.stdout));
    String::from_utf8_lossy(&r.stderr).to_string()
}

/// The data of a page, read as a browser reads it: the text of the one JSON script.
fn data(html: &str) -> Value {
    let open = "<script type=\"application/json\" id=\"data\">";
    let start = html.find(open).expect("no data script") + open.len();
    let end = start + html[start..].find("</script>").expect("the data script is not closed");
    serde_json::from_str(&html[start..end]).expect("the data is not JSON")
}

fn page(path: &Path) -> (String, Value) {
    let html = std::fs::read_to_string(path).unwrap();
    let d = data(&html);
    (html, d)
}

fn mark<'a>(d: &'a Value, name: &str) -> &'a Value {
    d["marks"].as_array().unwrap().iter().find(|m| m["name"] == name).unwrap_or_else(|| panic!("no mark {name}"))
}

#[test]
fn copied_commands_keep_explicit_offline_and_thread_options() {
    let dir = scratch("command-options");
    let image = dir.join("sky.fits");
    std::fs::copy(SKY, &image).unwrap();
    let out = dir.join("sky.html");
    for (flags, extra) in [
        (vec!["--offline"], " --offline"),
        (vec!["--threads", "2"], " --threads 2"),
        (vec!["--threads", "1", "--offline"], " --offline --threads 1"),
    ] {
        let mut args = vec![image.to_str().unwrap(), "-o", out.to_str().unwrap()];
        args.extend_from_slice(&flags);
        ok(&args);
        let (_, d) = page(&out);
        let prefix = d["command"].as_str().unwrap();
        assert_eq!(prefix, format!("astrocrab identify sky.fits{extra} --pixel "));
        if flags.contains(&"--offline") {
            let mut query = command(&[]);
            query.args(prefix.split_whitespace().skip(1)).args(["50.263", "34.660", "--json"]);
            let result = query.current_dir(&dir).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            let report: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(report["measurement"]["source"]["name"], "d6");
        }
    }
}

#[test]
fn the_published_image_gives_its_detections_in_one_self_contained_page() {
    let dir = scratch("sky");
    let out = dir.join("sky.html");
    let r = ok(&[SKY, "-o", out.to_str().unwrap()]);
    // The path is always told, and it is the only thing on the standard output
    let told = String::from_utf8_lossy(&r.stdout).trim().to_string();
    assert_eq!(PathBuf::from(&told), std::fs::canonicalize(&out).unwrap());
    let (html, d) = page(&out);
    assert!(html.starts_with("<!doctype html>\n<!-- astrocrab view"));
    let detections = d["marks"].as_array().unwrap().iter().filter(|m| m["measured"].is_object()).count();
    assert_eq!(detections, 72, "the tutorial's 72 detections");
    assert_eq!(d["catalogue"]["mode"], "offline");
    let d6 = mark(&d, "d6");
    assert!(
        (d6["position"]["x"].as_f64().unwrap() - 50.263).abs() < 0.1
            && (d6["position"]["y"].as_f64().unwrap() - 34.660).abs() < 0.1
    );
    assert_eq!(d["file"], "sky.fits");
    assert_eq!(d["command"], "astrocrab identify sky.fits --pixel ");
    assert_eq!((d["width"].as_u64(), d["height"].as_u64()), (Some(256), Some(256)));
    assert_eq!(d["picture"]["bin"], 1);
    // The sky grid was checked against the WCS
    assert!(d["sky"]["error_arcsec"].as_f64().unwrap() < 0.005, "{}", d["sky"]["error_arcsec"]);
    // Self-contained: one script, one style, no reference to anything outside, no path of this machine
    assert_eq!(html.matches("<script").count(), 2);
    assert_eq!(html.matches("</script>").count(), 2);
    // The only address in the page is the name of the SVG namespace, which is not fetched
    let without_namespace = html.replace("http://www.w3.org/2000/svg", "");
    for bad in ["http://", "@import", "<link", "<iframe", "<form"] {
        assert!(!without_namespace.contains(bad), "{bad}");
    }
    for src in html.split("src=\"").skip(1) {
        assert!(src.starts_with("data:"), "{}", &src[..40]);
    }
    assert!(html.contains("default-src 'none'") && html.contains("img-src data:"), "the policy");
    let cwd = std::env::current_dir().unwrap().display().to_string();
    let here = dir.display().to_string();
    assert!(!html.contains(&cwd) && !html.contains(&here), "a path of this machine is in the page");
    // Nothing about the header, the observer or the session
    for private in ["OBSERVER", "HISTORY", "cookie", "Authorization", "token"] {
        assert!(!html.contains(private), "{private}");
    }
    // The pixel values are those of the file
    assert!(d["values"].is_string());
}

#[test]
fn a_browser_is_opened_only_when_there_is_a_display_and_never_in_ci() {
    let dir = scratch("open");
    let out = dir.join("p.html");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mark = dir.join("opened.txt");
    // A stand-in for the opener of the desktop: it writes what it was asked to open
    let script = format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", mark.display());
    for name in ["xdg-open", "open"] {
        let p = bin.join(name);
        std::fs::write(&p, &script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let run = |env: &[(&str, &str)]| {
        let mut c = command(&["view", SKY, "-o", out.to_str().unwrap()]);
        c.env("PATH", &path);
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().unwrap()
    };
    // No display: never. Only where a missing display is a thing (X11 and Wayland); elsewhere there is always one and the
    // opener would be the real one
    if cfg!(all(unix, not(target_os = "macos"))) {
        let r = run(&[]);
        assert!(r.status.success());
        assert!(String::from_utf8_lossy(&r.stderr).contains("Not opened"), "{}", String::from_utf8_lossy(&r.stderr));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!mark.exists());
    }
    // CI, even with a display
    let r = run(&[("DISPLAY", ":0"), ("CI", "true")]);
    assert!(r.status.success());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!mark.exists(), "opened in CI");
    // A display: it is asked to open the page, by its absolute path, and the path is told all the same
    if cfg!(unix) && !cfg!(target_os = "macos") {
        let r = run(&[("DISPLAY", ":0")]);
        assert!(r.status.success());
        assert!(String::from_utf8_lossy(&r.stdout).trim().ends_with("p.html"));
        for _ in 0..40 {
            if mark.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let asked = std::fs::read_to_string(&mark).expect("the opener was not run");
        assert_eq!(PathBuf::from(asked), std::fs::canonicalize(&out).unwrap());
    }
}

#[test]
fn no_input_is_ever_written_over() {
    let dir = scratch("inputs");
    let image = dir.join("photo.fits");
    std::fs::copy(SKY, &image).unwrap();
    let before = std::fs::read(&image).unwrap();
    let i = image.to_str().unwrap();
    // The image itself, by its name, a symbolic link and a hard link
    assert!(err(&[i, "-o", i]).contains("FITS image"));
    #[cfg(unix)]
    {
        let soft = dir.join("soft.html");
        std::os::unix::fs::symlink(&image, &soft).unwrap();
        assert!(err(&[i, "-o", soft.to_str().unwrap()]).contains("image"));
    }
    let hard = dir.join("hard.html");
    std::fs::hard_link(&image, &hard).unwrap();
    assert!(err(&[i, "-o", hard.to_str().unwrap()]).contains("image"));
    // A name that looks like an image, and any other file that is not a page of this command
    assert!(err(&[i, "-o", dir.join("copy.fits").to_str().unwrap()]).contains("FITS"));
    let notes = dir.join("notes.html");
    std::fs::write(&notes, "my notes").unwrap();
    assert!(err(&[i, "-o", notes.to_str().unwrap()]).contains("not a page of this command"));
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "my notes");
    // The catalogue and the reports that were read
    let cat = dir.join("cat.csv");
    std::fs::write(&cat, "ra,dec,name\n150.1,2.2,x\n").unwrap();
    assert!(
        err(&[i, "--catalogue", cat.to_str().unwrap(), "-o", cat.to_str().unwrap()])
            .contains("never writes over its inputs")
    );
    let alias = dir.join("catalogue-link.html");
    std::fs::hard_link(&cat, &alias).unwrap();
    assert!(
        err(&[i, "--catalogue", cat.to_str().unwrap(), "-o", alias.to_str().unwrap()])
            .contains("never writes over its inputs")
    );
    assert_eq!(std::fs::read_to_string(&cat).unwrap(), "ra,dec,name\n150.1,2.2,x\n");
    // A folder, a folder that is not there
    assert!(err(&[i, "-o", dir.to_str().unwrap()]).contains("not a file name"));
    assert!(err(&[i, "-o", dir.join("no/such/p.html").to_str().unwrap()]).contains("does not exist"));
    // Its own page is replaced; the default name is next to nobody's data: in the current folder, from the file name
    let own = dir.join("own.html");
    ok(&[i, "-o", own.to_str().unwrap()]);
    ok(&[i, "-o", own.to_str().unwrap()]);
    assert_eq!(std::fs::read(&image).unwrap(), before, "the image changed");
    assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
    let r = command(&["view", "--no-open", i]).current_dir(&dir).output().unwrap();
    assert!(r.status.success());
    assert!(dir.join("photo.view.html").is_file());
}

#[test]
fn a_file_that_is_not_an_image_or_does_not_exist_is_refused() {
    let dir = scratch("bad");
    let junk = dir.join("junk.fits");
    std::fs::write(&junk, "not a fits file").unwrap();
    let out = dir.join("o.html");
    for f in [junk.to_str().unwrap(), "no-such-file.fits"] {
        let e = err(&[f, "-o", out.to_str().unwrap()]);
        assert!(e.contains(f), "{e}");
        assert!(!out.exists());
    }
    assert!(err(&[SKY, "--threshold", "1", "-o", out.to_str().unwrap()]).contains("2 to 1000"));
    assert!(!out.exists());
}

#[test]
fn a_saved_catalogue_keeps_what_it_says_about_its_own_completeness() {
    let dir = scratch("catalogue");
    let (a, b) = (dir.join("a.html"), dir.join("b.html"));
    // A CSV says nothing about it
    ok(&[SKY, "--catalogue", "tests/samples/annotate_controls.csv", "-o", a.to_str().unwrap()]);
    let (_, d) = page(&a);
    assert_eq!(d["catalogue"]["mode"], "file");
    assert!(d["catalogue"]["complete"].is_null());
    assert_eq!(d["catalogue"]["file"], "annotate_controls.csv");
    // The report of annotate says if it was complete, and who did not answer
    let report = dir.join("saved.json");
    let r = command(&["annotate", SKY, "--offline", "--report", report.to_str().unwrap()]).output().unwrap();
    assert!(r.status.success());
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    v["catalogue"]["complete"] = false.into();
    v["catalogue"]["summary"] = serde_json::json!({"mode": "services", "services": {"asked": ["simbad", "ned"], "failed": [{"source": "simbad", "why": "no answer"}], "objects": 0}});
    std::fs::write(&report, v.to_string()).unwrap();
    ok(&[SKY, "--catalogue", report.to_str().unwrap(), "-o", b.to_str().unwrap()]);
    let (html, d) = page(&b);
    assert_eq!(d["catalogue"]["complete"], false);
    assert_eq!(d["catalogue"]["failed"][0]["source"], "simbad");
    assert!(!html.contains(&dir.display().to_string()));
}

/// The report of `identify` for one pixel of the published image, from the saved answer.
fn report(dir: &Path, name: &str, pixel: (&str, &str)) -> PathBuf {
    let path = dir.join(name);
    let r = command(&[
        "identify",
        SKY,
        "--pixel",
        pixel.0,
        pixel.1,
        "--replay",
        "tests/samples/identify_d6_answer.json",
        "--report",
        path.to_str().unwrap(),
    ])
    .output()
    .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    path
}

#[test]
fn point_reports_rebuild_coverage_without_importing_the_saved_galaxy() {
    let dir = scratch("report-coverage");
    let rep = report(&dir, "d6.json", ("50", "35"));
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&rep).unwrap()).unwrap();
    // Contradict the old report label with a cone crossing a survey boundary.
    doc["analysis"]["host_coverage"] = "Pretend this is certain".into();
    let answer = &mut doc["sky"]["outcome"];
    answer["sources"] = serde_json::json!([
        {"source":"sga","status":"match","inside_footprint":false,"coverage_known":true},
        {"source":"pgc","status":"match","coverage_known":false}
    ]);
    answer["host"] = serde_json::json!({"name":"Synthetic galaxy", "merged_from":[
        {"redshift":0.07}, {"redshift":0.08}
    ]});
    std::fs::write(&rep, serde_json::to_vec(&doc).unwrap()).unwrap();
    let out = dir.join("p.html");
    ok(&[SKY, "--identify", rep.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let (page, d) = page(&out);
    let joined = &mark(&d, "d6")["reports"][0];
    let coverage = joined["galaxy_coverage"].as_str().unwrap();
    assert!(coverage.contains("SGA outside footprint") && coverage.contains("PGC answered, footprint unknown"));
    assert!(coverage.contains("different redshifts"));
    assert!(!page.contains("Pretend this is certain") && !page.contains("Synthetic galaxy"));
}

#[test]
fn a_saved_point_report_joins_its_detection_without_its_host_or_verdict() {
    let dir = scratch("report");
    let rep = report(&dir, "d6.json", ("50", "35"));
    let out = dir.join("p.html");
    ok(&[SKY, "--identify", rep.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let (html, d) = page(&out);
    assert_eq!(d["reports"][0]["joined"], true);
    assert_eq!(d["reports"][0]["to"], "d6");
    let d6 = mark(&d, "d6");
    let r = &d6["reports"][0];
    assert_eq!(r["file"], "d6.json");
    // Each record and each service's coverage as the report had them, apart
    let rows = r["rows"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"COSMOS 1622959") && names.contains(&"COSMOS 1622958"), "{names:?}");
    assert!(rows.iter().filter(|x| x["src"] == "ned").count() >= 2, "two NED records stay two");
    assert!(r["svc"].as_array().unwrap().iter().any(|s| s["src"] == "simbad" && s["class"] == "no_answer"));
    assert!(r["coverage"]["no_answer"].as_u64().unwrap() >= 1);
    assert!(r["galaxy_coverage"].as_str().unwrap().contains("Local depth unknown"));
    // Nothing of the question that it answered is taken
    let text = r.to_string();
    for inherited in ["host", "verdict", "identified", "possible_hosts", "groups", "aliases", "measurement"] {
        assert!(!text.contains(inherited), "{inherited}: {text}");
    }
    // Another detection has no report
    assert!(mark(&d, "d31")["reports"].is_null());
    assert!(!html.contains(&dir.display().to_string()));
    // Links come from fixed patterns, to a few known hosts
    for row in rows {
        if let Some(u) = row["link"]["url"].as_str() {
            assert!(u.starts_with("https://"), "{u}");
        }
    }
}

#[test]
fn a_report_that_cannot_be_tied_to_this_image_and_this_source_is_refused_with_the_reason() {
    let dir = scratch("refused");
    let good = report(&dir, "d6.json", ("50", "35"));
    let out = dir.join("p.html");
    let joined = |extra: &Path| {
        ok(&[SKY, "--identify", extra.to_str().unwrap(), "-o", out.to_str().unwrap()]);
        page(&out).1
    };
    let mutate = |name: &str, f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&good).unwrap()).unwrap();
        f(&mut v);
        let p = dir.join(name);
        std::fs::write(&p, v.to_string()).unwrap();
        p
    };
    let refused = |d: &Value, why: &str| {
        assert_eq!(d["reports"][0]["joined"], false, "{d}");
        let w = d["reports"][0]["why"].as_str().unwrap();
        assert!(w.contains(why), "{w}");
        assert!(d["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("was not joined")));
        assert!(mark(d, "d6")["reports"].is_null(), "a refused report is not attached");
    };
    // Another image: the checksum
    let d = joined(&mutate("other.json", &|v| v["image"]["sha256"] = "00".repeat(32).into()));
    refused(&d, "another image");
    let d = joined(&mutate("nosha.json", &|v| v["image"]["sha256"] = Value::Null));
    refused(&d, "no checksum");
    // The same image but a detection that is not here, or not at this place
    let d = joined(&mutate("moved.json", &|v| v["measurement"]["source"]["x"] = 51.0.into()));
    refused(&d, "not among the detections");
    let d = joined(&mutate("renamed.json", &|v| v["measurement"]["source"]["name"] = "d999".into()));
    refused(&d, "not among the detections");
    // A pixel outside, something that is not a report
    let d = joined(&mutate("outside.json", &|v| v["request"]["fits"]["x"] = 900.0.into()));
    refused(&d, "outside this image");
    let d = joined(&mutate("schema.json", &|v| v["schema"] = "astrocrab.annotate".into()));
    refused(&d, "not the JSON report");
    let junk = dir.join("junk.json");
    std::fs::write(&junk, "{ nope").unwrap();
    let d = joined(&junk);
    refused(&d, "not JSON");
    // The image of the report is another file with other pixels: the checksum is of the file read here
    let other = dir.join("other.fits");
    let mut bytes = std::fs::read(SKY).unwrap();
    let n = bytes.len();
    bytes[n - 5000] ^= 0x55;
    std::fs::write(&other, bytes).unwrap();
    let r = view(&[other.to_str().unwrap(), "--identify", good.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(r.status.success());
    let d = page(&out).1;
    refused(&d, "another image");
}

#[test]
fn a_report_about_a_pixel_with_no_source_becomes_a_pin_if_its_sky_position_agrees() {
    let dir = scratch("pin");
    let rep = report(&dir, "d6.json", ("50", "35"));
    let out = dir.join("p.html");
    let base: Value = serde_json::from_str(&std::fs::read_to_string(&rep).unwrap()).unwrap();
    // A report of a question about the pixel itself: the services were asked about the sky position of the pixel
    let pixel_sky = base["request"]["sky"].clone();
    let mut v = base.clone();
    v["measurement"]["source"] = Value::Null;
    v["measurement"]["status"] = "none".into();
    v["query"]["position"] = pixel_sky.clone();
    v["query"]["basis"] = "requested_pixel".into();
    v["sky"]["outcome"]["position"] = pixel_sky.clone();
    let pin = dir.join("pin.json");
    std::fs::write(&pin, v.to_string()).unwrap();
    ok(&[SKY, "--identify", pin.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let (_, d) = page(&out);
    assert_eq!(d["reports"][0]["joined"], true, "{}", d["reports"][0]);
    assert_eq!(d["pins"][0]["x"], 50.0);
    assert_eq!(d["pins"][0]["report"]["pixel"]["y"], 35.0);
    assert!(mark(&d, "d6")["reports"].is_null(), "a report of a pixel is not attached to a source by being near it");
    let refuse = |name: &str, f: &dyn Fn(&mut Value), why: &str| {
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&pin).unwrap()).unwrap();
        f(&mut v);
        let p = dir.join(name);
        std::fs::write(&p, v.to_string()).unwrap();
        ok(&[SKY, "--identify", p.to_str().unwrap(), "-o", out.to_str().unwrap()]);
        let d = page(&out).1;
        assert_eq!(d["reports"][0]["joined"], false, "{name}");
        let w = d["reports"][0]["why"].as_str().unwrap();
        assert!(w.contains(why), "{name}: {w}");
        assert!(d["pins"].as_array().unwrap().is_empty());
    };
    // The sky position of its pixel is not that of this image 5 arcseconds away
    let dec = pixel_sky["dec"].as_f64().unwrap() + 5.0 / 3600.0;
    refuse("moved.json", &|v| v["request"]["sky"]["dec"] = dec.into(), "different place in the sky");
    // It asked about one place and holds the answers of another (a replayed answer of d6 used for the pixel 200, 200)
    refuse(
        "swapped.json",
        &|v| v["sky"]["outcome"]["position"]["dec"] = dec.into(),
        "another position than the one it says",
    );
    refuse("elsewhere.json", &|v| v["query"]["position"]["dec"] = dec.into(), "another position");
    // No source was measured but the report says it asked about one
    let mut s = base.clone();
    s["query"]["position"]["dec"] = (s["query"]["position"]["dec"].as_f64().unwrap() + 5.0 / 3600.0).into();
    s["sky"]["outcome"]["position"] = s["query"]["position"].clone();
    let off = dir.join("offsource.json");
    std::fs::write(&off, s.to_string()).unwrap();
    ok(&[SKY, "--identify", off.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let d = page(&out).1;
    assert_eq!(d["reports"][0]["joined"], false);
    assert!(d["reports"][0]["why"].as_str().unwrap().contains("another position than that of its source"));
    assert!(mark(&d, "d6")["reports"].is_null());
}

#[test]
fn names_from_a_catalogue_cannot_become_markup_or_code() {
    let dir = scratch("evil");
    let cat = dir.join("evil.csv");
    let names = [
        "</script><script>alert(1)</script>",
        "<img src=x onerror=alert(2)>",
        "{{DATA}} {{SCRIPT}} {{CSP}}",
        "\"><svg/onload=alert(3)>",
        "\u{2028}\u{2029}",
    ];
    let mut csv = String::from("ra,dec,name,kind,class,source\n");
    for (n, name) in names.iter().enumerate() {
        csv += &format!("150.10{n}0,2.19{n}0,\"{}\",galaxy,G,\"<b>x</b>\"\n", name.replace('"', "\"\""));
    }
    std::fs::write(&cat, csv).unwrap();
    // A file name with a quote, a space and an expansion
    // Windows disallows double quotes and angle brackets in file names.
    let (stem, escaped) =
        if cfg!(windows) { ("we&ird", "we&amp;ird") } else { ("we\"ird <b>", "we&quot;ird &lt;b&gt;") };
    let image = dir.join(format!("{stem} 'x'; $(touch pwned).fits"));
    std::fs::copy(SKY, &image).unwrap();
    let out = dir.join("p.html");
    ok(&[image.to_str().unwrap(), "--catalogue", cat.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let (html, d) = page(&out);
    assert_eq!(html.matches("<script").count(), 2, "an extra script element was made");
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(!html.contains("<img src=x") && !html.contains("<svg/onload") && !html.contains("<b>x</b>"));
    assert!(html.contains("{{DATA}}"), "the name is data, and was not taken for a template mark");
    let listed: Vec<&str> = d["marks"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert!(listed.contains(&"<img src=x onerror=alert(2)>"), "{listed:?}");
    // The title is escaped, and the command quotes the name for a shell
    assert!(html.contains(escaped) && !html.contains("<title>we\""));
    let cmd = d["command"].as_str().unwrap();
    assert!(cmd.starts_with(&format!("astrocrab identify '{stem} '\\''x'\\''; $(touch pwned).fits' --pixel")), "{cmd}");
    assert!(!dir.join("pwned").exists());
}

#[test]
fn an_image_with_no_place_in_the_sky_is_shown_in_pixels_and_claims_nothing_about_the_sky() {
    let dir = scratch("nosky");
    let size = 96usize;
    let mut seed = 99u64;
    let mut pixels = vec![0f32; size * size];
    for v in pixels.iter_mut() {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        *v = 100.0 + ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 8.0;
    }
    for (sx, sy) in [(30.0f64, 40.0f64), (70.0, 20.0)] {
        for y in 0..size {
            for x in 0..size {
                let r2 = (x as f64 + 1.0 - sx).powi(2) + (y as f64 + 1.0 - sy).powi(2);
                pixels[y * size + x] += (900.0 * (-r2 / 6.0).exp()) as f32;
            }
        }
    }
    let mut bytes = vec![];
    for card in [
        "SIMPLE  =                    T",
        "BITPIX  =                  -32",
        "NAXIS   =                    2",
        "NAXIS1  =                   96",
        "NAXIS2  =                   96",
        "END",
    ] {
        bytes.extend(format!("{card:<80}").bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(b' ');
    }
    pixels.iter().for_each(|v| bytes.extend(v.to_be_bytes()));
    while bytes.len() % 2880 != 0 {
        bytes.push(0);
    }
    let image = dir.join("flat.fits");
    std::fs::write(&image, bytes).unwrap();
    let out = dir.join("p.html");
    ok(&[image.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    let (_, d) = page(&out);
    assert!(d["sky"].is_null() && d["command"].is_null() && d["arcsec_per_pixel"].is_null());
    assert!(d["no_sky"].as_str().is_some());
    let found: Vec<&Value> = d["marks"].as_array().unwrap().iter().collect();
    assert!(found.len() >= 2 && found.iter().all(|m| m["position"]["ra"].is_null()), "{found:?}");
    assert!(found.iter().any(|m| (m["position"]["x"].as_f64().unwrap() - 30.0).abs() < 0.2
        && (m["position"]["y"].as_f64().unwrap() - 40.0).abs() < 0.2));
    // Catalogues and reports need the sky
    let cat = dir.join("c.csv");
    std::fs::write(&cat, "ra,dec,name\n1,2,x\n").unwrap();
    assert!(
        err(&[image.to_str().unwrap(), "--catalogue", cat.to_str().unwrap(), "-o", out.to_str().unwrap()])
            .contains("need a place in the sky")
    );
}

#[test]
fn the_display_never_changes_the_measurements_or_physical_values() {
    let dir = scratch("stretch");
    let out = dir.join("stretch.html");
    let generate = |flags: &[&str]| {
        ok(&[&[SKY, "-o", out.to_str().unwrap(), "--offline", "--threads", "1"][..], flags].concat());
        page(&out).1
    };
    let default = generate(&[]);
    let background = generate(&["--contrast", "0.5"]);
    assert_eq!(background["display"]["stretch"], "ZScale");
    assert_eq!(background["display"]["contrast"], 0.5);
    let z = &background["display"]["limits"];
    assert!(z[0].as_f64().unwrap() < z[1].as_f64().unwrap());
    assert_eq!(default["picture"]["bin"], 1);
    let levels = generate(&["--limits", "-1,1", "--center", "50.263,34.660", "--zoom", "3.65"]);
    assert_eq!(levels["display"]["stretch"], "Linear");
    assert_eq!(levels["display"]["limits"], serde_json::json!([-1.0, 1.0]));
    assert_eq!(levels["display"]["center"], serde_json::json!([50.263, 34.66]));
    assert_eq!(levels["display"]["zoom"], 3.65);
    assert_ne!(levels["picture"]["png"], background["picture"]["png"]);
    let full = generate(&["--stretch", "minmax"]);
    let span = full["display"]["limits"].as_array().unwrap();
    assert!(span[0].as_f64().unwrap() <= z[0].as_f64().unwrap());
    assert!(span[1].as_f64().unwrap() >= z[1].as_f64().unwrap());
    for d in [background, levels, full, generate(&["--stretch", "log"]), generate(&["--stretch", "asinh"])] {
        for key in ["marks", "values", "command", "detections", "counts", "grid"] {
            assert_eq!(d[key], default[key], "{key}");
        }
    }
}

#[test]
fn invalid_stretches_and_positions_are_refused_before_writing() {
    let file = scratch("bad-scale").join("no.html");
    for flags in [
        vec!["--contrast", "0"],
        vec!["--contrast", "11"],
        vec!["--zoom", "NaN"],
        vec!["--zoom", "0"],
        vec!["--zoom", "129"],
        vec!["--limits", "10,10"],
        vec!["--limits", "5,4"],
        vec!["--limits", "-inf,5"],
        vec!["--limits", "1,5", "--stretch", "zscale"],
        vec!["--contrast", "1", "--stretch", "linear"],
        vec!["--center", "0,1"],
        vec!["--center", "3,257"],
        vec!["--center", "NaN,5"],
    ] {
        let r = view(&[&[SKY, "-o", file.to_str().unwrap()][..], flags.as_slice()].concat());
        assert!(
            !r.status.success() && !file.exists() && !String::from_utf8_lossy(&r.stderr).contains("panicked"),
            "{flags:?}"
        );
    }
}

#[test]
fn explicit_binning_changes_the_picture_only() {
    let dir = scratch("blocks");
    let out = dir.join("p.html");
    ok(&[SKY, "--bin", "2", "-o", out.to_str().unwrap()]);
    let (_, d) = page(&out);
    assert_eq!((d["picture"]["bin"].as_u64(), d["picture"]["width"].as_u64()), (Some(2), Some(128)));
    assert!(d["values"].is_null(), "values are not kept for a picture in blocks");
    assert!(d["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("blocks of 2 x 2")));
    // The marks are where they were
    let d6 = mark(&d, "d6");
    assert!((d6["position"]["x"].as_f64().unwrap() - 50.263).abs() < 0.1);
}

#[test]
fn the_window_is_asked_for_by_name_and_says_why_it_cannot_open_and_no_page_is_written() {
    let dir = scratch("window");
    // Without a window in the build, or without a display on Linux: it fails, with the reason, and writes nothing
    if cfg!(not(feature = "desktop")) || cfg!(all(unix, not(target_os = "macos"))) {
        let mut c = command(&["view", SKY, "--window"]);
        c.current_dir(&dir);
        let r = c.output().unwrap();
        assert!(!r.status.success());
        let e = String::from_utf8_lossy(&r.stderr);
        if cfg!(feature = "desktop") {
            assert!(e.contains("no window, because there is no display"), "{e}");
        } else {
            assert!(e.contains("this build has no window"), "{e}");
        }
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "a page was written");
    }
    // The page is always possible, in every build, and takes no window
    let out = dir.join("p.html");
    let r = command(&["view", SKY, "--html", "--no-open", "-o", out.to_str().unwrap()]).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(out.is_file());
    // --window excludes the options of the page, and --offline excludes --online
    for args in [["--window", "--html"], ["--window", "--no-open"], ["--offline", "--online"]] {
        let r = command(&["view", SKY, args[0], args[1]]).output().unwrap();
        assert!(!r.status.success(), "{args:?}");
    }
}

/// A real field in HDU 0 and four different planes of an IMAGE extension.
/// Reverse the pixels in flat order except on plane 3. Axis 3 varies fastest.
fn cube(dir: &Path, coupled: bool) -> (String, Vec<u8>) {
    let mut file = std::fs::read(SKY).unwrap();
    let pixels = file[2880..2880 + 4 * 256 * 256].to_vec();
    let mut extension = vec![];
    for card in [
        "XTENSION= 'IMAGE   '",
        "BITPIX  =                  -32",
        "NAXIS   =                    4",
        "NAXIS1  =                  256",
        "NAXIS2  =                  256",
        "NAXIS3  =                    2",
        "NAXIS4  =                    2",
        "PCOUNT  =                    0",
        "GCOUNT  =                    1",
        "CTYPE1  = 'RA---TAN'",
        "CTYPE2  = 'DEC--TAN'",
        "CRVAL1  =                170.0",
        "CRVAL2  =                 20.0",
        "CRPIX1  =                128.0",
        "CRPIX2  =                128.0",
        "CD1_1   =               -0.001",
        "CD1_2   =                  0.0",
        "CD2_1   =                  0.0",
        "CD2_2   =                0.001",
        if coupled { "CD1_4   =                0.005" } else { "COMMENT uncoupled" },
        "END",
    ] {
        extension.extend(format!("{card:<80}").bytes());
    }
    extension.resize(2880, b' ');
    for i in 1..=4 {
        if i == 3 {
            extension.extend_from_slice(&pixels);
        } else {
            for chunk in pixels.as_chunks::<4>().0.iter().rev() {
                extension.extend_from_slice(chunk);
            }
        }
    }
    extension.resize(extension.len().next_multiple_of(2880), 0);
    file.extend(extension);
    let path = dir.join("planes.fits");
    std::fs::write(&path, &file).unwrap();
    (path.display().to_string(), file)
}

#[test]
fn one_part_and_one_plane_from_the_file_to_the_report_and_back() {
    let dir = scratch("planes");
    let (path, file) = cube(&dir, false);
    let html = dir.join("plane.html");
    let out = html.to_str().unwrap();
    let report = dir.join("selection.json");
    let r = command(&[
        "identify",
        &path,
        "--part",
        "1",
        "--plane",
        "3",
        "--offline",
        "--pixel",
        "50",
        "35",
        "--report",
        report.to_str().unwrap(),
    ])
    .output()
    .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let doc: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(doc["image"]["part"], 1);
    assert_eq!(doc["image"]["plane"], 3);
    assert_eq!(doc["measurement"]["source"]["x"], 50.263);
    for plane in ["3", "1"] {
        ok(&[&path, "--part", "1", "--plane", plane, "--offline", "--identify", report.to_str().unwrap(), "-o", out]);
        let (_, v) = page(&html);
        assert_eq!(v["reports"][0]["joined"], plane == "3");
        assert_eq!(v["part"], 1);
        assert_eq!(v["plane"], plane.parse::<usize>().unwrap());
        if plane == "3" {
            assert!(v["command"].as_str().unwrap().contains("--part 1 --plane 3"));
            assert_eq!(mark(&v, "d6")["position"]["x"], 50.263);
            assert!((mark(&v, "d6")["position"]["ra"].as_f64().unwrap() - 170.).abs() < 0.1);
        } else {
            assert!(v["reports"][0]["why"].as_str().unwrap().contains("plane"));
            assert_ne!(mark(&v, "d6")["position"]["x"], 50.263);
        }
    }
    for plane in ["0", "5"] {
        assert!(err(&[&path, "--part", "1", "--plane", plane, "-o", out]).contains("plane"));
    }
    let a =
        command(&["annotate", &path, "--part", "1", "--plane", "3", "--offline", "--format", "json"]).output().unwrap();
    let v: Value = serde_json::from_slice(&a.stdout).unwrap();
    assert_eq!((v["image"]["part"].as_u64(), v["image"]["plane"].as_u64()), (Some(1), Some(3)));
    assert_eq!(std::fs::read(path).unwrap(), file);
}

#[test]
fn a_coupled_sky_axis_is_pixel_only() {
    let dir = scratch("coupled");
    let (path, _) = cube(&dir, true);
    let html = dir.join("coupled.html");
    ok(&[&path, "--part", "1", "--plane", "3", "--offline", "-o", html.to_str().unwrap()]);
    let (_, v) = page(&html);
    assert!(v["no_sky"].as_str().unwrap().contains("CD1_4"));
    assert!(v["command"].is_null());
    assert_eq!(v["detections"], 72);
    assert!(err(&[&path, "--part", "1", "--plane", "3", "--online", "-o", html.to_str().unwrap()]).contains("CD1_4"));
    let mut bytes = std::fs::read(&path).unwrap();
    let i = bytes.windows(8).position(|raw| raw == b"CD1_4   ").unwrap();
    bytes[i..i + 8].copy_from_slice(b"PC001004");
    std::fs::write(&path, bytes).unwrap();
    let legacy = dir.join("legacy.html");
    ok(&[&path, "--part", "1", "--plane", "3", "--offline", "-o", legacy.to_str().unwrap()]);
    let (_, v) = page(&legacy);
    assert!(v["no_sky"].as_str().unwrap().contains("PC001004"));
    assert!(v["command"].is_null());
}

#[test]
fn local_cutout_uses_the_viewers_hdu_and_plane() {
    let dir = scratch("local-cutout");
    let (path, file) = cube(&dir, false);
    let png = dir.join("slice.png");
    let run = |part: &str, plane: &str| {
        command(&[
            "cutout",
            &path,
            "170",
            "20",
            "--no-survey",
            "--part",
            part,
            "--plane",
            plane,
            "--threads",
            "2",
            "--size",
            "240",
            "-o",
            png.to_str().unwrap(),
        ])
        .output()
        .unwrap()
    };
    for (part, plane) in [("1", "0"), ("1", "5"), ("2", "1"), ("0", "1")] {
        assert!(!run(part, plane).status.success());
        assert!(!png.exists());
    }
    let render = |plane: &str| {
        let r = run("1", plane);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let png = std::fs::read(&png).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap()) as usize;
        assert_eq!(width, 504, "one 480-pixel panel with two margins");
        // Compare the local pixels. The caption identifies the plane and
        // changes even when two slices contain exactly the same samples.
        use std::io::Read;
        let mut pixels = vec![0; (width * 3 + 1) * 500];
        flate2::read::ZlibDecoder::new(&png[41..]).read_exact(&mut pixels).unwrap();
        pixels
    };
    let first = render("1");
    assert!(render("2") == first);
    assert!(render("3") != first);
    assert!(render("4") == first);
    assert_eq!(std::fs::read(&path).unwrap(), file);
}

#[test]
fn survey_layers_use_the_primary_grid_and_never_change_primary_measurements() {
    let dir = scratch("multisurvey");
    let fits = dir.join("Band & B.fits");
    let html = dir.join("comparison.html");
    let baseline = dir.join("primary.html");
    let mut bytes = std::fs::read(SKY).unwrap();
    // Offset by exactly 12 pixels on the primary grid.
    let card = bytes.as_chunks_mut::<80>().0.iter_mut().find(|c| c.starts_with(b"CRPIX1  ")).unwrap();
    card[10..30].copy_from_slice(b"               140.5");
    std::fs::write(&fits, &bytes).unwrap();
    ok(&[SKY, "--offline", "-o", baseline.to_str().unwrap()]);
    ok(&[SKY, "--offline", "--overlay", fits.to_str().unwrap(), "--overlay", SKY, "-o", html.to_str().unwrap()]);
    let (page_text, with) = page(&html);
    let primary = page(&baseline).1;
    for key in ["marks", "picture", "values", "sky", "detections", "file"] {
        assert_eq!(with[key], primary[key], "{key}");
    }
    assert_eq!(with["overlays"][1]["picture"], primary["picture"]);
    let first = &with["overlays"][0]["checks"];
    assert_eq!(first["relation"], "Same pixels as A");
    assert_eq!(with["overlays"][1]["checks"]["relation"], "Duplicate layer");
    assert_eq!(first["rows"].as_array().unwrap().len(), 72);
    assert_eq!(with["primary_photometry"]["rows"].as_array().unwrap().len(), 72);
    for layer in with["overlays"].as_array().unwrap() {
        let c = &layer["checks"];
        assert_eq!(c["grades"].as_array().unwrap().len(), 72);
        assert!(c["grades"].as_array().unwrap().iter().all(|g| g["label"] == "Excluded"));
        assert!(c["rows"].as_array().unwrap().iter().any(|r| r["photometry"]["flux"].is_number()));
    }
    assert!(with["evidence"].as_array().unwrap().iter().all(|e| e["label"] == "Excluded"));
    assert!(first["rows"].as_array().unwrap().iter().any(|r| r["state"] == "No coverage"));
    assert_eq!(with["overlays"][0]["coverage"], 244. / 256.);
    assert!(with["overlays"][0]["label"].as_str().unwrap().ends_with("Band & B.fits"));
    assert!(!page_text.contains(dir.to_str().unwrap()));
    assert!(err(&[SKY, "--overlay", fits.to_str().unwrap(), "-o", fits.to_str().unwrap()]).contains("FITS"));
    assert_eq!(std::fs::read(&fits).unwrap(), bytes);
}

#[test]
fn a_bad_layer_cannot_produce_a_misleading_comparison_or_overwrite_a_page() {
    let dir = scratch("bad-layer");
    let out = dir.join("review.html");
    let dest = out.to_str().unwrap();
    ok(&[SKY, "-o", dest]);
    let original = std::fs::read(&out).unwrap();
    let far = "crabfits/tests/samples/wise_sky.fits";
    assert!(err(&[SKY, "--overlay", far, "-o", dest]).contains("overlap"));
    assert!(err(&[SKY, "--survey", "legacy:y", "-o", dest]).contains("no band"));
    assert_eq!(view(&[SKY, "--offline", "--survey", "legacy:g", "-o", dest]).status.code(), Some(2));
    assert_eq!(std::fs::read(out).unwrap(), original);
}
