use super::*;
use std::fs;

fn survey() -> Survey {
    let path = "/sensitive/location/a.fits";
    let doc = json!({
        "positions":[
            {"id":1,"ra":30.0,"dec":-12.5,"catalogue":"not_asked","state":"repeated","review":false,"records":[]},
            {"id":2,"ra":31.0,"dec":-12.4,"catalogue":"no_entry_in_local_files","state":"repeated","review":true,
                "records":[{"frame":1,"state":"measured","detections":[{"snr":5.5}]}]},
            {"id":3,"ra":40.0,"dec":-12.4,"catalogue":"no_entry_in_local_files","state":"motion","review":false,
                "records":[{"frame":1,"state":"motion","detections":[{"track":1,"id":7,"ra":40.0,"dec":-12.4}]}]},
            {"id":4,"ra":41.0,"dec":-12.4,"catalogue":"incomplete_catalogues","state":"flagged","review":false}
        ],
        "frames":[{"frame":1,"file":path,"sha256":"abc","part":1,"plane":3}],
        "tracks":[{"id":1,"ambiguous":false,"detections":[{"frame":1,"detection":7,"ra":40.0,"dec":-12.4},{"frame":2,"ra":41.0,"dec":-12.1}]}],
        "catalogues":{"notes":["<script>bad()</script>"]},
        "skipped":[{"file":"/sensitive/location/b.fits","reason":"/sensitive/location/b.fits has no WCS"}]
    });
    Survey {
        doc,
        files: vec![Input { path: path.into(), hash: "abc".into() }],
        catalogue: None,
        slice: Slice { part: 1, plane: 3, threads: 1 },
        key: "a".repeat(64),
        indices: vec![0],
    }
}

#[test]
fn filters_keep_unknown_coverage_separate_and_tracks_move_only_in_motion_mode() {
    let mut r = Review::new(survey());
    assert_eq!(r.current(), Some(1));
    r.filter(Filter::Unmatched);
    assert_eq!(r.queue, [1, 2]);
    r.step(-1);
    assert_eq!(r.current(), Some(2));
    r.filter(Filter::Tracks);
    assert_eq!(r.queue, [2]);
    assert_eq!(r.position(2, 2, Pane::Motion).unwrap().ra, 41.);
    assert_eq!(r.position(2, 2, Pane::Curve).unwrap().ra, 40.);
    assert!(r.position(2, 3, Pane::Motion).is_none());
    r.filter(Filter::All);
    r.step(-1);
    assert_eq!(r.current(), Some(3));
    r.filter(Filter::Saved);
    r.step(1);
    assert!(r.current().is_none());
}

#[test]
fn evidence_never_migrates_with_the_cursor_and_drafts_remain_per_object() {
    let mut r = Review::new(survey());
    r.filter(Filter::All);
    r.evidence.curve = Some(Arc::new(Curve { doc: Value::Null, stars: None }));
    r.ledger.drafts.insert(0, ledger::Decision { class: 2, note: "first".into() });
    let mut obs = Observatory { review: Some(Box::new(r)), ..Default::default() };
    obs.change(|r| r.step(1));
    let r = obs.review.as_mut().unwrap();
    assert!(r.evidence.curve.is_none());
    assert_eq!(r.ledger.decision(1), ledger::Decision::default());
    r.filter(Filter::Drafts);
    assert_eq!(r.current(), Some(0));
    assert_eq!(r.ledger.decision(0).note, "first");
}

