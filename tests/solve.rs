//! No network. Reuse an observed field to test detector-to-sky transfer.
//! Synthetic plate truth, parity and distortion are checked separately.
use astrocrab::geo::Position;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const ORIGINAL: &str = "site/sky.fits";
fn scratch(label: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("solve-{label}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
}
fn solve(target: &Path, out: &Path) -> Command {
    let mut cmd = cli();
    cmd.arg("solve").arg(target).arg("--output").arg(out).args(["--offline", "--json"]);
    cmd
}

fn success(r: Output) -> Value {
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    serde_json::from_slice(&r.stdout).unwrap()
}

fn fail(r: Output, expected: &str) {
    let error = String::from_utf8_lossy(&r.stderr);
    assert!(!r.status.success() && error.contains(expected), "{error}");
}

fn fits(path: &Path, keys: &[&str]) {
    let mut raw = vec![];
    for line in [
        "SIMPLE  =                    T",
        "BITPIX  =                  -64",
        "NAXIS   =                    2",
        "NAXIS1  =                  256",
        "NAXIS2  =                  256",
    ]
    .into_iter()
    .chain(keys.iter().copied())
    .chain(["END"])
    {
        raw.extend(format!("{line:<80}").bytes());
    }
    raw.resize(raw.len().next_multiple_of(2880), b' ');
    let image = crabfits::open(ORIGINAL).unwrap();
    let data = image.image(0).unwrap().read::<f64>().unwrap();
    for row in data.chunks(256) {
        for &v in row.iter().rev() {
            // The fraction below single precision must survive the round trip.
            raw.extend((v * (1. + 1e-10)).to_be_bytes());
        }
    }
    raw.resize(raw.len().next_multiple_of(2880), 0);
    fs::write(path, raw).unwrap();
}

#[test]
fn no_wcs_to_reflected_coordinates_without_rounding_or_resampling() {
    let d = scratch("reflect");
    let (target, out, report) = (d.join("target.fits"), d.join("output.fits"), d.join("solution.json"));
    fits(
        &target,
        &["DATE-OBS= '2020-01-01T12:00:00'", "EXPTIME =                   30", "FILTER  = 'z'", "BUNIT   = 'adu'"],
    );
    let before = fs::read(&target).unwrap();
    let result = success(
        solve(&target, &out)
            .args(["--reference", ORIGINAL, "--threads", "1", "--report"])
            .arg(&report)
            .output()
            .unwrap(),
    );
    assert_eq!(result, serde_json::from_slice::<Value>(&fs::read(report).unwrap()).unwrap());
    assert_eq!(result["input"]["had_readable_wcs"], false);
    assert_eq!(result["wcs"]["parity"], 1);
    assert_eq!(result["quality"]["absolute_error_arcsec"], Value::Null);
    assert!(result["quality"]["held_out"].as_u64().unwrap() >= 3);
    assert_eq!(fs::read(target).unwrap(), before);
    let solved = crabfits::open(&out).unwrap();
    let hdu = &solved.parts()[0];
    assert_eq!(hdu.header.text("FILTER").as_deref(), Some("z"));
    assert_eq!(hdu.header.text("DATE-OBS").as_deref(), Some("2020-01-01T12:00:00"));
    assert_eq!(hdu.header.int("BITPIX").unwrap(), Some(-64));
    let raw = fs::read(&out).unwrap();
    assert_eq!(&raw[hdu.data_offset() as usize..], &before[2880..]);
    let a = astrocrab::fits::open(ORIGINAL).unwrap();
    let b = astrocrab::fits::open(out.to_str().unwrap()).unwrap();
    for (x, y) in [(1., 1.), (200., 89.), (50., 201.), (256., 256.)] {
        assert!(a.at(257. - x, y).unwrap().separation(&b.at(x, y).unwrap()) < 0.005);
    }
}

fn catalogue(d: &Path) -> PathBuf {
    let r = cli().args(["detect", ORIGINAL, "--json", "--threads", "1"]).output().unwrap();
    assert!(r.status.success());
    let mut csv = String::from("name,ra,dec,kind,ref_epoch,pmra,pmdec\n");
    let mut objects = vec![];
    for (i, line) in std::str::from_utf8(&r.stdout).unwrap().lines().enumerate() {
        let v: Value = serde_json::from_str(line).unwrap();
        if v["flags"] != json!([]) {
            continue;
        }
        let pos = Position::new(v["ra"].as_f64().unwrap(), v["dec"].as_f64().unwrap()).unwrap();
        let pmra = 10. * i as f64;
        let reference = pos.moved(pmra, -70., -20.);
        csv.push_str(&format!("star{i},{},{},star,2000,{pmra},-70\n", reference.ra, reference.dec));
        objects.push(json!({"name":format!("star{i}"),"kind":"star","ra":pos.ra,"dec":pos.dec}));
    }
    fs::write(
        d.join("stars.json"),
        json!({"schema":"astrocrab.annotate","version":1,"catalogue":{"objects":objects}}).to_string(),
    )
    .unwrap();
    let cat = d.join("stars.csv");
    fs::write(&cat, csv).unwrap();
    cat
}

#[test]
fn catalogue_motion_wrong_prior_and_thread_reproducibility() {
    let d = scratch("catalogue");
    let target = d.join("wrong.fits");
    fits(
        &target,
        &[
            "MJD-OBS =              58849.5",
            "CTYPE1  = 'RA---TAN-SIP'",
            "CTYPE2  = 'DEC--TAN-SIP'",
            "CRPIX1  =                  100",
            "CRPIX2  =                  100",
            "CRVAL1  =                   40",
            "CRVAL2  =                   60",
            "CDELT1  =              -0.0002",
            "CDELT2  =               0.0002",
            "A_ORDER =                    2",
            "B_ORDER =                    2",
            "A_2_0   =                0.001",
            "B_0_2   =                0.001",
        ],
    );
    let cat = catalogue(&d);
    let mut outputs = vec![];
    for threads in ["1", "3"] {
        let out = d.join(format!("solved-{threads}.fits"));
        let doc =
            success(solve(&target, &out).arg("--catalogue").arg(&cat).args(["--threads", threads]).output().unwrap());
        assert_eq!(doc["wcs"]["projection"], "TAN");
        assert!(doc["reference"]["motion"]["propagated"].as_u64().unwrap() >= 12);
        assert!(doc["quality"]["held_out_rms_arcsec"].as_f64().unwrap() < 0.01);
        assert!(
            doc["matches"].as_array().unwrap().iter().all(|m| m["previous_residual_arcsec"].as_f64().unwrap() > 1000.)
        );
        assert!(!crabfits::open(&out).unwrap().parts()[0].header.has("A_ORDER"));
        outputs.push(fs::read(out).unwrap());
    }
    assert_eq!(outputs[0], outputs[1]);
    let out = d.join("json.fits");
    let doc = success(solve(&target, &out).arg("--catalogue").arg(d.join("stars.json")).output().unwrap());
    assert_eq!(doc["reference"]["format"], "annotate JSON");
    let undated = d.join("undated.fits");
    fits(&undated, &[]);
    let absent = d.join("invalid.fits");
    fail(solve(&undated, &absent).arg("--catalogue").arg(&cat).output().unwrap(), "observation date");
    assert!(!absent.exists());
}

#[test]
fn invalid_reference_frames_and_missing_axes_never_write_products() {
    let d = scratch("invalid");
    let (reference, out, report) = (d.join("reference.fits"), d.join("x.fits"), d.join("x.json"));
    for (a, b, extra) in [
        ("RA---TAN", "DEC--TAN", "RADESYS = 'FK4'"),
        ("GLON-TAN", "GLAT-TAN", "RADESYS = 'ICRS'"),
        ("RA---TAN", "DEC--TAN", "EQUINOX =                1950."),
        ("RA---TAN", "DEC--TAN", "CUNIT1  = 'rad'"),
        ("RA---TAN", "DEC--TAN", "CPDIS1  = 'LOOKUP'"),
        ("RA---TAN-SIP", "DEC--TAN-SIP", "A_ORDER =                     2"),
        ("RA---TAN", "", "RADESYS = 'ICRS'"),
    ] {
        fits(
            &reference,
            &[
                &format!("CTYPE1  = '{a}'"),
                &format!("CTYPE2  = '{b}'"),
                extra,
                "CRPIX1  =                  100",
                "CRPIX2  =                  100",
                "CRVAL1  =                   40",
                "CRVAL2  =                   60",
                "CDELT1  =              -0.0002",
                "CDELT2  =               0.0002",
            ],
        );
        fail(
            solve(Path::new(ORIGINAL), &out)
                .arg("--reference")
                .arg(&reference)
                .arg("--report")
                .arg(&report)
                .output()
                .unwrap(),
            "Reference",
        );
        assert!(!out.exists() && !report.exists());
    }
}

#[test]
fn existing_files_bad_planes_and_insufficient_stars_are_protected() {
    let d = scratch("safe");
    let (image, out, report) = (d.join("target.fits"), d.join("solved.fits"), d.join("answer.json"));
    fits(&image, &[]);
    let initial = fs::read(&image).unwrap();
    fs::hard_link(&image, &out).unwrap();
    fail(solve(&image, &out).args(["--reference", ORIGINAL]).output().unwrap(), "already exists");
    assert_eq!(fs::read(&image).unwrap(), initial);
    fs::remove_file(&out).unwrap();
    fs::write(&report, b"unchanged").unwrap();
    fail(
        solve(&image, &out).args(["--reference", ORIGINAL, "--report"]).arg(&report).output().unwrap(),
        "already exists",
    );
    assert_eq!(fs::read(&report).unwrap(), b"unchanged");
    fail(solve(&image, &out).args(["--reference", ORIGINAL, "--plane", "2"]).output().unwrap(), "outside");
    fail(solve(&image, &out).arg("--reference").arg(&image).output().unwrap(), "separate reference");
    fail(
        solve(Path::new("site/field.fits"), &out).args(["--reference", ORIGINAL]).output().unwrap(),
        "compact detections",
    );
    assert!(!out.exists());
}

#[test]
fn archive_midpoints_are_preserved_with_their_comments_not_recoded_as_start_times() {
    let dir = scratch("archive");
    let p = dir.join("input.fits");
    let out = dir.join("output.fits");
    fits(
        &p,
        &[
            "MJD_OBS =       58516.68358242 / Observation midpoint Modified Julian Day",
            "DATE_OBS= '2019-02-02T16:24:21.521' / Observation midpoint UTC",
            "JD_OBS  =     2458517.18358242 / Observation midpoint Julian Day",
            "EXPTIME =                  7.7",
        ],
    );
    success(solve(&p, &out).args(["--reference", ORIGINAL, "--threads", "1"]).output().unwrap());
    let f = crabfits::open(&out).unwrap();
    let h = &f.parts()[0].header;
    assert!(!h.has("MJD-OBS") && !h.has("DATE-OBS"));
    assert_eq!(h.text("DATE_OBS").as_deref(), Some("2019-02-02T16:24:21.521"));
    for key in ["MJD_OBS", "DATE_OBS", "JD_OBS"] {
        assert!(h.cards().any(|c| c.key == key && c.rest.contains("midpoint")));
    }
}

#[test]
fn cube_plane_inherits_only_permitted_metadata_with_complete_strings() {
    fn header(cards: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for card in cards.iter().copied().chain(["END"]) {
            bytes.extend(format!("{card:<80}").bytes());
        }
        bytes.resize(bytes.len().next_multiple_of(2880), b' ');
        bytes
    }
    let dir = scratch("cube-inheritance");
    let base = dir.join("base.fits");
    fits(&base, &[]);
    let data = fs::read(&base).unwrap();
    let plane = &data[2880..2880 + 256 * 256 * 8];
    let primary = header(&[
        "SIMPLE  = T",
        "BITPIX  = 8",
        "NAXIS   = 0",
        "EXTEND  = T",
        "EXPTIME = 99",
        "FILTER  = 'i'",
        "DATE-OBS= '1986-01-01T00:00:00'",
        "GAIN    = 9.5",
        "OBJECT  = 'Primary &'",
        "CONTINUE  'test / &'",
        "CONTINUE  'object'",
    ]);
    for (flag, inherit) in [("INHERIT = F", false), ("INHERIT = T", true)] {
        let mut raw = primary.clone();
        raw.extend(header(&[
            "XTENSION= 'IMAGE   '",
            "BITPIX  = -64",
            "NAXIS   = 4",
            "NAXIS1  = 256",
            "NAXIS2  = 256",
            "NAXIS3  = 2",
            "NAXIS4  = 2",
            "PCOUNT  = 0",
            "GCOUNT  = 1",
            flag,
            "EXPTIME = 13.125",
            "FILTER  = 'u'",
        ]));
        // Only plane three contains stars. The other three are blank.
        raw.resize(raw.len() + 2 * plane.len(), 0);
        raw.extend(plane);
        raw.resize((raw.len() + plane.len()).next_multiple_of(2880), 0);
        let target = dir.join(format!("cube-{inherit}.fits"));
        let output = dir.join(format!("plane-{inherit}.fits"));
        fs::write(&target, &raw).unwrap();
        let r = success(
            solve(&target, &output)
                .args(["--part", "1", "--plane", "3", "--reference", ORIGINAL, "--threads", "1"])
                .output()
                .unwrap(),
        );
        assert_eq!(r["input"]["epoch_jyear"].is_number(), inherit);
        assert_eq!((r["input"]["part"].as_u64(), r["input"]["plane"].as_u64()), (Some(1), Some(3)));
        assert_eq!(fs::read(&target).unwrap(), raw);
        let f = crabfits::open(&output).unwrap();
        let h = &f.parts()[0].header;
        assert_eq!(h.float("EXPTIME").unwrap(), Some(13.125));
        assert_eq!(h.text("FILTER").as_deref(), Some("u"));
        assert_eq!(h.float("GAIN").unwrap(), inherit.then_some(9.5));
        assert_eq!(h.text("DATE-OBS").as_deref(), inherit.then_some("1986-01-01T00:00:00"));
        assert_eq!(h.text("OBJECT").as_deref(), inherit.then_some("Primary test / object"));
        assert_eq!(h.int("NAXIS").unwrap(), Some(2));
        let offset = f.parts()[0].data_offset() as usize;
        assert_eq!(&fs::read(&output).unwrap()[offset..offset + plane.len()], plane);
    }
}

#[test]
fn same_position_candidates_in_field_doctor_and_solve() {
    let dir = scratch("positions");
    let target = dir.join("target.fits");
    fits(&target, &[]);
    catalogue(&dir);
    let known: Value = serde_json::from_slice(&fs::read(dir.join("stars.json")).unwrap()).unwrap();
    let rows = known["catalogue"]["objects"].as_array().unwrap();
    let mut csv = String::from("name,ra,dec,kind,source,mag,error_arcsec,class,diameter\n");
    for (i, o) in rows.iter().enumerate() {
        let cols = if i % 2 == 0 { "unknown,gaia,16,0.2,," } else { ",local,,,," };
        csv += &format!("ref{i},{},{},{cols}\n", o["ra"], o["dec"]);
    }
    for (i, cols) in [
        "galaxy,gaia,15,0.1,,",
        "unknown,gaia,15,0.21,,",
        ",gaia,,0.1,,",
        "unknown,gaia,15,,,",
        "star,x,14,1.1,,",
        "variable,x,14,0.1,,1.5",
        "other,x,15,,,",
        ",x,15,,galaxy,",
        "nonsense,x,15,,,",
        "star,x,16,,G,",
        "G,gaia,16,0.12,,",
        "unknown,gaia,16,0.12,QSO,",
    ]
    .into_iter()
    .enumerate()
    {
        csv += &format!("excluded{i},150.1,2.2,{cols}\n");
    }
    let raw = dir.join("positions.csv");
    fs::write(&raw, &csv).unwrap();
    let quoted = dir.join("quoted.csv");
    fs::write(&quoted, csv.replace(",gaia,", ",\"gaia\",")).unwrap();
    let load = |path: &Path| astrocrab::annotate::load_catalogue(path, 1).unwrap().objects;
    assert_eq!(load(&raw), load(&quoted));
    let full = dir.join("full.json");
    let sample = dir.join("sample.json");
    let run_field = |input: &Path, full: &Path, sample: &Path| {
        success(
            cli()
                .args(["field", ORIGINAL, "--offline", "--threads", "1", "--format", "json", "--catalogue"])
                .arg(input)
                .arg("--save-catalogue")
                .arg(full)
                .arg("--save-stars")
                .arg(sample)
                .output()
                .unwrap(),
        );
        serde_json::from_slice::<Value>(&fs::read(sample).unwrap()).unwrap()
    };
    let selected = run_field(&raw, &full, &sample);
    let selection = &selected["catalogue"]["selection"];
    assert_eq!(selection["eligible"], rows.len());
    assert_eq!(selection["selected"], rows.len());
    assert_eq!(selection["gaia_position_only"], rows.len().div_ceil(2));
    assert_eq!(selection["local_position_only"], rows.len() / 2);
    for o in selected["catalogue"]["objects"].as_array().unwrap() {
        assert!(o["kind"].is_null() || o["kind"] == "unknown");
        assert!(o["name"].as_str().unwrap().starts_with("ref"));
    }

    let bare = dir.join("bare.csv");
    let mut positions = String::from("ra,dec\n");
    for o in rows {
        positions += &format!("{},{}\n", o["ra"], o["dec"]);
    }
    fs::write(&bare, positions).unwrap();
    let bare_sample = dir.join("bare-sample.json");
    let result = run_field(&bare, &dir.join("bare-full.json"), &bare_sample);
    assert_eq!(result["catalogue"]["selection"]["local_position_only"], rows.len());

    // A stellar label with unreliable classification or an unclassified
    // merged position with a Gaia tag must stay out of the sample.
    let mut edited: Value = serde_json::from_slice(&fs::read(&full).unwrap()).unwrap();
    let objects = edited["catalogue"]["objects"].as_array_mut().unwrap();
    for o in objects.iter_mut().filter(|o| o["name"] == "excluded0" || o["name"] == "excluded1") {
        if o["name"] == "excluded0" {
            o["kind"] = json!("star");
            o["reliable"] = json!(false);
        } else {
            o["sources"] = json!(["gaia", "x"]);
            o["error_arcsec"] = json!(0.01);
        }
    }
    let mixed = dir.join("mixed.json");
    fs::write(&mixed, edited.to_string()).unwrap();
    let replayed = dir.join("replayed.json");
    let replay = run_field(&mixed, &dir.join("replay-full.json"), &replayed);
    assert_eq!(replay["catalogue"]["selection"], *selection);
    for (i, path) in [&raw, &full, &sample, &mixed, &replayed, &bare, &bare_sample].into_iter().enumerate() {
        let doctor =
            cli().args(["doctor", ORIGINAL, "--json", "--threads", "1", "--catalogue"]).arg(path).output().unwrap();
        let check: Value = serde_json::from_slice(&doctor.stdout).unwrap();
        let info = &check["reference"];
        assert_eq!(info["stars_used"], rows.len(), "{path:?} {info}");
        let astrometry = check["checks"].as_array().unwrap().iter().find(|c| c["id"] == "astrometry").unwrap();
        let m = &astrometry["measurements"];
        assert!(m["associations"].as_u64().unwrap() >= 6, "{astrometry}");
        assert_eq!(m["position_only_associations"], m["associations"]);
        assert!(m["pairs"].as_array().unwrap().iter().all(|p| p["position_only"] == true));
        assert_eq!(info["position_only"], rows.len());
        let fitted = success(
            solve(&target, &dir.join(format!("solved-{i}.fits")))
                .args(["--threads", "1", "--catalogue"])
                .arg(path)
                .output()
                .unwrap(),
        );
        let info = &fitted["reference"];
        assert_eq!(info["eligible"], rows.len(), "{path:?} {info}");
        assert_eq!(info["position_only"], rows.len());
        assert!(fitted["quality"]["held_out_rms_arcsec"].as_f64().unwrap() < 0.01);
    }
}

#[test]
fn field_and_view_recompute_the_support_of_a_saved_fit() {
    let dir = scratch("calibration");
    let (target, out, report) = (dir.join("target.fits"), dir.join("output.fits"), dir.join("solution.json"));
    let (saved, page) = (dir.join("field.json"), dir.join("view.html"));
    fits(&target, &[]);
    let solved = success(
        solve(&target, &out)
            .args(["--reference", ORIGINAL, "--threads", "1", "--report"])
            .arg(&report)
            .output()
            .unwrap(),
    );
    let field = |frame: &Path| {
        cli()
            .arg("field")
            .arg(frame)
            .args(["--offline", "--threads", "1", "--solution"])
            .arg(&report)
            .arg("--report")
            .arg(&saved)
            .args(["--format", "json"])
            .output()
            .unwrap()
    };
    fail(field(Path::new(ORIGINAL)), "does not belong");
    assert!(!saved.exists());
    let f = success(field(&out));
    let proof = &f["calibration"];
    assert_eq!(proof["reference"]["file"], "sky.fits");
    assert_eq!(proof["output"]["sha256"], solved["output"]["sha256"]);
    assert_eq!(proof["quality"]["held_out"], solved["quality"]["held_out"]);
    assert!(proof["quality"]["footprint_pixels"].as_array().unwrap().len() > 3);
    assert_eq!(proof["quality"]["footprint_pixels"], solved["quality"]["footprint_pixels"]);
    assert_eq!(f["counts"]["unobserved"], f["counts"]["detections"]);
    let outside = f["detections"].as_array().unwrap().iter().filter(|d| d["extrapolated"] == true).count();
    assert!(outside > 0 && outside < f["detections"].as_array().unwrap().len());
    assert_eq!(f["counts"]["extrapolated"], outside);
    let view = || {
        cli()
            .arg("view")
            .arg(&out)
            .args(["--no-open", "--threads", "1", "--offline", "--field-report"])
            .arg(&saved)
            .arg("-o")
            .arg(&page)
            .output()
            .unwrap()
    };
    for (key, bad) in [
        ("/calibration/output/sha256", json!("different")),
        ("/calibration/reference/sha256", json!("0".repeat(64))),
        ("/calibration/reference/file", json!("wrong.csv")),
        ("/calibration/matches/2/residual_arcsec", json!(0.9)),
        ("/calibration/matches/2/x", json!(0.0)),
        ("/calibration/quality/held_out_rms_arcsec", json!(1.7)),
        ("/calibration/quality/held_out", json!(900)),
    ] {
        let mut tampered = f.clone();
        *tampered.pointer_mut(key).unwrap() = bad;
        fs::write(&saved, serde_json::to_vec(&tampered).unwrap()).unwrap();
        fail(view(), "--field-report");
        assert!(!page.exists());
    }
    let mut portable = f.clone();
    portable["calibration"]["quality"]["footprint_pixels"] = json!([[0, 42], [10, 56]]);
    fs::write(&saved, serde_json::to_vec(&portable).unwrap()).unwrap();
    let result = view();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let html = fs::read_to_string(&page).unwrap();
    assert!(!html.contains(dir.to_str().unwrap()));
    let data: Value =
        serde_json::from_str(html.split_once("id=\"data\">").unwrap().1.split_once("</script>").unwrap().0).unwrap();
    assert_eq!(data["field"]["calibration"]["quality"]["footprint_pixels"], proof["quality"]["footprint_pixels"]);
}

#[test]
fn gzip_hashes_the_supplied_files_and_checks_every_member() {
    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }
    let sha = |bytes: &[u8]| {
        use aws_lc_rs::digest::{SHA256, digest};
        digest(&SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let d = scratch("gzip");
    let (target, reference, out) = (d.join("target.fits.gz"), d.join("reference.gz"), d.join("solved.fits"));
    fits(&target, &["BSCALE  =                  1.5", "BZERO   =                  110"]);
    let plain = fs::read(&target).unwrap();
    let mut science = [gzip(&plain[..2843]), gzip(&plain[2843..])].concat();
    let atlas = gzip(&fs::read(ORIGINAL).unwrap());
    fs::write(&reference, &atlas).unwrap();
    fs::write(&target, &science).unwrap();
    let run = || solve(&target, &out).args(["--threads", "1", "--reference"]).arg(&reference).output().unwrap();
    let result = success(run());
    assert_eq!(result["input"]["storage"]["gzip"], true);
    assert_eq!(result["input"]["sha256"], sha(&science));
    assert_eq!(result["reference"]["sha256"], sha(&atlas));
    let bytes = fs::read(&out).unwrap();
    let saved = crabfits::Fits::new(bytes.as_slice()).unwrap();
    let hdu = &saved.parts()[0];
    assert_eq!(hdu.header.float("BSCALE").unwrap(), Some(1.5));
    assert_eq!(hdu.header.float("BZERO").unwrap(), Some(110.));
    assert!(bytes[hdu.data_offset() as usize..] == plain[2880..]);
    fs::remove_file(&out).unwrap();
    let trailer = science.len() - 8;
    science[trailer] ^= 1;
    fs::write(&target, &science).unwrap();
    fail(run(), "gzip");
    fs::write(&target, &science[..trailer]).unwrap();
    fail(run(), "gzip");
    assert!(!out.exists());
    assert_eq!(fs::read(reference).unwrap(), atlas);
}

#[test]
fn a_set_of_references_shares_only_positions_and_keeps_each_origin() {
    // Reflected copy with a slight offset. Checks grouping, frame and
    // slice provenance, not astronomical accuracy on independent fields.
    let dir = scratch("fits-set");
    let (target, out, report) = (dir.join("target.fits"), dir.join("set.fits"), dir.join("solution.json"));
    let alt = dir.join("second.fits");
    fits(&target, &[]);
    let attempt = || {
        solve(&target, &out)
            .args(["--reference", ORIGINAL, "--reference"])
            .arg(&alt)
            .args(["--threads", "1", "--report"])
            .arg(&report)
            .output()
            .unwrap()
    };
    fs::copy(ORIGINAL, &alt).unwrap();
    fail(attempt(), "repeated");
    assert!(!report.exists() && !out.exists());
    let write = |system: &str, ra: &str| {
        fits(
            &alt,
            &[
                "CTYPE1  = 'RA---TAN'",
                "CTYPE2  = 'DEC--TAN'",
                "CRPIX1  =                128.5",
                "CRPIX2  =                128.5",
                "CDELT1  =  7.27777777777778E-5",
                "CDELT2  =  7.27777777777778E-5",
                "CRVAL2  =                  2.2",
                ra,
                system,
            ],
        );
    };
    write("RADESYS = 'FK5'", "CRVAL1  =                150.1");
    fail(attempt(), "coordinate frame");
    write("RADESYS = 'ICRS'", "CRVAL1  =                152.1");
    fail(attempt(), "overlap");
    assert!(!report.exists() && !out.exists());
    write("RADESYS = 'ICRS'", "CRVAL1  =            150.10001");
    let original = fs::read(&alt).unwrap();
    let v = success(attempt());
    assert_eq!(v["reference"]["kind"], "fits_set");
    let rows = v["matches"].as_array().unwrap();
    assert!(rows.len() >= 12);
    let first = astrocrab::fits::open(ORIGINAL).unwrap();
    let second = astrocrab::fits::open(alt.to_str().unwrap()).unwrap();
    for m in rows {
        let group = &m["reference_members"];
        assert_eq!(group.as_array().unwrap().len(), 2);
        assert_eq!(group[0]["frame"], 1);
        assert_eq!(group[1]["frame"], 2);
        assert!(m["reference_xy"].is_null());
        // The centroid can shift slightly when the same light is measured
        // in reverse order. Check both measured positions against their own WCS.
        let pos = |v: &Value| Position::new(v["ra"].as_f64().unwrap(), v["dec"].as_f64().unwrap()).unwrap();
        let separation = pos(&group[0]).separation(&pos(&group[1]));
        assert!((0.03..0.04).contains(&separation));
        for (f, item) in [&first, &second].into_iter().zip(group.as_array().unwrap()) {
            let (ra, dec) = f.sky().to_sky(item["x"].as_f64().unwrap(), item["y"].as_f64().unwrap());
            assert!(pos(item).separation(&Position::new(ra, dec).unwrap()) < 1e-6);
            assert!((pos(m).separation(&pos(item)) - separation / 2.).abs() < 1e-6);
        }
    }
    let field = || {
        cli()
            .arg("field")
            .arg(&out)
            .args(["--offline", "--threads", "1", "--format", "json", "--solution"])
            .arg(&report)
            .output()
            .unwrap()
    };
    let r = success(field());
    assert_eq!(r["calibration"]["reference"]["frames"][1]["file"], "second.fits");
    let saved = dir.join("review.json");
    fs::write(&saved, r.to_string()).unwrap();
    let view = cli()
        .arg("view")
        .arg(&out)
        .args(["--offline", "--threads", "1", "--no-open", "--field-report"])
        .arg(&saved)
        .arg("-o")
        .arg(dir.join("review.html"))
        .output()
        .unwrap();
    assert!(view.status.success(), "{}", String::from_utf8_lossy(&view.stderr));
    for field_name in ["file", "sha256", "part", "plane"] {
        let mut changed = v.clone();
        changed["reference"]["frames"][0][field_name] = json!("changed");
        fs::write(&report, changed.to_string()).unwrap();
        fail(field(), "reference images");
    }
    assert_eq!(fs::read(&alt).unwrap(), original);
    fs::remove_dir_all(dir).unwrap();
}
