//! The saved layer is a report on a particular measurement, not a generic catalogue.
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Work {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("view-field-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        fs::copy("site/sky.fits", path.join("image.fits")).unwrap();
        fs::write(path.join("test.csv"),
            "ra,dec,name,source,kind,mag,band,extra\n150.1056981,2.1931705,A,one,galaxy,18,r,proof\n150.1056971,2.1931706,B,two,galaxy,20,B,</script>\n150.1056961,2.1931709,C,three,galaxy,21,R,data\n150.1,2.2,D,three,star,17,G,last\n").unwrap();
        Self(path)
    }

    fn call(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_astrocrab"))
            .args(args)
            .current_dir(&self.0)
            .env("ASTROCRAB_DATA", &self.0)
            .env("CI", "1")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .unwrap()
    }

    fn create(&self, extra: &[&str]) -> Value {
        let mut args = vec!["field", "image.fits", "--offline", "--threads", "1", "--report", "field.json"];
        args.extend_from_slice(extra);
        let r = self.call(&args);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice(&fs::read(self.0.join("field.json")).unwrap()).unwrap()
    }

    fn make(&self) -> Output {
        self.call(&[
            "view",
            "image.fits",
            "--no-open",
            "--offline",
            "--threads",
            "1",
            "--field-report",
            "field.json",
            "-o",
            "page.html",
        ])
    }

    fn page(&self) -> Value {
        let out = self.make();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let html = fs::read_to_string(self.0.join("page.html")).unwrap();
        assert!(!html.contains(self.0.to_str().unwrap()));
        assert!(html.contains("default-src 'none'"));
        let data = html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0;
        serde_json::from_str(data).unwrap()
    }
}

#[test]
fn three_catalogues_reproduce_with_one_click_target_and_original_values() {
    let dir = Work::new("evidence");
    let mut r = dir.create(&["--catalogue", "test.csv"]);
    r["catalogue"]["objects"][0]["url"] = json!("file:///untrusted");
    r["catalogue"]["objects"][0]["x"] = json!(9999);
    dir.save(&r);
    let p = dir.page();
    let f = &p["field"];
    let rows = f["catalogue"]["objects"].as_array().unwrap();
    assert_eq!(p["marks"][5]["field_id"], 6);
    assert_eq!(p["marks"][5]["field_status"], "matched");
    assert_eq!(p["marks"][5]["field_count"], 3);
    assert_eq!(f["detections"][5]["matches"].as_array().unwrap().len(), 3);
    assert_eq!(f["counts"]["records"], 4);
    assert_eq!(f["counts"]["catalogue_only"], 1);
    assert_eq!(p["marks"][72]["field_record"], 4);
    assert_eq!(rows[1]["data"][7], "</script>");
    assert_ne!(rows[0]["url"], "file:///untrusted");
    assert_ne!(rows[0]["x"], 9999);
    assert_eq!(p["marks"][5]["measured"]["magnitude"], Value::Null);
}

impl Work {
    fn save(&self, r: &Value) {
        fs::write(self.0.join("field.json"), serde_json::to_vec(r).unwrap()).unwrap();
    }
}