#[test]
fn review_files_are_immutable_and_bound_to_the_exposure_set_coordinates_and_slice() {
    let folder = std::env::temp_dir().join(format!(
        "astrocrab-review-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    fs::create_dir(&folder).unwrap();
    let mut s = survey();
    let mut ledger = Ledger::default();
    let note = ledger::Decision { class: 3, note: "check again".into() };
    ledger.drafts.insert(1, note.clone());
    let bytes = ledger::record(&s, 1, &note, Value::Null).unwrap();
    assert!(ledger.save(&s, 0, &bytes, &folder).is_err());
    let first = ledger.save(&s, 1, &bytes, &folder).unwrap();
    let first_path = folder.join(&first);
    assert!(ledger::write_new(&first_path, b"changed").is_err());
    let mut other = Ledger::default();
    let competing = ledger::Decision { class: 1, note: "other window".into() };
    other.drafts.insert(1, competing.clone());
    let conflict = ledger::record(&s, 1, &competing, Value::Null).unwrap();
    assert!(other.save(&s, 1, &conflict, &folder).is_err());
    assert_eq!(other.saved[&1], note);
    assert_eq!(other.drafts[&1], competing);
    assert!(other.conflicts.contains(&1));
    assert_eq!(fs::read(&first_path).unwrap(), bytes);
    assert_eq!(Ledger::read(&s, &folder).saved[&1], note);
    let next = ledger::Decision { class: 6, ..note };
    ledger.drafts.insert(1, next.clone());
    let bytes2 = ledger::record(&s, 1, &next, Value::Null).unwrap();
    let second = ledger.save(&s, 1, &bytes2, &folder).unwrap();
    assert_ne!(first, second);
    assert_eq!(Ledger::read(&s, &folder).decision(1), next);
    let mut corrupt: Value = serde_json::from_slice(&bytes2).unwrap();
    corrupt["decision"]["note"] = json!("tampered");
    fs::write(folder.join(second), corrupt.to_string()).unwrap();
    let restored = Ledger::read(&s, &folder);
    assert_eq!(restored.ignored, 1);
    assert_eq!(restored.decision(1).class, 3);
    s.slice.plane = 4;
    assert!(Ledger::read(&s, &folder).saved.is_empty());
    s.slice.plane = 3;
    s.doc["positions"][1]["ra"] = json!(30.);
    assert!(Ledger::read(&s, &folder).saved.is_empty());
    s = survey();
    s.files[0].hash = "other".into();
    assert!(Ledger::read(&s, &folder).saved.is_empty());
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn report_escapes_catalogues_and_notes_and_drops_paths() {
    let s = survey();
    let note = ledger::Decision { class: 1, note: "</pre><script>alert()</script> A & B".into() };
    let html = String::from_utf8(report::html(&s, 1, &note, true, &Evidence::default()).unwrap()).unwrap();
    assert!(html.contains("Object 2") && html.contains("Follow up"));
    assert!(html.contains("A &amp; B") && html.contains("&lt;script&gt;bad()"));
    assert!(!html.contains("<script") && !html.contains("/sensitive/location/"));
    assert!(html.contains("default-src 'none'") && html.contains("data:image/png;base64,"));
    assert!(html.contains("a.fits") && html.contains("b.fits"));
}

#[test]
fn an_empty_reference_never_launches_the_survey_branch() {
    assert!(Control::default().run("compare", 1, &[], &["sky.fits"]).is_err());
}

#[test]
fn crossings_and_stationary_neighbours_never_inherit_a_track() {
    for reverse in [false, true] {
        for kind in ["crossing", "two epochs", "stationary", "nearby", "ambiguous fit", "wrong id", "duplicate frame"] {
            let mut s = survey();
            let mut second = s.doc["tracks"][0].clone();
            second["id"] = json!(2);
            second["detections"][0]["detection"] = json!(9);
            s.doc["tracks"].as_array_mut().unwrap().push(second);
            let row = &mut s.doc["positions"][2];
            let hit = json!({"track":2,"id":9,"ra":40.00001,"dec":-12.4});
            let hits = row["records"][0]["detections"].as_array_mut().unwrap();
            match kind {
                "crossing" => {
                    hits.push(hit);
                    if reverse {
                        hits.reverse();
                    }
                }
                "two epochs" => {
                    let records = row["records"].as_array_mut().unwrap();
                    records.push(json!({"frame":2,"state":"motion","detections":[hit]}));
                    if reverse {
                        records.reverse();
                    }
                }
                "stationary" => {
                    hits.push(json!({"id":8,"ra":40.0,"dec":-12.4}));
                    if reverse {
                        hits.reverse();
                    }
                    row["state"] = json!("ambiguous");
                }
                "nearby" => row["ra"] = json!(40.00001),
                "ambiguous fit" => s.doc["tracks"][0]["ambiguous"] = json!(true),
                "wrong id" => hits[0]["id"] = json!(12),
                "duplicate frame" => s.doc["tracks"][0]["detections"][1]["frame"] = json!(1),
                _ => unreachable!(),
            }
            if reverse {
                s.doc["tracks"].as_array_mut().unwrap().reverse();
            }
            let mut r = Review::new(s);
            r.filter(Filter::Tracks);
            assert_eq!(r.current(), Some(2));
            let row = &r.survey.rows()[2];
            assert!(r.survey.track(row).is_none(), "{kind}");
            assert_eq!(r.position(2, 2, Pane::Motion).unwrap().ra, row["ra"].as_f64().unwrap(), "{kind}");
            if kind == "crossing" {
                assert_eq!(Survey::track_ids(row), [1, 2]);
                let report = report::html(&r.survey, 2, &ledger::Decision::default(), false, &r.evidence).unwrap();
                let html = String::from_utf8(report).unwrap();
                assert!(html.contains("Ambiguous motion association"));
                assert!(html.contains("&quot;track&quot;:null"));
                assert!(html.contains("&quot;nearby_track_ids&quot;:[1,2]"));
            }
        }
    }
}

#[test]
fn comparison_validates_the_whole_scan_before_loading_a_reference() {
    let mut s = survey();
    let valid = Input::read("site/sky.fits".into()).unwrap();
    let stale = Input { hash: "bad".into(), ..valid.clone() };
    for catalogue in [true, false] {
        s.files = vec![valid.clone()];
        s.catalogue = catalogue.then_some(stale.clone());
        if !catalogue {
            s.files.push(stale.clone());
        }
        let err = Pair::compare(&Control::default(), &s, 0, 1, "missing.fits".into(), None, 1).err().unwrap();
        assert!(err.contains("sky.fits changed"), "{err}");
    }
}

#[test]
fn cancelled_and_rejected_retries_preserve_the_old_data_and_settings() {
    let mut obs = Observatory { review: Some(Box::new(Review::new(survey()))), ..Default::default() };
    let file = Input::read("site/sky.fits".into()).unwrap();
    let img = crate::fits::open(&file.path).unwrap();
    let p = img.at(img.width / 2., img.height / 2.).unwrap();
    let make_pair = |doc| {
        Arc::new(Pair {
            reference: file.clone(),
            science: 1,
            scale: 0.26,
            radius: 1.5,
            doc,
            images: std::array::from_fn(|_| reference::stamp(&file, 0, 1, 1, p, 0.26).unwrap()),
        })
    };
    let pair = make_pair(json!({"reference":{"image":{"part":0,"plane":1}}}));
    let curve =
        Arc::new(Curve { doc: json!({"radius_px":4.,"points":[{"target":{"aperture":{"flux":1.0}}}]}), stars: None });
    obs.finish(Reply::Measured(curve.clone())).unwrap();
    obs.finish(Reply::Compared(pair.clone())).unwrap();
    for pane in [Pane::Reference, Pane::Curve] {
        obs.pane = pane;
        obs.analyse(&egui::Context::default(), |_| Err("interrupted".to_string()));
        assert!(obs.job.is_some());
        obs.cancel();
    }
    let empty = Arc::new(Curve { doc: json!({"radius_px":50.,"points":[{"target":null}]}), stars: None });
    assert!(obs.finish(Reply::Measured(empty)).is_err());
    let rejected = make_pair(json!({"rejected":{"cause":"bad registration"}}));
    assert!(obs.finish(Reply::Compared(rejected)).is_err());
    let evidence = &obs.review.as_ref().unwrap().evidence;
    assert!(Arc::ptr_eq(evidence.curve.as_ref().unwrap(), &curve));
    assert!(Arc::ptr_eq(evidence.pair.as_ref().unwrap(), &pair));
    let doc = evidence.describe();
    assert_eq!(doc["aperture_px"], "4.0");
    assert_eq!(doc["comparison"]["plane"], 1);
    assert_eq!(doc["comparison"]["reference"]["sha256"], file.hash);
    assert!(evidence.previous_curve && evidence.previous_pair);
    obs.finish(Reply::Measured(curve)).unwrap();
    obs.finish(Reply::Compared(pair)).unwrap();
    let evidence = &obs.review.as_ref().unwrap().evidence;
    assert!(!evidence.previous_curve && !evidence.previous_pair);
}

#[test]
fn rescanning_carries_drafts_only_to_the_same_objects() {
    let mut r = Review::new(survey());
    let note = ledger::Decision { class: 3, note: "draft".into() };
    r.ledger.drafts.insert(2, note.clone());
    let mut obs = Observatory { review: Some(Box::new(r)), ..Default::default() };
    let rescan = |s| Reply::Scanned(Box::new(Review::new(s)));
    let mut other = survey();
    other.doc["positions"][2]["ra"] = json!(48.);
    assert!(obs.finish(rescan(other)).is_err());
    let mut changed = survey();
    changed.key = "b".repeat(64);
    assert!(obs.finish(rescan(changed)).is_err());
    assert_eq!(obs.review.as_ref().unwrap().ledger.drafts[&2], note);
    let mut fresh = Review::new(survey());
    fresh.ledger.saved.insert(2, ledger::Decision::default());
    obs.finish(Reply::Scanned(Box::new(fresh))).unwrap();
    let r = obs.review.as_ref().unwrap();
    assert_eq!(r.current(), Some(2));
    assert_eq!(r.ledger.drafts[&2], note);
    assert!(r.ledger.conflicts.contains(&2));
}

#[test]
fn concurrent_saves_merge_other_objects_and_can_resolve_conflicts_without_rescanning() {
    let folder = std::env::temp_dir().join(format!(
        "astrocrab-concurrent-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    fs::create_dir(&folder).unwrap();
    let s = survey();
    let save = |ledger: &mut Ledger, i, note: &str| {
        let decision = ledger::Decision { class: 1, note: note.into() };
        ledger.drafts.insert(i, decision.clone());
        let bytes = ledger::record(&s, i, &decision, Value::Null).unwrap();
        ledger.save(&s, i, &bytes, &folder)
    };
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for i in [0, 1] {
            let action = &save;
            let gate = &ready;
            let task = move || {
                let mut ledger = Ledger::default();
                gate.wait();
                action(&mut ledger, i, &i.to_string()).unwrap();
            };
            scope.spawn(task);
        }
    });
    let mut a = Ledger::read(&s, &folder);
    let mut b = Ledger::read(&s, &folder);
    assert_eq!(a.saved[&0].note, "0");
    assert_eq!(a.saved[&1].note, "1");
    save(&mut a, 1, "first").unwrap();
    assert!(save(&mut b, 1, "second").is_err());
    assert_eq!(b.drafts[&1].note, "second");
    assert_eq!(b.saved[&1].note, "first");
    assert!(b.conflicts.contains(&1));
    save(&mut a, 0, "unrelated").unwrap();
    save(&mut b, 1, "second").unwrap();
    assert!(b.conflicts.is_empty() && b.drafts.is_empty());
    let restored = Ledger::read(&s, &folder);
    assert_eq!(restored.saved[&0].note, "unrelated");
    assert_eq!(restored.saved[&1].note, "second");
    assert_eq!(restored.ignored, 0);
    assert_eq!(folder.read_dir().unwrap().count(), 5);
    fs::remove_dir_all(&folder).unwrap();
}
