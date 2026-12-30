use super::*;
use clap::Parser;
use std::fs;

fn frame() -> Frame {
    Frame {
        path: "--online".into(),
        hash: Some("ab".repeat(32)),
        plate: None,
        part: 2,
        plane: 4,
        threads: 3,
        size: (1024, 1024),
        tiles: false,
    }
}

fn settings() -> Settings {
    #[derive(Parser)]
    struct Args {
        #[command(flatten)]
        options: Options,
    }
    Settings::new(&Args::parse_from(["view", "image.fits", "--threads", "3"]).options)
}

#[test]
fn arguments_are_local_and_cannot_turn_paths_into_options() {
    let mut s = settings();
    s.reference = "--survey".into();
    s.catalogue = "--online".into();
    s.hdu = Some(7);
    s.plane = 3;
    for tool in Tool::ALL {
        s.tool = tool;
        let plan = Plan::new(frame(), &s, Some([30., -10.])).unwrap();
        let args = plan.argv(Some("staged")).unwrap();
        let boundary = args.iter().position(|v| v == "--").unwrap();
        assert_eq!(args[boundary + 1], "./--online");
        assert!(args.contains(&"--threads=3".into()));
        assert!(!args.iter().any(|a| matches!(a.as_str(), "--online" | "--survey" | "--overwrite")));
        assert_eq!(args.contains(&"--catalogue=./--online".into()), tool.catalogue());
        if tool == Tool::Compare {
            assert_eq!(args.last().unwrap(), "./--survey");
            for flag in ["--science-plane=4", "--science-part=2", "--reference-plane=3", "--reference-part=7"] {
                assert!(args.contains(&flag.to_owned()));
            }
        } else {
            for flag in ["--part=2", "--plane=4"] {
                assert!(args.contains(&flag.to_owned()));
            }
        }
        if tool == Tool::Cutout {
            assert!(args.contains(&"--no-survey".to_owned()));
            assert_eq!(&args[boundary + 2..], ["30", "-10"]);
        }
    }
}

#[test]
fn clipboard_is_quoted_and_export_format_selects_only_the_expected_child() {
    let mut s = settings();
    s.tool = Tool::Export;
    s.catalogue = "Bob's stars.csv".into();
    s.detection.wcs_error = 1.2;
    for format in Format::ALL {
        s.format = format;
        let plan = Plan::new(frame(), &s, None).unwrap();
        let copy = plan.copy().unwrap();
        assert!(copy.contains("'--catalogue=Bob'\\''s stars.csv'"));
        assert!(copy.contains("--offline"));
        assert!(copy.contains("--wcs-error=1.2"));
        if format == Format::Html {
            assert!(copy.starts_with("astrocrab view "));
            assert!(copy.contains("--no-open"));
        } else {
            assert!(copy.starts_with("astrocrab annotate "));
            assert!(copy.contains("--format=json"));
        }
    }
    s.catalogue = "bad\nname".into();
    assert!(Plan::new(frame(), &s, None).is_err());
}