#[test]
fn stale_frame_and_falsified_associations_are_rejected_before_export() {
    let dir = Work::new("wrong");
    let v = dir.create(&["--catalogue", "test.csv"]);
    for (path, bad) in [
        ("/image/part", json!(1)),
        ("/image/plane", json!(2)),
        ("/image/width", json!(150)),
        ("/image/sha256", json!("different")),
        ("/detections/5/x", json!(57)),
        ("/detections/5/ra", json!(42.)),
        ("/detections/5/measured/flux", json!(-12345678.901)),
        ("/detections/5/measured/error_arcsec", json!(9876.54321)),
        ("/field/radius_arcsec", json!(10.0)),
        ("/field/dec", json!(0.0)),
        ("/detections/5/matches/0/record_id", json!(0)),
        ("/detections/5/matches/0/offset_arcsec", json!(1.)),
        ("/detections/5/status", json!("unmatched")),
        ("/catalogue/objects/0/service_id", json!(0)),
        ("/counts/matched", json!(456)),
        ("/catalogue/objects/0/ra", json!(0.)),
    ] {
        let mut r = v.clone();
        *r.pointer_mut(path).unwrap() = bad;
        dir.save(&r);
        let output = dir.make();
        assert_eq!(output.status.code(), Some(1), "{path}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(!dir.0.join("page.html").exists());
    }
}

#[test]
fn saved_settings_are_used_and_missing_coverage_stays_unknown() {
    let dir = Work::new("settings");
    let r = dir.create(&["--threshold", "8", "--min-size", "6"]);
    let p = dir.page();
    assert_eq!(p["detections"], r["counts"]["detections"]);
    assert_eq!(p["field"]["counts"]["unobserved"], p["detections"]);
    assert_eq!(p["field"]["counts"]["unmatched"], 0);
    assert_ne!(p["detections"], 72);
    let original = fs::read(dir.0.join("field.json")).unwrap();
    for extra in [
        vec!["--online"],
        vec!["--catalogue", "test.csv"],
        vec!["-o", "field.json"],
        vec!["--analyse"],
        vec!["--reference", "image.fits"],
        vec!["--threshold", "5"],
    ] {
        let mut args = vec!["view", "image.fits", "--no-open", "--field-report", "field.json"];
        args.extend(extra);
        assert!(!dir.call(&args).status.success());
        assert_eq!(fs::read(dir.0.join("field.json")).unwrap(), original);
    }
}

#[test]
fn a_group_of_catalogues_must_never_be_reduced_to_its_first_input() {
    let dir = Work::new("multiple");
    let r = dir.call(&[
        "view",
        "image.fits",
        "--catalogue",
        "test.csv",
        "--catalogue",
        "other.csv",
        "--no-open",
        "-o",
        "short.html",
    ]);
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("--field-report"));
    assert!(!dir.0.join("short.html").exists());
    let r = dir.call(&["view", "image.fits", "--catalogue", "test.csv", "--catalogue", "other.csv"]);
    assert!(!r.status.success());
    let reason = String::from_utf8_lossy(&r.stderr);
    assert!(reason.contains("--window"), "{reason}");
    #[cfg(feature = "desktop")]
    assert!(reason.contains("this is CI"), "{reason}");
}

#[test]
fn identify_uses_its_own_detection_numbers_and_the_field_keeps_its_point_error() {
    let dir = Work::new("renumbered");
    let field = dir.create(&["--threshold", "9", "--wcs-error", "1.25"]);
    let star = &field["detections"][24];
    assert_eq!(star["name"], "d25");
    let out =
        dir.call(&["identify", "image.fits", "--pixel", "94.753", "156.171", "--offline", "--threads", "1", "--json"]);
    let mut point: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(point["measurement"]["source"]["name"], "d37");
    let combined = |p: &Value| {
        fs::write(dir.0.join("point.json"), p.to_string()).unwrap();
        let out = dir.call(&[
            "view",
            "image.fits",
            "--no-open",
            "--offline",
            "--threads",
            "1",
            "--field-report",
            "field.json",
            "--identify",
            "point.json",
            "-o",
            "joined.html",
        ]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let html = fs::read_to_string(dir.0.join("joined.html")).unwrap();
        serde_json::from_str::<Value>(html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0)
            .unwrap()
    };
    let page = combined(&point);
    assert_eq!(page["reports"][0]["to"], "d25");
    assert_eq!(page["marks"][24]["reports"][0]["basis"], "measured");
    assert!(page["marks"][36]["reports"].is_null());
    assert_eq!(page["point_wcs_error_arcsec"], 1.25);
    assert!(page["command"].as_str().unwrap().contains("--wcs-error 1.25"));
    point["measurement"]["source"]["name"] = json!("d25");
    assert_eq!(combined(&point)["reports"][0]["joined"], false);
    point["measurement"]["source"]["name"] = json!("d37");
    point["measurement"]["window"]["x"][0] = json!(2);
    assert_eq!(combined(&point)["reports"][0]["joined"], false);
}
