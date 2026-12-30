//! All inputs are local. The network batch has separate mock tests in field::online.
use astrocrab::annotate::load_catalogue;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
impl Work {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("field-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::copy("site/sky.fits", dir.join("sky.fits")).unwrap();
        Self(dir)
    }
    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), bytes).unwrap();
    }
    fn file(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(name)).unwrap()).unwrap()
    }
    fn run(&self, args: &[&str], code: i32) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
            .current_dir(&self.0)
            .env("ASTROCRAB_DATA", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .args(["field", "--format", "json", "--threads", "1"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{args:?} {}", String::from_utf8_lossy(&output.stderr));
        if code == 0 || code == 3 { serde_json::from_slice(&output.stdout).unwrap() } else { Value::Null }
    }
    fn input(&self, flags: &[&str], code: i32) -> Value {
        let mut args = vec!["sky.fits", "--offline"];
        args.extend_from_slice(flags);
        self.run(&args, code)
    }
}

#[test]
fn three_sources_keep_three_original_positions_and_one_group_with_no_automatic_network() {
    let w = Work::new("one");
    let empty = w.run(&["sky.fits"], 0);
    assert_eq!(empty["counts"]["unobserved"], 72);
    assert_eq!(empty["counts"]["responses"], 0);
    assert_eq!(empty["counts"]["requests"], 0);
    assert_eq!(empty["counts"]["unmatched"], 0);
    assert_eq!(empty["catalogue"]["complete"], false);
    assert_eq!(empty["detections"][5]["name"], "d6");
    assert_eq!(empty["image"]["width"], 256);
    assert_eq!(empty["image"]["sha256"], "f9e9c2bcb764b5b6e77279c29a3855ee9327f86f327daaed16422b92a150aad5");
    w.put("a.csv","name,ra,dec,source,title,class,kind,z,mag,band,extra\nA,150.1056981,2.1931705,ned,NED,G,galaxy,0.12,18,r,proof\n");
    w.put("b.csv","name,ra,dec,source,kind,mag,band\nB,150.1056971,2.1931706,simbad,galaxy,20,B\nC,150.1056961,2.1931709,C3,galaxy,21,R\nOther,150.1,2.2,C3,star,17,G\n");
    let r = w.input(
        &[
            "--catalogue",
            "a.csv",
            "--catalogue",
            "b.csv",
            "--report",
            "r.json",
            "--save-catalogue",
            "data.json",
            "--csv",
            "pairs.csv",
        ],
        0,
    );
    assert_eq!(w.file("r.json"), r);
    let records = &r["catalogue"]["objects"];
    let d = &r["detections"][5];
    assert_eq!(d["status"], "matched");
    assert_eq!(d["groups"], 1);
    assert_eq!(d["source_count"], 3);
    assert_eq!(d["matches"].as_array().unwrap().len(), 3);
    for m in d["matches"].as_array().unwrap() {
        assert_eq!(m["group"], 1);
        assert_eq!(m["mutual"], true);
        assert_eq!(m["ambiguous"], false);
        assert!(m["offset_arcsec"].as_f64().unwrap() < 0.01);
    }
    assert_eq!(records[0]["detection_ids"], json!([6]));
    assert_eq!(records[0]["source"], "ned");
    assert_eq!(records[0]["title"], "NED");
    assert_eq!(records[0]["redshift"], 0.12);
    assert_eq!(records[0]["data"][10], "proof");
    assert_eq!(records[0]["url_kind"], "object");
    assert_eq!(records[1]["magnitude"], 20.);
    assert_eq!(records[1]["band"], "B");
    assert!(records[1]["redshift"].is_null());
    assert_ne!(records[0]["ra"], records[1]["ra"]);
    assert_eq!(r["counts"]["catalogue_only"], 1);
    let mut csv = csv::Reader::from_path(w.0.join("pairs.csv")).unwrap();
    let rows = csv.deserialize::<std::collections::BTreeMap<String, String>>().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(rows.iter().filter(|row| row["detection"] == "d6").count(), 3);
    assert!(rows.iter().any(|row| row["source_title"] == "NED" && row["name"] == "A" && row["redshift"] == "0.12"));
    for file in ["r.json", "data.json"] {
        let local = load_catalogue(&w.0.join(file), 1).unwrap();
        assert_eq!(local.format, "field JSON");
        assert_eq!(local.objects.len(), 4);
        let replay = w.input(&["--catalogue", file], 0);
        assert_eq!(replay["counts"], r["counts"]);
        assert_eq!(replay["detections"][5]["groups"], 1);
        assert_eq!(replay["catalogue"]["objects"][1]["data"], records[1]["data"]);
        assert_eq!(replay["catalogue"]["services"][0]["inputs"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn rival_objects_and_ties_are_not_silently_discarded() {
    let w = Work::new("many");
    w.put("crowd.csv","name,ra,dec,source,kind\nA,150.1056981,2.1931705,s1,star\nB,150.1056981,2.1931705,s1,star\nC,150.1058981,2.1931705,s2,galaxy\n");
    let r = w.input(&["--catalogue", "crowd.csv"], 0);
    let d = &r["detections"][5];
    assert_eq!(d["status"], "ambiguous");
    assert_eq!(d["groups"], 3);
    assert_eq!(d["source_count"], 2);
    assert_eq!(d["matches"][0]["nearest"], false);
    assert_eq!(d["matches"][1]["mutual"], false);
    assert_eq!(d["matches"][2]["ambiguous"], true);
    let r = w.input(&["--catalogue", "crowd.csv", "--match-radius", "30"], 0);
    let ids = r["catalogue"]["objects"][0]["detection_ids"].as_array().unwrap();
    assert!(ids.len() > 1);
    for id in ids {
        let d = &r["detections"][id.as_u64().unwrap() as usize - 1];
        assert_eq!(d["status"], "ambiguous");
        assert!(d["matches"].as_array().unwrap().iter().any(|m| m["record_id"] == 1 && m["shared"] == true));
    }
}

#[test]
fn acquisition_without_wcs_saves_a_reusable_star_subset_and_checks_new_coverage() {
    let w = Work::new("cone");
    w.put("stars.csv","name,ra,dec,source,kind,mag,error_arcsec\nG1,150.105698,2.1931705,gaia,unknown,15,0.003\nB,150.105699,2.1931706,s2,star,16,0.02\nG2,150.105700,2.1936706,gaia,unknown,17,0.8\nA,150.1011266,2.1907410,s1,variable,18,0.3\nX,150.1,2.2,ned,galaxy,18,0.3\n");
    let r = w.run(
        &[
            "--offline",
            "--centre",
            "150.1,2.2",
            "--radius",
            "52",
            "--catalogue",
            "stars.csv",
            "--save-stars",
            "ref.json",
            "--save-catalogue",
            "all.json",
        ],
        0,
    );
    assert!(r["image"].is_null());
    assert_eq!(r["counts"]["detections"], 0);
    assert_eq!(r["counts"]["records"], 5);
    let stars = load_catalogue(&w.0.join("ref.json"), 1).unwrap();
    assert_eq!(stars.format, "field stars JSON");
    assert_eq!(stars.objects.len(), 2);
    assert_eq!(stars.objects[0].name, "G1");
    assert_eq!(stars.objects[0].kind, Some(astrocrab::model::Kind::Unknown));
    assert_eq!(stars.objects[1].name, "A");
    assert_eq!(w.file("ref.json")["catalogue"]["selection"]["gaia_position_only"], 1);
    let good = w.input(&["--catalogue", "all.json"], 0);
    assert_eq!(good["counts"]["responses"], 4);
    let small = w.input(&["--catalogue", "all.json", "--match-radius", "20"], 3);
    assert_eq!(small["catalogue"]["complete"], false);
    assert_eq!(small["catalogue"]["services"][0]["coverage"], "partial");
    let far = w.run(&["--centre", "150.55,2.2", "--radius", "50", "--catalogue", "all.json"], 3);
    assert_eq!(far["catalogue"]["services"][0]["coverage"], "outside");
}

#[test]
fn failed_and_truncated_legacy_services_are_not_relabelled_as_empty() {
    let w = Work::new("legacy");
    w.put(
        "region.json",
        json!({"position":{"ra":150.1,"dec":2.2},"radius_arcsec":60.,"asked":["a","b","c"],
        "failed":[["b","truncated answer"],["c","no reply"]],"objects":[{"position":{"ra":150.1056981,"dec":2.1931705},
        "sources":["a"],"name":"ref","kind":"galaxy","redshift":{"value":0.22,"source":"a"}}]})
        .to_string(),
    );
    let r = w.input(&["--catalogue", "region.json", "--save-catalogue", "saved.json"], 3);
    assert_eq!(r["counts"]["failed_services"], 1);
    assert_eq!(r["counts"]["truncated_services"], 1);
    assert_eq!(r["counts"]["responses"], 1);
    assert_eq!(r["catalogue"]["objects"][0]["redshift"], 0.22);
    assert_eq!(w.input(&["--catalogue", "saved.json"], 3)["counts"], r["counts"]);
    w.put(
        "annotate.json",
        json!({"schema":"astrocrab.annotate","version":1,"catalogue":{"complete":false,
        "summary":{"services":{"asked":["dead"],"failed":[{"source":"dead","why":"offline"}]}},"objects":[]}})
        .to_string(),
    );
    let r = w.input(&["--catalogue", "annotate.json"], 3);
    assert_eq!(r["counts"]["responses"], 0);
    assert_eq!(r["counts"]["unobserved"], 72);
    w.put("empty.csv", "ra,dec,name\n");
    let r = w.input(&["--catalogue", "empty.csv"], 0);
    assert_eq!(r["counts"]["responses"], 1);
    assert_eq!(r["counts"]["unmatched"], 72);
}

#[test]
fn motions_need_an_image_epoch_and_replay_starts_from_the_reference() {
    let w = Work::new("epoch");
    w.put("pm.csv", "name,ra,dec,ref_epoch,pmra,pmdec,kind\nFast,150.1056981,2.1931705,2000,110,12,star\n");
    let undated = w.input(&["--catalogue", "pm.csv", "--save-catalogue", "pm.json"], 0);
    assert_eq!(undated["counts"]["withheld"], 1);
    assert_eq!(undated["counts"]["unobserved"], 72);
    let mut bytes = fs::read(w.0.join("sky.fits")).unwrap();
    let card = bytes.as_chunks_mut::<80>().0.iter_mut().find(|card| card.starts_with(b"COMMENT")).unwrap();
    card.copy_from_slice(format!("{:<80}", "DATE-OBS= '2024-01-01T00:00:00'").as_bytes());
    w.put("sky.fits", bytes);
    let dated = w.input(&["--catalogue", "pm.json", "--report", "dated.json"], 0);
    let moved = &dated["catalogue"]["objects"][0];
    assert!(moved["match_ra"].as_f64().unwrap() > moved["ra"].as_f64().unwrap() + 0.0007);
    let replay = w.input(&["--catalogue", "dated.json"], 0);
    assert_eq!(replay["catalogue"]["objects"][0]["match_ra"], moved["match_ra"]);
    assert_eq!(replay["counts"]["withheld"], 0);
}

#[test]
fn rejects_bad_inputs_and_preflights_every_output_before_creating_any() {
    let w = Work::new("paths");
    w.put("ref.csv", "ra,dec\n150.1,2.2\n99,999\n");
    let r = w.input(&["--catalogue", "ref.csv"], 3);
    assert_eq!(r["counts"]["rejected"], 1);
    assert_eq!(r["catalogue"]["rejected"][0]["row"], 2);
    w.input(&["--report", "first.json", "--save-catalogue", "./first.json"], 1);
    w.input(&["--report", "first.json", "--csv", "ref.csv"], 1);
    w.input(&["--report", "sky.fits"], 1);
    assert!(!w.0.join("first.json").exists());
    w.input(&["--plane", "2"], 1);
    w.input(&["--match-radius", "601"], 2);
    w.run(&["--centre", "150,2", "--radius", "7201", "--catalogue", "ref.csv"], 2);
    w.run(&["--offline", "--online", "sky.fits"], 2);
}

#[test]
fn the_rounded_annotate_cone_cannot_prove_that_even_its_own_frame_is_clipped() {
    let w = Work::new("rounded");
    w.put(
        "old.json",
        json!({"schema":"astrocrab.annotate","version":1,"catalogue":{"complete":true,
        "summary":{"services":{"asked":["a","b"],"query":{"ra":150.1,"dec":2.2,"radius_arcsec":48.4}}},
        "objects":[{"ra":150.1056981,"dec":2.1931705,"name":"combined","sources":["a","b"]}]}})
        .to_string(),
    );
    let r = w.input(&["--catalogue", "old.json"], 0);
    assert_eq!(r["catalogue"]["services"][0]["coverage"], "unknown");
    assert_eq!(r["catalogue"]["services"][1]["status"], "ok");
    assert_eq!(r["catalogue"]["objects"][0]["flags"], json!(["combined_input"]));
    assert_eq!(r["catalogue"]["complete"], false);
    assert_eq!(r["counts"]["records"], 1);
    let larger = w.input(&["--catalogue", "old.json", "--match-radius", "4"], 3);
    assert_eq!(larger["catalogue"]["services"][0]["coverage"], "partial");
}

#[test]
fn a_truncated_service_stays_visible_on_replay_and_inconsistent_claims_are_rejected() {
    let w = Work::new("service-replay");
    w.put("catalogue.csv", "name,ra,dec,source,kind\nA,150.1056981,2.1931705,vizier:Example/table,unknown\n");
    let mut r = w.input(&["--catalogue", "catalogue.csv"], 0);
    let s = &mut r["catalogue"]["services"][0];
    s["status"] = json!("truncated");
    s["reason"] = json!("OVERFLOW");
    s["received"] = json!(2);
    s["row_limit"] = json!(1);
    w.put("saved.json", r.to_string());
    let saved = w.input(&["--catalogue", "saved.json", "--report", "layer.json"], 3);
    assert_eq!(saved["counts"]["truncated_services"], 1);
    assert_eq!(saved["counts"]["responses"], 1);
    assert_eq!(saved["counts"]["matched"], 1);
    assert_eq!(saved["catalogue"]["complete"], false);
    let view = || {
        Command::new(env!("CARGO_BIN_EXE_astrocrab"))
            .current_dir(&w.0)
            .env("ASTROCRAB_DATA", &w.0)
            .env("CI", "1")
            .args([
                "view",
                "sky.fits",
                "--offline",
                "--no-open",
                "--threads",
                "1",
                "--field-report",
                "layer.json",
                "-o",
                "view.html",
            ])
            .output()
            .unwrap()
    };
    let result = view();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let html = fs::read_to_string(w.0.join("view.html")).unwrap();
    let data: Value =
        serde_json::from_str(html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0).unwrap();
    assert_eq!(data["field"]["counts"]["truncated_services"], 1);
    assert_eq!(data["field"]["catalogue"]["services"][0]["reason"], "OVERFLOW");
    assert_eq!(data["field"]["catalogue"]["objects"][0]["source"], "vizier:Example/table");
    fs::remove_file(w.0.join("view.html")).unwrap();

    for (field, bad) in
        [("status", json!("empty")), ("status", json!("ok")), ("received", json!(0)), ("rejected", json!(2))]
    {
        let mut bad_report = saved.clone();
        bad_report["catalogue"]["services"][0][field] = bad;
        w.put("layer.json", bad_report.to_string());
        assert!(!view().status.success());
        w.input(&["--catalogue", "layer.json"], 1);
    }
    let mut hidden = saved;
    hidden["counts"]["truncated_services"] = json!(0);
    w.put("layer.json", hidden.to_string());
    assert!(!view().status.success());
    assert!(!w.0.join("view.html").exists());
}

// Controlled omissions from a real image exercise the review gate, not the
// absolute accuracy of its header. The synthetic rows come from that header.
fn review_fixture(w: &Work) {
    let source = w.input(&[], 0);
    assert_eq!(source["discover"]["review_ids"], json!([]));
    assert_eq!(source["counts"]["unobserved"], 72);
    for (name, offset) in [("gaia", 0.), ("second", 0.02), ("shift", 0.7), ("gaia_vizier", 0.02), ("duplicate", 0.)] {
        let mut csv = String::from("# astrocrab-cone 150.1 2.2 80\nname,ra,dec,source,kind\n");
        for d in source["detections"].as_array().unwrap() {
            if matches!(d["id"].as_u64(), Some(31 | 35 | 41)) {
                continue;
            }
            csv.push_str(&format!(
                "{},{},{},{name},star\n",
                d["name"],
                d["ra"].as_f64().unwrap() + offset / 3600.,
                d["dec"]
            ));
        }
        if name == "second" {
            w.put("unknown.csv", csv.split_once('\n').unwrap().1);
        }
        w.put(&format!("{name}.csv"), csv);
    }
}

#[test]
fn discover_ranks_reproducible_omissions_and_recomputes_a_tampered_queue() {
    let w = Work::new("review");
    review_fixture(&w);
    let mut r =
        w.input(&["--catalogue", "gaia.csv", "--catalogue", "second.csv", "--discover", "--csv", "pairs.csv"], 0);
    assert_eq!(r["plate_check"]["status"], "consistent");
    let expected = r["discover"].clone();
    let ids = expected["review_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 3, "{expected}");
    let mut last = f64::INFINITY;
    for (rank, id) in ids.iter().enumerate() {
        let d = &r["detections"][id.as_u64().unwrap() as usize - 1];
        assert_eq!(d["discovery"]["rank"], rank + 1);
        assert_eq!(d["status"], "unmatched");
        let snr = d["measured"]["snr"].as_f64().unwrap();
        assert!(snr <= last);
        last = snr;
    }
    let csv = fs::read_to_string(w.0.join("pairs.csv")).unwrap();
    assert_eq!(csv.matches(",review,").count(), 3);
    r["discover"]["review_ids"] = json!([1]);
    r["detections"][0]["discovery"] = json!({"state":"review","rank":1});
    r["plate_check"]["status"] = json!("conflict");
    w.put("review.json", r.to_string());
    let output = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .current_dir(&w.0)
        .args(["view", "sky.fits", "--offline", "--no-open", "--field-report", "review.json", "-o", "view.html"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let html = fs::read_to_string(w.0.join("view.html")).unwrap();
    let data: Value =
        serde_json::from_str(html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0).unwrap();
    assert_eq!(data["field"]["discover"], expected);
    assert_eq!(data["field"]["detections"][0]["discovery"]["state"], "matched");
}

#[test]
fn discover_rejects_repeated_survey_unknown_coverage_conflict_and_narrow_radius() {
    let w = Work::new("gates");
    review_fixture(&w);
    for (name, reason, code) in [
        ("shift.csv", "plate_conflict", 3),
        ("unknown.csv", "incomplete_search", 0),
        ("gaia_vizier.csv", "insufficient_catalogues", 0),
        ("duplicate.csv", "insufficient_catalogues", 0),
    ] {
        let r = w.input(&["--catalogue", "gaia.csv", "--catalogue", name], code);
        assert_eq!(r["discover"]["review_ids"], json!([]));
        assert!(r["discover"]["blocked_by"].as_array().unwrap().contains(&json!(reason)), "{name}");
        if code == 3 {
            assert!(
                r["detections"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|d| d["matches"].as_array().unwrap())
                    .all(|m| m["sigma"].is_null())
            );
        }
    }
    let r = w.input(&["--catalogue", "gaia.csv", "--catalogue", "second.csv", "--match-radius", "0.1"], 0);
    assert_eq!(r["discover"]["held"], 3);
    assert_eq!(r["detections"][30]["discovery"]["reasons"], json!(["small_match_radius"]));
    w.put("bad-cone.csv", "# astrocrab-cone 150.1 2.2 5\nra,dec\n20,30\n");
    w.input(&["--catalogue", "bad-cone.csv"], 1);
    let r = w.input(
        &["--catalogue", "gaia.csv", "--catalogue", "second.csv", "--reserve-check", "--save-stars", "stars.json"],
        0,
    );
    assert_eq!(r["counts"]["responses"], 2);
    let stars = w.file("stars.json");
    assert_eq!(stars["catalogue"]["selection"]["single_survey_fit"], true);
    assert!(stars["catalogue"]["objects"].as_array().unwrap().iter().all(|o| o["source"] == "gaia"));
}