#[test]
fn html_field_evidence_replaces_catalogue_and_detection_controls() {
    let mut actions = Actions { settings: settings(), ..Default::default() };
    actions.set_catalogue(Some(Path::new("other.csv")));
    let folder = scratch();
    let path = folder.join("full.json");
    fs::write(&path, "{}").unwrap();
    actions.set_field_report(Some(&path));
    actions.settings.tool = Tool::Export;
    actions.settings.format = Format::Html;
    actions.settings.detection.match_radius = Some(2.);
    let plan = Plan::new(frame(), &actions.settings, None).unwrap();
    let cmd = plan.copy().unwrap();
    assert_eq!(plan.catalogue.as_deref(), path.to_str());
    assert!(cmd.contains("--field-report=") && cmd.contains("full.json"));
    for opt in ["--threshold", "--min-size", "--match-radius", "--catalogue", "--wcs-error"] {
        assert!(!cmd.contains(opt));
    }
    actions.settings.format = Format::Ds9;
    let cmd = Plan::new(frame(), &actions.settings, None).unwrap().copy().unwrap();
    assert!(!cmd.contains("--field-report") && cmd.contains("--catalogue=other.csv"));
    actions.settings.format = Format::Html;
    actions.dropped(Path::new("new.csv"));
    assert!(Plan::new(frame(), &actions.settings, None).unwrap().copy().unwrap().contains("--catalogue=new.csv"));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_active_report_sets_controls_once_and_a_replacement_cannot_supply_a_new_catalogue() {
    let folder = scratch();
    let report = folder.join("field.json");
    fs::write(&report, "{}").unwrap();
    let mut actions = Actions { settings: settings(), ..Default::default() };
    actions.set_catalogue(Some(&report));
    actions.set_field_report(Some(&report));
    let s = &mut actions.settings;
    let loaded =
        serde_json::json!({"threshold": 250.0, "min_size": 6, "match_radius_arcsec":1.8, "wcs_error_arcsec":0.3});
    s.initialise(&loaded);
    s.tool = Tool::Export;
    let p = Plan::new(frame(), s, None).unwrap();
    let cmd = p.copy().unwrap();
    for flag in ["--threshold=250", "--min-size=6", "--match-radius=1.8", "--wcs-error=0.3"] {
        assert!(cmd.contains(flag));
    }
    s.detection.match_radius = Some(650.);
    assert!(Plan::new(frame(), s, None).unwrap_err().contains("Auto"));
    s.detection.match_radius = None;
    s.detection.threshold = 10.;
    s.initialise(&loaded);
    assert_eq!(s.detection.threshold, 10.);
    fs::write(&report, r#"{"different":true}"#).unwrap();
    assert!(Plan::new(frame(), s, None).unwrap_err().contains("field.json changed"));
    s.format = Format::Html;
    assert!(Plan::new(frame(), s, None).unwrap_err().contains("field.json changed"));
    s.bind(None);
    assert_eq!(s.detection.threshold, 5.);
    assert_eq!(s.detection.min_size, 3);
    assert!(s.detection.match_radius.is_none());
    assert_eq!(s.detection.wcs_error, 0.5);
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn guard_against_whole_plane_analysis_in_tiles_and_incomplete_controls() {
    let mut s = settings();
    let mut large = frame();
    large.hash = None;
    large.tiles = true;
    large.size = (12_000, 12_000);
    s.reference = "ref.fits".into();
    for tool in Tool::ALL {
        s.tool = tool;
        assert_eq!(Plan::new(large.clone(), &s, Some([0., 0.])).is_ok(), tool == Tool::Cutout);
    }
    s.tool = Tool::Cutout;
    assert!(Plan::new(frame(), &s, None).is_err());
    s.tool = Tool::Compare;
    s.reference.clear();
    assert!(Plan::new(frame(), &s, None).is_err());
    s.tool = Tool::Deep;
    s.scale = Some(18);
    assert!(Plan::new(frame(), &s, None).is_err());
    s.scale = Some(17);
    assert!(Plan::new(frame(), &s, None).is_ok());
}

fn scratch() -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "astrocrab-actions-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    fs::create_dir(&folder).unwrap();
    folder
}

#[test]
fn input_replacements_and_edited_catalogues_are_detected() {
    let folder = scratch();
    let file = folder.join("frame.fits");
    let table = folder.join("stars.csv");
    fs::copy("site/sky.fits", &file).unwrap();
    fs::write(&table, b"ra,dec\n20,10\n").unwrap();
    let mut s = settings();
    s.catalogue = table.display().to_string();
    let mut f = frame();
    f.path = file.display().to_string();
    let bad = Plan::new(f.clone(), &s, None).unwrap();
    assert!(files::Inputs::read(&bad, &|| Ok(())).is_err());
    f.hash = Some(crate::identify::sha256(&f.path).unwrap());
    let plan = Plan::new(f, &s, None).unwrap();
    let inputs = files::Inputs::read(&plan, &|| Ok(())).unwrap();
    inputs.verify(&|| Ok(())).unwrap();
    fs::write(&table, b"ra,dec\n20,11\n").unwrap();
    assert!(inputs.verify(&|| Ok(())).unwrap_err().contains("stars.csv changed"));
    fs::remove_file(&file).unwrap();
    fs::write(&file, b"new input").unwrap();
    assert!(inputs.check().unwrap_err().contains("frame.fits changed"));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn cancel_during_digest_never_returns_a_partial_checksum() {
    let mut calls = 0;
    let result = crate::identify::sha256_checked("site/sky.fits", || {
        calls += 1;
        if calls > 1 { Err("Cancelled".into()) } else { Ok(()) }
    });
    assert_eq!(result.unwrap_err(), "Cancelled");
    assert_eq!(calls, 2);
}
