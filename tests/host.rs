//! Exercise the public evidence API without inspecting the serialized representation.
use astrocrab::geo::Position;
use astrocrab::host::evidence::{Access, Evidence, Geometry};
use astrocrab::host::{Galaxy, Shape, rank};
use astrocrab::model::{Report, Status, decide};

const POS: Position = Position { ra: 10., dec: 2. };

fn report(id: &str, status: Status) -> Report {
    Report {
        source: id.into(),
        title: id.into(),
        country: String::new(),
        essential: None,
        status,
        detail: None,
        coverage_known: true,
        inside_footprint: Some(true),
        last_good_check: None,
        ms: 0,
        failure: None,
        attempts: vec![],
        matches: vec![],
        galaxies: vec![],
    }
}

fn galaxy(id: &str, z: Option<f64>) -> Galaxy {
    Galaxy {
        source: id.into(),
        name: "A".into(),
        pos: POS,
        reliable: true,
        redshift: z,
        shape: Some(Shape { radius_arcsec: 10., axis_ratio: 1., angle: None }),
    }
}

#[test]
fn pending_reports_qualify_the_preference_even_when_rank_called_separately() {
    let mut pgc = report("pgc", Status::Match);
    pgc.galaxies.push(galaxy("pgc", None));
    let (best, _) = rank(POS, pgc.galaxies.clone(), &[]);
    assert!(best.as_ref().unwrap().sure);
    let services = vec![pgc, report("sga", Status::Pending)];
    let evidence = Evidence::live(best.as_ref(), &services);
    let outcome = decide(POS, 1., String::new(), services, None);
    assert_eq!(evidence.geometry(), Geometry::Uncertain);
    assert_eq!(evidence.geometry(), outcome.host_evidence.geometry());
    assert_eq!(evidence.association(), "unconfirmed");
    assert_eq!(evidence.depth(), "unknown");
    assert!(evidence.review().contains(&"incomplete_search"));
    assert_eq!(evidence.action(), "check_missing_catalogues");
    let [pgc, sga] = evidence.large_galaxy_catalogues();
    assert_eq!((pgc.source, pgc.rows, pgc.supports_preferred), ("pgc", Some(1), true));
    assert_eq!((sga.coverage, sga.rows), (Access::Pending, None));
}

#[test]
fn catalogues_can_contribute_to_one_position_without_agreeing_on_a_redshift() {
    for z in [0.15, 0.01] {
        let mut pgc = report("pgc", Status::Match);
        pgc.galaxies.push(galaxy("pgc", Some(0.01)));
        let mut sga = report("sga", Status::Match);
        sga.galaxies.push(galaxy("sga", Some(z)));
        let outcome = decide(POS, 1., String::new(), vec![pgc, sga], None);
        let host = &outcome.host.as_ref().unwrap().host;
        let evidence = &outcome.host_evidence;
        assert_eq!(evidence.geometry(), Geometry::Preferred);
        assert_eq!(evidence.association(), "unconfirmed");
        assert_eq!(host.merged_from[0].redshift, Some(0.01));
        assert_eq!(host.merged_from[1].redshift, Some(z));
        if z != 0.01 {
            assert!(host.redshift.is_none() && host.separation_kpc.is_none());
            assert!(evidence.review().contains(&"merged_redshifts_differ"));
            assert!(evidence.review().contains(&"limited_corroboration"));
            assert_eq!(evidence.action(), "review_catalogue_redshifts");
        } else {
            assert_eq!(host.redshift, Some(z));
            assert!(!evidence.review().contains(&"merged_redshifts_differ"));
        }
        let doc = serde_json::to_value(outcome).unwrap();
        assert_eq!(serde_json::to_value(Evidence::saved(&doc)).unwrap(), doc["host_evidence"]);
    }
}

#[test]
fn documented_local_review_exposes_the_same_next_step_in_text_and_json() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("host-example");
    std::fs::create_dir_all(&dir).unwrap();
    let document = include_str!("../docs/host.md").replace("\r\n", "\n");
    let mut examples = document.split("```json\n").skip(1);
    for file in ["answer.json", "limits.json"] {
        let (body, _) = examples.next().unwrap().split_once("```").unwrap();
        std::fs::write(dir.join(file), body).unwrap();
    }
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    cmd.current_dir(&dir).env("ASTROCRAB_DATA", &dir).args(["host", "answer.json", "--context", "limits.json"]);
    let text = cmd.output().unwrap();
    assert!(text.status.success(), "{}", String::from_utf8_lossy(&text.stderr));
    assert!(String::from_utf8_lossy(&text.stdout).contains("review the discrepant spectra"));
    let json = cmd.arg("--json").output().unwrap();
    assert!(json.status.success(), "{}", String::from_utf8_lossy(&json.stderr));
    let result: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(result["action"], "review_redshift_tension");
    assert_eq!(result["association"], "unconfirmed");
    assert_eq!(result["context_limits"][0]["state"], "too_shallow");
}
