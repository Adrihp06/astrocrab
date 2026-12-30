//! Synthetic, offline observing runs with known locations and timing.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SIZE: usize = 192;
const RA: &str = "359.9999";

fn temp(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("observing-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cli(dir: &Path, cmd: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .current_dir(dir)
        .arg(cmd)
        .args(args)
        .env("ASTROCRAB_DATA", dir)
        .output()
        .unwrap()
}

fn run(dir: &Path, cmd: &str, args: &[&str], code: i32) -> Value {
    let mut more = args.to_vec();
    more.extend(["--threads", "1"]);
    if cmd == "annotate" {
        more.extend(["--format", "json"])
    } else {
        more.push("--json")
    }
    let out = cli(dir, cmd, &more);
    assert_eq!(
        out.status.code(),
        Some(code),
        "{cmd} {args:?}: {} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout).chars().take(200).collect::<String>()
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn failed(dir: &Path, cmd: &str, args: &[&str], reason: &str) {
    let out = cli(dir, cmd, args);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Frame {
    pixels: Vec<f32>,
    dx: f64,
    extra: Vec<String>,
    epoch: Option<usize>,
}

impl Frame {
    fn new(k: usize, dx: f64) -> Self {
        let mut state = k as u64 + 7234;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as f32 / (u32::MAX as f32)
        };
        let pixels = (0..SIZE * SIZE).map(|_| 194. + (0..12).map(|_| next()).sum::<f32>()).collect();
        Self { pixels, dx, extra: vec![], epoch: Some(k) }
    }
    fn add(&mut self, dx: f64, dy: f64, peak: f64, sigma: f64) {
        let (x, y) = (96. + self.dx + dx, 96. + dy);
        for (i, p) in self.pixels.iter_mut().enumerate() {
            let r2 = ((i % SIZE + 1) as f64 - x).powi(2) + ((i / SIZE + 1) as f64 - y).powi(2);
            if r2 < 64. * sigma * sigma {
                *p += (peak * (-0.5 * r2 / sigma.powi(2)).exp()) as f32;
            }
        }
    }
    fn star(&mut self) {
        self.add(0., 0., 80., 1.4)
    }
    fn write(&self, path: &Path) {
        let mut c = vec![
            "SIMPLE  =                    T".into(),
            "BITPIX  =                  -32".into(),
            "NAXIS   =                    2".into(),
            format!("NAXIS1  = {SIZE:>20}"),
            format!("NAXIS2  = {SIZE:>20}"),
            "CTYPE1  = 'RA---TAN'".into(),
            "CTYPE2  = 'DEC--TAN'".into(),
            format!("CRVAL1  = {RA}"),
            "CRVAL2  = 0.".into(),
            format!("CRPIX1  = {}", 96. + self.dx),
            "CRPIX2  = 96.".into(),
            "CDELT1  = -0.0002777777777778".into(),
            "CDELT2  = 0.0002777777777778".into(),
            "EXPTIME = 30.".into(),
            "GAIN    = 100000.".into(),
            "SATURATE= 10000.".into(),
        ];
        if let Some(k) = self.epoch {
            c.push(format!("DATE-OBS= '2024-01-02T00:{k:02}:00'"));
        }
        c.extend_from_slice(&self.extra);
        c.push("END".into());
        let mut b: Vec<_> = c.iter().flat_map(|x| format!("{x:<80}").into_bytes()).collect();
        b.resize(b.len().div_ceil(2880) * 2880, b' ');
        b.extend(self.pixels.iter().flat_map(|v| v.to_be_bytes()));
        b.resize(b.len().div_ceil(2880) * 2880, 0);
        std::fs::write(path, b).unwrap();
    }
}

fn sequence(dir: &Path, n: usize, modify: impl Fn(usize, &mut Frame)) {
    for k in 0..n {
        let mut f = Frame::new(k, [0., 9., -7., 14., -16.][k % 5]);
        modify(k, &mut f);
        f.write(&dir.join(format!("e{k}.fits")));
    }
}

#[test]
fn a_repeat_needs_distinct_input_and_dithering_and_keeps_catalogues_apart() {
    let d = temp("repeat");
    sequence(&d, 3, |_, f| f.star());
    let path = d.join("e0.fits");
    let before = std::fs::read(&path).unwrap();
    let v = run(&d, "investigate", &[".", "--sky", RA, "0", "--report", "find.json", "--csv", "find.csv"], 0);
    assert_eq!(v["positions"][0]["state"], "repeated", "{v}");
    assert_eq!(v["positions"][0]["counted"], 3);
    let response = cli(&d, "investigate", &[".", "--sky", RA, "0", "--threads", "1"]);
    assert!(response.status.success());
    assert!(String::from_utf8_lossy(&response.stdout).contains("1 position, 0 for visual review"));
    assert_eq!(v["for_review"], 0);
    assert_eq!(v["positions"][0]["catalogue"], "not_asked");
    assert_eq!(v, serde_json::from_slice::<Value>(&std::fs::read(d.join("find.json")).unwrap()).unwrap());
    assert_eq!(std::fs::read_to_string(d.join("find.csv")).unwrap().lines().count(), 2);
    failed(&d, "investigate", &[".", "--report", "e0.fits"], "already exists");
    failed(&d, "investigate", &[".", "--csv", "new.FITS"], "FITS");
    assert_eq!(std::fs::read(path).unwrap(), before);
    std::fs::write(d.join("stars.csv"), "ra,dec,name\n0.02,0.0,other\n").unwrap();
    let v = run(&d, "investigate", &[".", "--sky", RA, "0", "--catalogue", "stars.csv"], 0);
    assert_eq!(v["for_review"], 1, "{v}");
    std::fs::write(d.join("stars.csv"), "ra,dec,name\n0.00001,0.0,across_zero\n").unwrap();
    let v = run(&d, "investigate", &[".", "--sky", RA, "0", "--catalogue", "stars.csv"], 0);
    assert_eq!(v["for_review"], 0);
    assert_eq!(v["positions"][0]["neighbours"][0]["name"], "across_zero");
    sequence(&d, 3, |_, f| {
        f.dx = 0.;
        f.star()
    });
    let v = run(&d, "investigate", &[".", "--sky", RA, "0"], 0);
    assert_eq!(v["positions"][0]["state"], "sensor_not_tested");
}

#[test]
fn changed_headers_sharing_pixels_times_inputs_or_noise_do_not_replicate_a_source() {
    let d = temp("shares");
    let mut a = Frame::new(0, 0.);
    a.star();
    a.extra.push("EXPID   = 'n001'".into());
    a.write(&d.join("a.fits"));
    a.epoch = Some(1);
    a.extra.clear();
    a.write(&d.join("b.fits"));
    a.epoch = Some(2);
    for z in &mut a.pixels {
        *z = *z * 1.1 + 3.;
    }
    a.write(&d.join("c.fits"));
    for k in 3..7 {
        let mut f = Frame::new(k, k as f64 * 2.);
        f.star();
        match k {
            3 => f.epoch = None,
            4 => f.epoch = Some(0),
            5 => f.extra.push("EXPID   = 'n001'".into()),
            _ => f.extra.push("NCOMBINE= 5".into()),
        }
        f.write(&d.join(format!("d{k}.fits")));
    }
    let v = run(&d, "investigate", &[".", "a.fits", "--sky", RA, "0"], 2);
    assert_eq!(v["eligible"], 1, "{v}");
    for (k, reason) in [
        "same_pixels:1",
        "shared_noise_suspected:1",
        "unknown_time",
        "overlapping_times:1",
        "shared_exposure_id:1",
        "combined_exposures",
        "same_file:1",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(v["frames"][k + 1]["provenance"]["excluded"][0], *reason, "{v}");
    }
    assert_eq!(v["positions"][0]["counted"], 1);
    assert_eq!(v["for_review"], 0);
}

#[test]
fn genuine_motion_hot_pixels_cosmic_rays_and_later_arrivals_survive_the_audit() {
    let d = temp("tracks");
    sequence(&d, 4, |k, f| {
        f.add(-20. + k as f64 * 8., -23., 90., 1.4);
        f.add(39. - f.dx, 30., 80., 1.4);
        if k == 1 {
            f.pixels[37 * SIZE + 37] += 300.;
        }
        if k > 0 {
            f.star()
        }
    });
    let v = run(&d, "investigate", &["."], 0);
    assert_eq!(v["tracks"].as_array().unwrap().len(), 1, "{v}");
    assert!((v["tracks"][0]["speed_arcsec_h"].as_f64().unwrap() - 480.).abs() < 3.);
    assert_eq!(v["counts"]["repeated"], 1, "{v}");
    assert!(v["counts"]["sensor_pattern"].as_u64().unwrap_or(0) > 0, "{v}");
    assert_eq!(v["counts"]["motion"], 1);
    assert_eq!(v["for_review"], 0);
    let r = v["positions"].as_array().unwrap().iter().find(|r| r["state"] == "repeated").unwrap();
    assert_eq!(r["records"][0]["state"], "no_detection");
    assert_eq!(r["counted"], 3);
    assert_eq!(run(&d, "investigate", &[".", "--sky", "14", "0"], 0)["positions"][0]["state"], "unassessed");
}

#[test]
fn a_bad_service_is_never_an_empty_catalogue_and_stale_answers_stay_unverified() {
    let d = temp("offline");
    sequence(&d, 3, |_, f| f.star());
    let schema = "astrocrab.unknown";
    let at = "2024-01-02T00:00:15Z";
    let mut lines = [
        json!({"schema":schema,"version":1,"type":"header","detections":1,"date":at,"not_asked":[{}]}),
        json!({"schema":schema,"version":1,"type":"detection","row":1,"x":96.,"y":96.,"ra":359.9999,"dec":0.,
         "group":"nobody_has_it","unheard":[], "verdict":"not_found",
         "outcome":{"verdict":"not_found","date":at,"position":{"ra":359.9999,"dec":0.},"complete":true,
         "pending":[],"warning":null,"filter":[],"matches":[],"essential_unanswered":[],
         "sources":[{"source":"test","essential":"optical","coverage_known":true,"status":"failed"}]}}),
        json!({"schema":schema,"version":1,"type":"summary","detections":1,"not_asked":1}),
    ];
    let write = |rows: &[Value]| {
        std::fs::write(d.join("saved.jsonl"), rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap()
    };
    let args = [".", "--unknown", "saved.jsonl"];
    write(&lines);
    let v = run(&d, "investigate", &args, 2);
    assert_eq!(v["positions"][0]["catalogue"], "incomplete_catalogues");
    assert_eq!(v["for_review"], 0);
    lines[1]["outcome"]["sources"][0]["status"] = json!("empty");
    write(&lines);
    let v = run(&d, "investigate", &args, 0);
    assert_eq!(v["positions"][0]["catalogue"], "no_entry_in_saved_answers");
    assert_eq!(v["for_review"], 1);
    lines[1]["x"] = json!(76.);
    write(&lines);
    assert_eq!(run(&d, "investigate", &args, 2)["positions"][0]["catalogue"], "unverified_lookup_position_or_time");
    write(&lines[..2]);
    failed(&d, "investigate", &args, "summary");
}

#[test]
fn a_viewer_selection_is_checked_against_the_current_exposure_and_sky() {
    let d = temp("selection");
    sequence(&d, 2, |_, f| f.star());
    let v = run(&d, "investigate", &["."], 0);
    let mut selection = json!({"schema":"astrocrab.view.selection","version":1,
        "sha256":v["frames"][0]["sha256"],"part":0,"plane":1,"target_pixel":{"x":96.,"y":96.},
        "sky":{"ra":359.9999,"dec":0.}});
    let save = |s: &Value| std::fs::write(d.join("selection.json"), s.to_string()).unwrap();
    let args = [".", "--selection", "selection.json"];
    save(&selection);
    assert_eq!(run(&d, "investigate", &args, 0)["positions"][0]["state"], "repeated");
    // Older selections predate cube support. Only an absent plane implies the first.
    selection.as_object_mut().unwrap().remove("plane");
    save(&selection);
    assert_eq!(run(&d, "investigate", &args, 0)["positions"][0]["state"], "repeated");
    for invalid in [Value::Null, json!("1"), json!(-1), json!(1.5)] {
        selection["plane"] = invalid;
        save(&selection);
        failed(&d, "investigate", &args, "invalid FITS plane");
        failed(&d, "photometry", &args, "invalid FITS plane");
    }
    selection["plane"] = json!(1);
    selection["sky"]["dec"] = json!(0.02);
    save(&selection);
    failed(&d, "investigate", &args, "disagree");
    selection["plane"] = json!(3);
    save(&selection);
    failed(&d, "investigate", &args, "checksum");
}

#[test]
fn negative_sexagesimal_coordinates_are_sky_arguments() {
    let dir = temp("south");
    sequence(&dir, 3, |_, f| {
        f.extra.push("FILTER  = 'r'".into());
        f.add(0., -5., 100., 1.4);
        f.add(0., -45., 160., 1.4);
    });
    let args = [".", "--sky", "23:59:59.976", "-00:00:05"];
    let result = run(&dir, "investigate", &args, 0);
    assert_eq!(result["positions"][0]["state"], "repeated");
    let mut args = args.to_vec();
    args.extend(["--comparison", "23:59:59.976", "-00:00:45"]);
    let doc = run(&dir, "photometry", &args, 0);
    assert!((number(&doc["target"]["position"]["dec"]) + 5. / 3600.).abs() < 1e-10);
    assert!(doc["points"][0]["relative_flux"].is_number());
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v:?}"))
}
fn pos(dx: f64, dy: f64) -> (f64, f64) {
    // At +/-70" from the equatorial tangent point, this approximation
    // differs from gnomonic coordinates by less than 0.00001".
    ((359.9999 - dx / 3600.).rem_euclid(360.), dy / 3600.)
}

#[test]
fn epoch_is_propagated_once_even_on_replay_and_unknown_epochs_never_guess() {
    let dir = temp("epoch");
    sequence(&dir, 1, |_, f| f.star());
    let filename = dir.join("refs.csv");
    std::fs::write(
        &filename,
        format!("ra,dec,name,pmra,pmdec,ref_epoch\n{},0,high motion,500,0,2016\n", pos(4., 0.).0),
    )
    .unwrap();
    let v = run(&dir, "annotate", &["e0.fits", "--catalogue", "refs.csv", "--report", "catalog.json"], 0);
    let at = &v["catalogue"]["objects"][0];
    assert_eq!(v["catalogue"]["summary"]["proper_motion"]["propagated"], 1, "{v}");
    assert!((number(&at["ra"]) - 359.9999).abs() < 0.01 / 3600.);
    let replay = run(&dir, "annotate", &["e0.fits", "--catalogue", "catalog.json"], 0);
    assert_eq!(replay["catalogue"]["objects"][0]["ra"], at["ra"]);
    let mut f = Frame::new(1, -9.);
    f.star();
    f.write(&dir.join("e1.fits"));
    let c = run(&dir, "investigate", &[".", "--sky", RA, "0", "--catalogue", "refs.csv"], 0);
    assert_eq!(c["positions"][0]["catalogue"], "near_catalogue_entry");
    f.epoch = None;
    f.write(&dir.join("undated.fits"));
    let v = run(&dir, "annotate", &["undated.fits", "--catalogue", "refs.csv"], 3);
    assert_eq!(v["catalogue"]["complete"], false);
    assert_eq!(v["catalogue"]["summary"]["proper_motion"]["without_image_epoch"], 1);
    assert!(v["catalogue"]["objects"].as_array().unwrap().is_empty());
    std::fs::write(filename, "ra,dec,name,pmdec,ref_epoch\n0,0,bad,500,2016\n").unwrap();
    failed(&dir, "annotate", &["e0.fits", "--catalogue", "refs.csv"], "pmra");
}

#[test]
fn ensemble_removes_transparency_but_measures_a_real_dip() {
    let dir = temp("photometry");
    let offset = [(-50., -48.), (48., -45.), (49., 44.), (-41., 39.)];
    let mut cat = String::from("name,ra,dec,kind\n");
    for (i, &(x, y)) in offset.iter().enumerate() {
        let (a, b) = pos(x, y);
        cat += &format!("s{i},{a},{b},star\n");
    }
    std::fs::write(dir.join("stars.csv"), cat).unwrap();
    sequence(&dir, 10, |k, f| {
        let transmission = 0.8 + 0.07 * (k % 5) as f64;
        f.extra.extend(["FILTER  = 'r'".into(), "MAGZP   = 25.".into()]);
        let width = 1.28 + 0.05 * (k % 4) as f64;
        f.add(0., 0., 240. * transmission * if k == 3 { 0.75 } else { 1. }, width);
        for (i, &(x, y)) in offset.iter().enumerate() {
            f.add(x, y, (180. + 25. * i as f64) * transmission * if i == 3 && k % 2 == 1 { 1.7 } else { 1. }, width)
        }
    });
    let args = [".", "--sky", RA, "0", "--radius", "5", "--references", "stars.csv", "--csv", "time.csv"];
    let result = run(&dir, "photometry", &args, 0);
    let group = &result["groups"][0];
    let plain = cli(&dir, "photometry", &args[..args.len() - 2]);
    assert!(plain.status.success());
    assert!(String::from_utf8_lossy(&plain.stdout).contains("Set 1 retained 3 of 4 comparison stars"));
    assert_eq!(group["used_comparisons"], json!([1, 2, 3]), "{group}");
    assert_eq!(group["comparison_screen"][3]["reason"], "unstable_comparison");
    let points = result["points"].as_array().unwrap();
    assert_eq!(points.len(), 10);
    for (k, p) in points.iter().enumerate() {
        let expected = if k == 3 { 0.75 } else { 1. };
        assert!((number(&p["relative_flux"]) - expected).abs() < 0.025, "{p}");
        assert!(number(&p["relative_flux_error"]) > 0.);
        assert!(number(&p["aperture_mag_error"]) > 0.);
        let flux = number(&p["target"]["aperture"]["flux"]);
        assert!((number(&p["aperture_mag"]) - (25. - 2.5 * flux.log10())).abs() < 1e-6);
    }
    let mut r = csv::Reader::from_path(dir.join("time.csv")).unwrap();
    assert_eq!(r.headers().unwrap().len(), 18);
    assert_eq!(r.records().collect::<Result<Vec<_>, _>>().unwrap().len(), 10);
}

#[test]
fn fixed_apertures_preserve_negative_flux_saturation_and_nulls() {
    let dir = temp("aperture");
    sequence(&dir, 3, |k, f| match k {
        0 => f.add(0., 0., -15., 1.4),
        1 => f.add(0., 0., 20000., 1.4),
        _ => f.pixels[95 * SIZE + (95. + f.dx) as usize] = f32::NAN,
    });
    let result = run(&dir, "photometry", &[".", "--sky", RA, "0", "--zero-point", "23."], 2);
    let p = &result["points"];
    assert!(number(&p[0]["target"]["aperture"]["flux"]) < 0.);
    assert!(p[0]["aperture_mag"].is_null());
    for (k, flag) in [(1, "saturated"), (2, "masked_aperture")] {
        assert!(p[k]["target"]["aperture"]["flags"].as_array().unwrap().contains(&json!(flag)));
        assert!(p[k]["target"]["aperture"]["flux"].is_null());
    }
    let edge = run(&dir, "photometry", &["e0.fits", "--sky", &pos(94., 0.).0.to_string(), "0"], 2);
    assert_eq!(edge["points"][0]["target"]["aperture"]["flags"][0], "aperture_clipped");
    failed(&dir, "photometry", &[".", "--sky", RA, "0", "--radius", "0."], "radius");
}

#[test]
fn band_changes_and_duplicate_comparisons_do_not_change_flux_normalization() {
    let dir = temp("bands");
    let ra = pos(-40., 0.).0.to_string();
    sequence(&dir, 4, |k, f| {
        f.extra.push(if k % 2 == 0 { "FILTER  = 'r'".into() } else { "FILTER  = 'g'".into() });
        f.star();
        f.add(-40., 0., if k % 2 == 0 { 80. } else { 160. }, 1.4);
    });
    let res = run(&dir, "photometry", &[".", "--sky", RA, "0", "--comparison", &ra, "0"], 0);
    assert_eq!(res["groups"].as_array().unwrap().len(), 2);
    for p in res["points"].as_array().unwrap() {
        assert!((number(&p["relative_flux"]) - 1.).abs() < 0.035);
        assert!(p["warnings"].as_array().unwrap().contains(&json!("comparison_stability_unchecked")));
    }
    let bad = run(&dir, "photometry", &[".", "--sky", RA, "0", "--comparison", &ra, "0", "--comparison", &ra, "0"], 2);
    assert!(bad["points"][0]["ratio"].is_null());
    let q =
        run(&dir, "photometry", &[".", "--sky", &pos(4., 0.).0.to_string(), "0", "--motion", "2016", "500", "0"], 0);
    assert!((number(&q["points"][0]["target"]["pixel"][0]) - 96.).abs() < 0.005);
}

#[test]
fn diffuse_regions_preserve_sign_footprints_wcs_and_original_pixels() {
    let d = temp("diffuse");
    let mut f = Frame::new(0, 0.);
    f.add(-32., -30., 1.2, 8.);
    f.add(32., 30., -1.1, 10.);
    f.pixels[10 * SIZE + 15] = f32::NAN;
    f.pixels[32 * SIZE + 47] = 15000.;
    f.write(&d.join("sky.fits"));
    let bytes = std::fs::read(d.join("sky.fits")).unwrap();
    let mut mask = Frame::new(0, 0.);
    mask.pixels.fill(0.);
    mask.pixels[SIZE * 45 + 55] = 1.;
    mask.write(&d.join("bad.fits"));
    let settings =
        ["sky.fits", "--sky-level", "200", "--zero-point", "24.0", "--scales", "9,17,33", "--mask", "bad.fits"];
    let mut opts = settings.to_vec();
    opts.extend(["--map", "labels.fits", "--csv", "regions.csv", "--report", "deep.json", "--ds9", "limits.reg"]);
    let a = run(&d, "deep", &opts, 0);
    let mut opts = settings.to_vec();
    opts.extend(["--threads", "3", "--json"]);
    let b = cli(&d, "deep", &opts);
    let b: Value = serde_json::from_slice(&b.stdout).unwrap();
    assert_eq!(a, b, "deterministic across worker counts");
    assert_eq!(a, serde_json::from_slice::<Value>(&std::fs::read(d.join("deep.json")).unwrap()).unwrap());
    assert_eq!(a["settings"]["mask"]["wcs_checked"], true);
    let v = a["regions"].as_array().unwrap();
    for (sign, x, y, code) in [("positive", 64., 66., 1.), ("negative", 128., 126., 2.)] {
        let r = v
            .iter()
            .find(|r| r["sign"] == sign && (r["x"].as_f64().unwrap() - x).hypot(r["y"].as_f64().unwrap() - y) < 6.)
            .unwrap_or_else(|| panic!("{v:?}"));
        let area = r["area_px"].as_f64().unwrap();
        assert!((r["area_arcsec2"].as_f64().unwrap() / area - 1.).abs() < 1e-5);
        let flux = r["flux"].as_f64().unwrap();
        if sign == "positive" {
            assert!(flux > 0.);
            let mag = 24. - 2.5 * (flux / area).log10();
            assert!((mag - r["mag_per_arcsec2"].as_f64().unwrap()).abs() < 1e-4);
        } else {
            assert!(flux < 0. && r["mag_per_arcsec2"].is_null());
        }
        let map = crabfits::open(d.join("labels.fits")).unwrap();
        let pixels: Vec<f32> = map.image(0).unwrap().region(&[0..SIZE, 0..SIZE]).unwrap();
        assert_eq!(pixels[(y as usize - 1) * SIZE + x as usize - 1], code);
        for at in [10 * SIZE + 15, 32 * SIZE + 47, SIZE * 45 + 55] {
            assert_eq!(pixels[at], 255.)
        }
        let (ra, dec) = map.sky(0).unwrap().to_sky(r["x"].as_f64().unwrap(), r["y"].as_f64().unwrap());
        assert!((ra - r["sky"]["ra"].as_f64().unwrap()).abs() < 1e-7);
        assert!((dec - r["sky"]["dec"].as_f64().unwrap()).abs() < 1e-7);
    }
    // The compressed row spans must reconstruct the exact signed footprints.
    let mut expected = vec![0f32; SIZE * SIZE];
    for r in v {
        let mut area = 0;
        for span in r["runs"].as_array().unwrap() {
            let y = span[0].as_u64().unwrap() as usize;
            for x in span[1].as_u64().unwrap()..=span[2].as_u64().unwrap() {
                let v = &mut expected[(y - 1) * SIZE + x as usize - 1];
                assert_eq!(*v, 0.);
                *v = if r["sign"] == "positive" { 1. } else { 2. };
                area += 1;
            }
        }
        assert_eq!(r["area_px"], area);
    }
    let map = crabfits::open(d.join("labels.fits")).unwrap();
    let pixels: Vec<f32> = map.image(0).unwrap().region(&[0..SIZE, 0..SIZE]).unwrap();
    for (&pixel, expected) in pixels.iter().zip(expected) {
        assert_eq!(if pixel == 255. { 0. } else { pixel }, expected)
    }
    let ds9 = std::fs::read_to_string(d.join("limits.reg")).unwrap();
    assert_eq!(ds9.matches("box(").count(), v.len());
    assert!(ds9.contains("color=orange") && ds9.contains("color=cyan"));
    let out = cli(&d, "view", &["sky.fits", "--no-open", "--deep", "deep.json", "-o", "check.html"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let html = std::fs::read_to_string(d.join("check.html")).unwrap();
    assert!(html.contains("\"diffuse\":{") && html.contains("\"spans\":[["));
    assert!(!html.contains("bad.fits"), "do not attach mask paths");
    let bad = ["sky.fits", "--no-open", "--deep", "stale.json", "-o", "never.html"];
    for (field, val) in [("part", json!(4)), ("plane", json!(2)), ("width", json!(20)), ("sha256", json!("different"))]
    {
        let mut stale = a.clone();
        stale["image"][field] = val;
        std::fs::write(d.join("stale.json"), stale.to_string()).unwrap();
        failed(&d, "view", &bad, "different image");
    }
    let mut damaged = a.clone();
    damaged["regions"][0]["runs"][0][0] = json!(0);
    std::fs::write(d.join("stale.json"), damaged.to_string()).unwrap();
    failed(&d, "view", &bad, "outside this image");
    assert!(!d.join("never.html").exists());
    let mut csv = csv::Reader::from_path(d.join("regions.csv")).unwrap();
    assert_eq!(csv.records().collect::<Result<Vec<_>, _>>().unwrap().len(), v.len());
    failed(&d, "deep", &["sky.fits", "--map", "sky.fits"], "already exists");
    failed(&d, "deep", &["sky.fits", "--csv", "bad.fits"], "already exists");
    assert_eq!(std::fs::read(d.join("sky.fits")).unwrap(), bytes);
}

#[test]
fn diffuse_search_refuses_misaligned_masks_flat_noise_and_unusable_widths() {
    let d = temp("bad-diffuse");
    Frame::new(1, 0.).write(&d.join("sky.fits"));
    let mut mask = Frame::new(0, 4.);
    mask.pixels.fill(0.);
    mask.write(&d.join("other.fits"));
    failed(&d, "deep", &["sky.fits", "--mask", "other.fits"], "celestial grids");
    failed(&d, "deep", &["other.fits"], "measurable noise");
    for w in ["2", "1025", "8", "3", "97"] {
        failed(&d, "deep", &["sky.fits", "--scales", w], "odd widths");
    }
    failed(&d, "deep", &["sky.fits", "--threshold", "NaN"], "threshold");
    let v = run(&d, "deep", &["sky.fits", "--threshold", "9"], 0);
    assert_eq!(v["counts"]["positive"], 0);
    assert_eq!(v["counts"]["negative"], 0);
}

#[test]
fn holes_near_a_centroid_are_position_evidence_only() {
    let d = temp("masked-position");
    sequence(&d, 4, |_, f| {
        f.star();
        f.pixels[95 * SIZE + (96. + f.dx) as usize] = f32::NAN;
    });
    std::fs::write(d.join("local.csv"), "ra,dec,name\n12,40,other\n").unwrap();
    let v = run(&d, "investigate", &[".", "--sky", RA, "0", "--catalogue", "local.csv"], 0);
    let r = &v["positions"][0];
    assert_eq!(r["counted"], 0, "{r}");
    assert_eq!(r["state"], "masked_repeat", "{r}");
    assert_eq!(r["review"], false);
    assert_eq!(r["action"], "inspect_masks");
}

#[test]
fn no_ensemble_can_fall_back_to_one_unverified_star() {
    let dir = temp("no-single-fallback");
    let ra = pos(-40., 0.).0.to_string();
    sequence(&dir, 6, |k, f| {
        f.extra.push("FILTER  = 'r'".into());
        f.star();
        f.add(-40., 0., if k % 2 == 0 { 70. } else { 140. }, 1.4);
    });
    let args = [".", "--sky", RA, "0", "--comparison", &ra, "0", "--comparison", "12.", "0"];
    let d = run(&dir, "photometry", &args, 2);
    let plain = cli(&dir, "photometry", &args);
    assert_eq!(plain.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&plain.stdout).contains("Set 1 retained 0 of 2 comparison stars"));
    let single = cli(&dir, "photometry", &args[..7]);
    assert!(String::from_utf8_lossy(&single.stdout).contains("Set 1 retained 1 of 1 comparison star."));
    assert_eq!(d["groups"][0]["comparison_screen"][0]["reason"], "ensemble_not_verifiable");
    for p in d["points"].as_array().unwrap() {
        assert!(p["ratio"].is_null() && p["relative_flux"].is_null());
        assert!(p["target"]["aperture"]["flux"].is_number());
        assert!(p["warnings"].as_array().unwrap().contains(&json!("ensemble_not_verifiable")));
    }
}

#[test]
fn classification_maps_keep_linear_transforms_and_drop_higher_axes() {
    for (n, cards) in [
        vec!["CD1_1   = -0.00031", "CD1_2   = 0.00011", "CD2_1   = 0.00012", "CD2_2   = 0.00032"],
        vec!["PC1_1   = 0.8", "PC1_2   = -0.6", "PC2_1   = 0.6", "PC2_2   = 0.8"],
        vec!["PC001001= 0.8", "PC001002= -0.6", "PC002001= 0.6", "PC002002= 0.8"],
        vec!["CROTA2  = -52.8"],
        vec!["PC1_2   = 0.5", "PC001002= -0.6", "PC002001= 0.5"],
    ]
    .into_iter()
    .enumerate()
    {
        let d = temp(&format!("wcs-{n}"));
        let mut frame = Frame::new(0, 0.);
        frame.extra = cards.into_iter().map(String::from).collect();
        frame.extra.extend([
            "CTYPE3  = 'WAVE'".into(),
            "CDELT3  = 2.".into(),
            "PV3_2   = 1.".into(),
            "RADECSYS= 'ICRS'".into(),
        ]);
        let path = d.join("a.fits");
        frame.write(&path);
        run(&d, "deep", &["a.fits", "--map", "mask.fits"], 0);
        let source = crabfits::open(&path).unwrap().sky(0).unwrap();
        let mask = crabfits::open(d.join("mask.fits")).unwrap();
        let sky = mask.sky(0).unwrap();
        let h = &mask.parts()[0].header;
        assert!(!h.has("CDELT3") && !h.has("PV3_2") && !h.has("CTYPE3") && !h.has("PC001002"));
        assert_eq!(h.text("RADESYS").as_deref(), Some("ICRS"));
        for (x, y) in [(1., 1.), (135., 43.), (181., 189.)] {
            let (a, b) = source.to_sky(x, y);
            let (c, d) = sky.to_sky(x, y);
            assert!((a - c).hypot(b - d) < 1e-10, "frame {n}, pixel {x},{y}: {a},{b} vs {c},{d}");
        }
    }
}

#[test]
fn a_non_degree_sky_axis_is_never_used_for_positions() {
    let dir = temp("units");
    let mut f = Frame::new(0, 0.);
    f.extra.push("CUNIT1  = 'rad'".into());
    f.write(&dir.join("rad.fits"));
    let v = run(&dir, "deep", &["rad.fits", "--map", "mask.fits"], 0);
    assert!(v.to_string().contains("CUNIT1"));
    assert!(crabfits::open(dir.join("mask.fits")).unwrap().sky(0).is_err());
}

fn raster(dir: &Path, file: &str, part: usize) -> Vec<f32> {
    let f = crabfits::open(dir.join(file)).unwrap();
    f.image(part).unwrap().region(&[0..SIZE, 0..SIZE]).unwrap()
}

#[test]
fn joint_search_matches_the_saved_stack_only_and_counts_independent_coverage() {
    let dir = temp("joint");
    sequence(&dir, 4, |_, f| {
        f.extra.push("FILTER  = 'r'".into());
        f.extra.push("MAGZERO = 25.".into());
        f.add(14., 21., 0.92, 8.);
        f.add(-20., -22., -0.8, 9.);
    });
    let old = std::fs::read(dir.join("e0.fits")).unwrap();
    std::fs::copy(dir.join("e0.fits"), dir.join("e4.fits")).unwrap();
    let v = run(
        &dir,
        "deep",
        &[
            ".",
            "--coadd",
            "combined.fits",
            "--report",
            "deep.json",
            "--depth-map",
            "depth.fits",
            "--aperture-px",
            "6",
            "--sky-map",
            "sky.fits",
            "--mesh-size",
            "42",
            "--multiscale-sky",
        ],
        0,
    );
    assert_eq!(v["image"]["file"], "combined.fits");
    assert_eq!(v["image"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(v["joint"]["used"], 4);
    assert_eq!(v["joint"]["groups"], json!([2, 2]));
    assert_eq!(v["joint"]["frames"][4]["counts_for_repetition"], false);
    assert_eq!(v["sky_scales"]["grids"].as_array().unwrap().len(), 3);
    assert!(v["depth"]["sky_boxes"].as_u64().unwrap() > 500);
    let at = raster(&dir, "combined.fits", 1);
    assert_eq!(at[90 * SIZE + 90], 4.);
    assert_eq!(at[90 * SIZE], 3.);
    let diff = &v["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["sign"] == "positive" && (number(&r["x"]) - 110.).hypot(number(&r["y"]) - 117.) < 7.)
        .expect("repeat source");
    assert!(
        v["joint"]["regions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["region_id"] == diff["id"] && r["same_sign"] == true && r["split_test"] == "detected_in_both")
    );
    assert_eq!(old, std::fs::read(dir.join("e0.fits")).unwrap());
    assert!(
        cli(&dir, "view", &["combined.fits", "--no-open", "--deep", "deep.json", "-o", "joint.html"]).status.success()
    );
    let page = std::fs::read_to_string(dir.join("joint.html")).unwrap();
    assert!(page.contains("\"split\":\"Peak seen in both groups\""));
    assert!(!page.contains("e0.fits"));
    assert!(!cli(&dir, "view", &["e0.fits", "--no-open", "--deep", "deep.json", "-o", "wrong.html"]).status.success());
    let unsaved = run(&dir, "deep", &["e1.fits", "--add", "e2.fits", "--report", "noimage.json"], 0);
    assert!(unsaved["image"]["sha256"].is_null());
    failed(
        &dir,
        "view",
        &["e1.fits", "--deep", "noimage.json", "--no-open", "-o", "wrong-unsaved.html"],
        "in-memory coadd",
    );
    for name in ["depth.fits", "sky.fits"] {
        failed(&dir, "deep", &[name], "Diagnostic map");
    }
}

#[test]
fn deep_rejects_repeated_exposures_and_inconsistent_metadata() {
    let dir = temp("joint-errors");
    sequence(&dir, 4, |k, f| {
        f.extra.push(format!("FILTER  = '{}'", if k == 3 { "g" } else { "r" }));
        if k == 1 {
            f.epoch = None;
        }
        if k == 2 {
            f.extra.push("MAGZERO = 24.".into());
        }
    });
    failed(&dir, "deep", &["e0.fits", "--add", "e0.fits"], "same_file");
    failed(&dir, "deep", &["e0.fits", "--add", "e1.fits"], "unknown_time");
    failed(&dir, "deep", &["e0.fits", "--add", "e2.fits"], "zero points");
    failed(&dir, "deep", &["e0.fits", "--add", "e3.fits"], "different filter");
    failed(&dir, "deep", &["e0.fits", "--depth-map", "d.fits"], "zero point");
    failed(&dir, "deep", &["e2.fits", "--depth-map", "d.fits", "--aperture-px", "64"], "24 complete");
    failed(&dir, "deep", &["e0.fits", "--map", "d.fits", "--sky-map", "./d.fits"], "separate names");
    failed(&dir, "deep", &["e0.fits", "--stream-map", "d.fits", "--streams", "--stream-width", "4"], "odd");
    failed(&dir, "deep", &["e0.fits", "--coadd", "d.fits"], "folder");
    assert!(!dir.join("d.fits").exists());
}

#[test]
fn signed_ridges_are_localised_on_both_axes_and_in_the_diagonal() {
    for (label, a, b) in [("horizontal", 1., 0.), ("vertical", 0., 1.), ("diagonal", 1., 1.), ("steep", -0.5, 1.)] {
        let dir = temp(label);
        let mut f = Frame::new(0, 0.);
        for (i, p) in f.pixels.iter_mut().enumerate() {
            let (x, y) = ((i % SIZE + 1) as f64 - 96., (i / SIZE + 1) as f64 - 96.);
            let (s, t) = (x * a + y * b, y * a - x * b);
            if s.abs() < 40. && (t.abs() - 30.).abs() <= 2.5 {
                *p += 1.8 * t.signum() as f32;
            }
        }
        f.write(&dir.join("image.fits"));
        let v = run(&dir, "deep", &["image.fits", "--streams", "--stream-map", "ridge.fits", "--sky-level", "200"], 0);
        let map = raster(&dir, "ridge.fits", 0);
        let rows = v["streams"]["segments"].as_array().unwrap();
        assert_eq!(v["streams"]["filters"].as_array().unwrap().len(), 16);
        for sign in [1., -1.] {
            let hit = rows
                .iter()
                .find(|r| {
                    let x = number(&r["x"]) - 96.;
                    let y = number(&r["y"]) - 96.;
                    let theta = number(&r["angle_ccw_from_x_deg"]).to_radians();
                    (a * theta.sin() - b * theta.cos()).abs() < 0.2
                        && (y * a - x * b - sign * 30.).abs() <= 4.
                        && sign * number(&r["score"]) > 5.
                })
                .unwrap_or_else(|| panic!("{label} {rows:?}"));
            let at = (number(&hit["y"]) as usize - 1) * SIZE + number(&hit["x"]) as usize - 1;
            assert_eq!(map[at], number(&hit["score"]) as f32);
        }
    }
}

#[test]
fn halo_fits_remove_the_measured_wings_and_leave_masked_cores_unsupported() {
    let dir = temp("halos");
    let mut f = Frame::new(0, 0.);
    f.add(0., 0., 60., 10.);
    f.write(&dir.join("h.fits"));
    let original = raster(&dir, "h.fits", 0);
    std::fs::write(dir.join("stars.csv"), "x,y,core,radius\n96,96,6,40\n").unwrap();
    let v = run(
        &dir,
        "deep",
        &["h.fits", "--halo-stars", "stars.csv", "--halo-model", "hmodel.fits", "--map", "class.fits"],
        0,
    );
    let halo = raster(&dir, "hmodel.fits", 0);
    let centre = 95 * SIZE + 95;
    assert_eq!(v["halos"]["incomplete_profiles"], 0);
    assert!(halo[centre].is_nan());
    assert_eq!(raster(&dir, "class.fits", 0)[centre], 255.);
    assert!(halo[centre + 15] > 15.);
    assert_eq!(halo[centre + 41], 0.);
    assert_eq!(original, raster(&dir, "h.fits", 0));
    std::fs::write(dir.join("stars.csv"), "x,y,core,radius\nNaN,2,6,40\n").unwrap();
    failed(&dir, "deep", &["h.fits", "--halo-stars", "stars.csv"], "centres inside");
}

#[test]
fn injection_controls_are_separate_reproducible_and_bound_to_the_actual_count() {
    let dir = temp("recover");
    Frame::new(1, 0.).write(&dir.join("f.fits"));
    let before = run(&dir, "deep", &["f.fits", "--scales", "9,17"], 0);
    let args = ["f.fits", "--scales", "9,17", "--inject", "12", "--seed", "32"];
    let result = run(&dir, "deep", &args, 0);
    let mut again = args.to_vec();
    again.extend(["--threads", "3", "--json"]);
    let parallel: Value = serde_json::from_slice(&cli(&dir, "deep", &again).stdout).unwrap();
    assert_eq!(parallel, result);
    assert_eq!(before["regions"], result["regions"]);
    assert_eq!(before["background"], result["background"]);
    let test = &result["injections"];
    assert_eq!(test["placed"], 12);
    assert!(test["recovered"].as_u64().unwrap() > 2);
    let ids = test["trial"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["trial_region"].as_u64())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), test["recovered"].as_u64().unwrap() as usize);
}

#[test]
fn a_single_frame_feature_is_not_repeated_just_because_both_sums_are_positive() {
    let dir = temp("joint-negative-control");
    sequence(&dir, 4, |k, f| {
        f.extra.push("FILTER  = 'r'".into());
        f.add(0., 0., if k == 0 { 4.0 } else { 0.12 }, 10.);
    });
    let r = run(&dir, "deep", &[".", "--sky-level", "200", "--scales", "9,17"], 0);
    let at = r["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["sign"] == "positive" && (number(&r["x"]) - 96.).hypot(number(&r["y"]) - 96.) < 10.)
        .unwrap();
    let test = r["joint"]["regions"].as_array().unwrap().iter().find(|r| r["region_id"] == at["id"]).unwrap();
    assert_eq!(test["same_sign"], true);
    assert_eq!(test["split_test"], "not_repeated");
    assert_eq!(test["peak_in_group_footprint"], json!([true, false]));
}

#[test]
fn joint_scales_flux_before_weighting_and_keeps_the_input_reference() {
    let dir = temp("joint-gain");
    sequence(&dir, 4, |k, f| {
        f.extra.push("FILTER  = 'r'".into());
        f.extra.push(format!("MAGZP   = {}", if k % 2 == 0 { 25. } else { 25. + 2.5 * 2f64.log10() }));
        f.add(0., 0., 2., 8.);
        if k % 2 == 1 {
            for v in &mut f.pixels {
                *v *= 2.;
            }
        }
    });
    let r = run(
        &dir,
        "deep",
        &["e2.fits", "--add", "e1.fits", "--add", "e3.fits", "--add", "e0.fits", "--coadd", "blend.fits"],
        0,
    );
    assert_eq!(r["joint"]["reference"], 1);
    assert_eq!(r["joint"]["frames"][0]["file"], "e2.fits");
    assert!((number(&r["joint"]["frames"][1]["joint"]["gain"]) - 0.5).abs() < 1e-8);
    let s0 = number(&r["joint"]["frames"][0]["joint"]["sigma"]);
    let s1 = number(&r["joint"]["frames"][1]["joint"]["sigma"]);
    assert!((s0 / s1 - 1.).abs() < 0.1);
    let hdr = crabfits::open(dir.join("blend.fits")).unwrap();
    assert_eq!(hdr.parts()[0].header.float("CRPIX1").unwrap(), Some(89.));
    assert_eq!(hdr.parts()[0].header.float("MAGZP").unwrap(), Some(25.));
    assert!(!hdr.parts()[0].header.has("DATE-OBS"));
}

#[test]
fn saturation_is_dilated_before_resampling_and_unknown_bands_are_refused() {
    let dir = temp("joint-saturated");
    sequence(&dir, 4, |k, f| {
        f.extra.push("FILTER  = 'r'".into());
        if k == 1 {
            f.pixels[95 * SIZE + 95 + 9] = 20_000.;
        }
    });
    let r = run(&dir, "deep", &[".", "--grow-mask", "2", "--coadd", "blend.fits"], 0);
    assert_eq!(r["joint"]["frames"][1]["joint"]["saturation_masked"], 25);
    let counts = raster(&dir, "blend.fits", 1);
    let idx = 95 * SIZE + 95;
    assert_eq!(counts[idx], 3.);
    assert_eq!(counts[idx + 2 * SIZE - 2], 3.);
    assert_eq!(counts[idx + 3], 4.);
    sequence(&dir, 2, |_, f| f.extra.push("FILTER  = 'UNKNOWN'".into()));
    failed(&dir, "deep", &["e0.fits", "--add", "e1.fits"], "requires a filter");
}

#[test]
fn masked_split_peak_is_untested_instead_of_a_negative_result() {
    let dir = temp("joint-masked");
    let mut a = Frame::new(0, 0.);
    let mut b = Frame::new(1, 0.);
    for frame in [&mut a, &mut b] {
        frame.extra.push("FILTER  = 'r'".into());
        frame.add(0., 0., 1.6, 6.);
    }
    for y in 90..=100 {
        for x in 90..=100 {
            let i = y * SIZE + x;
            // Hide the central pixels in each split. The coadd is identical
            // to the original field. Neither split can test its peak.
            a.pixels[i] += 14.;
            b.pixels[i] -= 14.;
        }
    }
    a.write(&dir.join("a.fits"));
    b.write(&dir.join("b.fits"));
    let v = run(&dir, "deep", &[".", "--sky-level", "200", "--scales", "9,17"], 0);
    let at = v["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["sign"] == "positive" && (number(&r["x"]) - 96.).hypot(number(&r["y"]) - 96.) < 10.)
        .unwrap();
    let test = v["joint"]["regions"].as_array().unwrap().iter().find(|r| r["region_id"] == at["id"]).unwrap();
    assert_eq!(test["split_test"], "unavailable");
    assert_eq!(test["peak_in_group_footprint"], json!([null, null]));
}
