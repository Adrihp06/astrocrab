//! End-to-end tests for new FITS products. All inputs are generated here.
//! Use separate directories so parallel CI jobs never open one another's files.
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("imaging-{name}-{}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn cmd(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_astrocrab"))
            .current_dir(&self.0)
            .args(args)
            .env("ASTROCRAB_DATA", &self.0)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        let a = [args, &["--json"]].concat();
        let r = self.cmd(&a);
        assert!(r.status.success(), "{a:?}: {}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice(&r.stdout).unwrap()
    }
    fn err(&self, args: &[&str], message: &str) {
        let r = self.cmd(args);
        let e = String::from_utf8_lossy(&r.stderr);
        assert!(!r.status.success() && !e.contains("panicked") && e.contains(message), "{args:?} {e}");
    }
    fn data(&self, name: &str, index: usize) -> Vec<f32> {
        crabfits::open(self.0.join(name)).unwrap().image(index).unwrap().read().unwrap()
    }
    fn pair(&self) {
        image(&self.0.join("a.fits"), (80, 64), &field(0., 0.), &[]);
        image(&self.0.join("b.fits"), (80, 64), &field(3., -4.), &[]);
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn image(path: &Path, (w, h): (usize, usize), p: &[f32], extra: &[(&str, &str)]) {
    let planes = p.len() / (w * h);
    assert_eq!(p.len(), w * h * planes);
    let mut b = Vec::new();
    let mut push = |key: &str, val: &str| {
        let line = if val.starts_with('\'') { format!("{key:<8}= {val:<20}") } else { format!("{key:<8}= {val:>20}") };
        b.extend(format!("{line:<80}").into_bytes())
    };
    push("SIMPLE", "T");
    push("BITPIX", "-32");
    push("NAXIS", if planes == 1 { "2" } else { "3" });
    push("NAXIS1", &w.to_string());
    push("NAXIS2", &h.to_string());
    if planes > 1 {
        push("NAXIS3", &planes.to_string());
    }
    for (key, value) in extra {
        push(key, value);
    }
    b.extend(format!("{:<80}", "END").into_bytes());
    b.resize(b.len().div_ceil(2880) * 2880, b' ');
    b.extend(p.iter().flat_map(|x| x.to_be_bytes()));
    b.resize(b.len().div_ceil(2880) * 2880, 0);
    fs::write(path, b).unwrap()
}

fn field(dx: f64, dy: f64) -> Vec<f32> {
    (0..80 * 64)
        .map(|k| {
            let x = (k % 80) as f64 + 1. - dx;
            let y = (k / 80) as f64 + 1. - dy;
            let mut v = 5.;
            for (i, (a, b)) in [(17., 20.), (45., 15.), (27., 48.), (66., 41.)].into_iter().enumerate() {
                v += 100. * (i + 1) as f64 * (-((x - a).powi(2) + (y - b).powi(2)) / 3.).exp();
            }
            v as f32
        })
        .collect()
}
fn wcs() -> Vec<(&'static str, &'static str)> {
    vec![
        ("CTYPE1", "'RA---TAN'"),
        ("CTYPE2", "'DEC--TAN'"),
        ("CRVAL1", "120.0"),
        ("CRVAL2", "20.0"),
        ("CDELT1", "-0.0001"),
        ("CDELT2", "0.0001"),
        ("CRPIX1", "41."),
        ("CRPIX2", "32."),
        ("FILTER", "'R'"),
        ("BUNIT", "'ADU'"),
        ("EXPTIME", "12.0"),
        ("DATE-OBS", "'2024-12-01T22:00:00'"),
    ]
}

#[test]
fn stars_register_the_second_exposure_in_the_first_grid() {
    let dir = Dir::new("stars");
    dir.pair();
    let a = dir.ok(&["stack", "a.fits", "b.fits", "--align", "stars", "--integer", "--threads", "1", "-o", "s.fits"]);
    assert_eq!(a["inputs"][1]["method"], "stars");
    assert_eq!(a["inputs"][1]["matches"], 4);
    assert_eq!(a["inputs"][1]["applied_px"], json!([-3., 4.]));
    assert_eq!(a["full_support"], 77 * 60);
    let b = dir.data("s.fits", 0);
    let count = dir.data("s.fits", 1);
    let truth = field(0., 0.);
    for i in 0..b.len() {
        assert_eq!(b[i], truth[i]);
        assert_eq!(count[i], if i % 80 < 77 && i / 80 >= 4 { 2. } else { 1. });
    }
    let file = crabfits::open(dir.0.join("s.fits")).unwrap();
    assert_eq!(file.find("NEXP"), Some(1));
    assert_eq!(file.parts()[0].header.text("ACPROD").unwrap(), "STACK");
    assert!(!file.parts()[0].header.has("DATE-OBS"));
    let c = dir.ok(&[
        "stack",
        "a.fits",
        "b.fits",
        "--integer",
        "--threads",
        "4",
        "--target",
        "17,20",
        "--max-shift",
        "7",
        "-o",
        "target.fits",
    ]);
    assert_eq!(c["inputs"][1]["method"], "target");
    assert_eq!(b, dir.data("target.fits", 0));
    dir.err(&["stack", "a.fits", "b.fits", "--align", "stars", "--max-shift", "2", "-o", "bad.fits"], "translation");
    dir.err(&["stack", "a.fits", "b.fits", "--target", "81,1", "-o", "bad.fits"], "outside");
    dir.err(&["stack", "a.fits", "b.fits", "--target", "17,20", "-o", "bad.fits"], "ambiguous");
}

#[test]
fn a_fractional_shift_is_resampled_with_no_wrap() {
    let d = Dir::new("fraction");
    image(&d.0.join("a.fits"), (80, 64), &field(0., 0.), &[]);
    image(&d.0.join("b.fits"), (80, 64), &field(-3.25, 4.5), &[]);
    let v = d.ok(&["stack", "a.fits", "b.fits", "--min-count", "2", "-o", "s.fits"]);
    let shift = &v["inputs"][1]["applied_px"];
    assert!((shift[0].as_f64().unwrap() - 3.25).abs() < 0.01);
    assert!((shift[1].as_f64().unwrap() + 4.5).abs() < 0.01);
    let b = d.data("s.fits", 0);
    let count = d.data("s.fits", 1);
    assert_eq!(count[2], 1.);
    assert_eq!(count[4], 2.);
    assert!(b[2].is_nan() && b[80 * 63 + 67].is_nan());
    let reference = field(0., 0.);
    let displaced = field(-3.25, 4.5);
    let k = 19 * 80 + 16;
    let interp = |i: usize| 0.25 * displaced[i + 4 * 80 - 4] + 0.75 * displaced[i + 4 * 80 - 3];
    assert!((b[k] - (reference[k] + (interp(k) + interp(k + 80)) / 2.) / 2.).abs() < 0.05);
}

#[test]
fn wcs_alignment_and_cutout_headers_share_the_reference_grid() {
    let d = Dir::new("wcs");
    let mut other = wcs();
    other[6].1 = "44.";
    other[7].1 = "28.";
    image(&d.0.join("a.fits"), (80, 64), &field(0., 0.), &wcs());
    image(&d.0.join("b.fits"), (80, 64), &field(3., -4.), &other);
    let v = d.ok(&["stack", "a.fits", "b.fits", "-o", "s.fits"]);
    assert_eq!(v["inputs"][1]["method"], "wcs");
    assert_eq!(v["full_support"], 77 * 60);
    let b = d.data("s.fits", 0);
    for (v, t) in b.iter().zip(field(0., 0.)) {
        assert!((v - t).abs() < 0.005);
    }
    d.ok(&["restore", "s.fits", "--region", "8,9,47,38", "--fwhm", "2.5", "-o", "crop.fits"]);
    let file = crabfits::open(d.0.join("crop.fits")).unwrap();
    for i in 0..=1 {
        let h = &file.parts()[i].header;
        assert_eq!(h.float("CRPIX1").unwrap(), Some(34.));
        assert_eq!(h.float("CRPIX2").unwrap(), Some(24.));
        assert_eq!(h.text("BUNIT").as_deref(), Some("ADU"));
        assert!(!h.has("DATE-OBS") && !h.has("EXPTIME"));
        assert_eq!(file.image(i).unwrap().shape(), &[47, 38]);
    }
    let source = d.data("crop.fits", 1);
    for k in 0..source.len() {
        assert_eq!(source[k], b[(8 + k / 47) * 80 + 7 + k % 47]);
    }
}

#[test]
fn finite_support_median_and_clipping_are_counted_after_rejection() {
    let d = Dir::new("median");
    let hole = f32::NAN;
    for (name, p) in [
        ("a", [12., hole, hole, hole, 1., 4.]),
        ("b", [12., 4., hole, hole, 8., 6.]),
        ("c", [999., 6., hole, 4., 7., 9.]),
    ] {
        image(&d.0.join(format!("{name}.fits")), (3, 2), &p, &[]);
    }
    for (mode, first, n) in [("mean", 341., 3.), ("median", 12., 3.), ("clipped", 12., 2.)] {
        let name = format!("{mode}.fits");
        let v = d.ok(&[
            "stack",
            "a.fits",
            "b.fits",
            "c.fits",
            "--align",
            "none",
            "--combine",
            mode,
            "--min-count",
            "2",
            "-o",
            &name,
        ]);
        let a = d.data(&name, 0);
        assert_eq!(a[0], first);
        assert_eq!(a[1], 5.);
        assert!(a[2].is_nan() && a[3].is_nan());
        assert_eq!(d.data(&name, 1), [n, 2., 0., 1., if mode == "clipped" { 2. } else { 3. }, 3.]);
        assert_eq!(v["finite_pixels"], 4);
    }
    d.err(&["stack", "a.fits", "b.fits", "--combine", "clipped", "-o", "bad.fits"], "three");
    d.err(&["stack", "a.fits", "b.fits", "--align", "wcs", "-o", "bad.fits"], "WCS");
    d.err(&["stack", "a.fits", "b.fits", "--align", "none", "--integer", "-o", "bad.fits"], "translation");
}

#[test]
fn scales_and_units_are_checked_even_if_the_first_value_is_missing() {
    let dir = Dir::new("units");
    dir.pair();
    image(&dir.0.join("b.fits"), (80, 64), &field(0., 0.), &wcs());
    for (key, val, why) in [("BUNIT", "'electron'", "units"), ("FILTER", "'r'", "filters"), ("EXPTIME", "11.", "times")]
    {
        image(&dir.0.join("c.fits"), (80, 64), &field(0., 0.), &[(key, val)]);
        dir.err(&["stack", "a.fits", "b.fits", "c.fits", "--align", "none", "-o", "bad.fits"], why);
        assert!(!dir.0.join("bad.fits").exists());
    }
    image(&dir.0.join("c.fits"), (40, 128), &field(0., 0.), &[]);
    dir.err(&["stack", "a.fits", "c.fits", "--align", "none", "-o", "bad.fits"], "dimensions");
}

#[test]
fn image_products_never_replace_inputs_or_other_files() {
    let d = Dir::new("protected");
    d.pair();
    let source = d.0.join("a.fits");
    let original = fs::read(&source).unwrap();
    fs::hard_link(&source, d.0.join("alias.fits")).unwrap();
    fs::write(d.0.join("kept.fits"), b"keep this").unwrap();
    for out in ["a.fits", "alias.fits", "kept.fits"] {
        d.err(&["stack", "a.fits", "b.fits", "-o", out], "already exists");
        d.err(&["restore", "a.fits", "--fwhm", "4", "-o", out], "already exists");
    }
    d.err(&["stack", "a.fits", "alias.fits", "-o", "bad.fits"], "duplicate");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("missing.fits", d.0.join("broken.fits")).unwrap();
        d.err(&["restore", "a.fits", "--fwhm", "4", "-o", "broken.fits"], "already exists");
        assert!(!d.0.join("missing.fits").exists());
    }
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(d.0.join("kept.fits")).unwrap(), b"keep this");
}

#[test]
fn restoration_retains_the_original_and_labels_the_display() {
    let d = Dir::new("restore");
    let mut p = field(0., 0.);
    p[2500] = f32::NAN;
    image(&d.0.join("a.fits"), (80, 64), &p, &wcs());
    for method in ["unsharp", "rl"] {
        let name = format!("{method}.fits");
        let v = d.ok(&[
            "restore",
            "a.fits",
            "--method",
            method,
            "--fwhm",
            "2",
            "--threads",
            "1",
            "--noise",
            "0.01",
            "-o",
            &name,
        ]);
        assert_eq!(v["display_only"], true);
        assert_eq!(v["unfiltered_hdu"], 1);
        let file = crabfits::open(d.0.join(&name)).unwrap();
        assert_eq!(file.find("ORIGINAL"), Some(1));
        assert_eq!(file.parts()[0].header.text("ACPROD").as_deref(), Some("DISPLAY"));
        assert_eq!(file.parts()[1].header.text("ACPROD").as_deref(), Some("SOURCE"));
        let filtered = d.data(&name, 0);
        assert!(filtered[2500].is_nan());
        assert!(filtered[19 * 80 + 16] > p[19 * 80 + 16]);
        for (v, w) in d.data(&name, 1).iter().zip(&p) {
            assert_eq!(v.to_bits(), w.to_bits());
        }
        let crop = format!("cut-{name}");
        d.ok(&[
            "restore",
            "a.fits",
            "--method",
            method,
            "--threads",
            "3",
            "--fwhm",
            "2",
            "--noise",
            "0.01",
            "--region",
            "9,13,22,17",
            "-o",
            &crop,
        ]);
        for (i, &x) in d.data(&crop, 0).iter().enumerate() {
            assert!((x - filtered[(i / 22 + 12) * 80 + 8 + i % 22]).abs() < 0.0002);
        }
        d.err(&["restore", &name, "--fwhm", "3", "-o", "double.fits"], "unfiltered");
        d.err(&["stack", "a.fits", &name, "--align", "none", "-o", "bad.fits"], "derived");
        let r = d.cmd(&["view", &name, "--offline", "--no-open", "-o", "inspect.html"]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let html = fs::read_to_string(d.0.join("inspect.html")).unwrap();
        assert!(html.contains("\"product\":\"DISPLAY\"") && html.contains("unfiltered measurements"));
    }
    d.ok(&["restore", "rl.fits", "--part", "1", "--fwhm", "3", "-o", "refilter.fits"]);
    assert_eq!(d.data("refilter.fits", 1)[0], p[0]);
}

#[test]
fn display_planes_are_viewable_but_are_not_source_measurements() {
    let d = Dir::new("notice");
    let mut samples = field(0., 0.);
    // The science HDU has a measurable background. The count map is flat.
    for (i, p) in samples.iter_mut().enumerate() {
        *p += (i * 13 % 47) as f32 * 0.001;
    }
    for name in ["a.fits", "b.fits"] {
        image(&d.0.join(name), (80, 64), &samples, &wcs());
    }
    d.ok(&["stack", "a.fits", "b.fits", "--align", "none", "-o", "s.fits"]);
    d.ok(&["restore", "s.fits", "--fwhm", "2", "-o", "r.fits"]);
    for (name, part, kind, msg, valid) in
        [("s.fits", "1", "COVERAGE", "exposure count", "0"), ("r.fits", "0", "DISPLAY", "unfiltered", "1")]
    {
        d.err(&["detect", name, "--part", part], msg);
        d.err(&["identify", name, "--pixel", "17", "20", "--origin", "1", "--part", part, "--offline"], msg);
        let r = d.cmd(&["view", name, "--part", part, "--offline", "--no-open", "-o", "read.html"]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let html = fs::read_to_string(d.0.join("read.html")).unwrap();
        let raw = html
            .split_once(r#"<script type="application/json" id="data">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let display: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(display["product"], kind);
        assert!(display["command"].is_null());
        assert_eq!(display["detections"], 0);
        assert_eq!(display["detection_status"], "Detection off");
        if part == "0" {
            d.err(&["annotate", name, "--offline"], msg);
            d.err(&["deep", name], msg);
            d.err(&["compare", name, "s.fits"], msg);
        }
        let r = d.cmd(&["detect", name, "--part", valid]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    }
}

#[test]
fn invalid_options_fail_without_a_product() {
    let d = Dir::new("invalid");
    d.pair();
    for args in [
        ["--fwhm", "NaN"],
        ["--region", "81,1,1,1"],
        ["--region", "0,1,12,12"],
        ["--iterations", "5"],
        ["--amount", "4"],
        ["--damping", "NaN"],
        ["--noise", "-1"],
        ["--background", "0"],
    ] {
        let mut cmd = vec!["restore", "a.fits", "-o", "bad.fits"];
        if args[0] != "--fwhm" {
            cmd.extend(["--fwhm", "3"]);
        }
        cmd.extend(args);
        d.err(&cmd, "");
        assert!(!d.0.join("bad.fits").exists());
    }
    for args in [["--iterations", "51"], ["--amount", "2"]] {
        d.err(&["restore", "a.fits", "--method", "rl", "--fwhm", "3", args[0], args[1], "-o", "bad.fits"], args[0]);
    }
}

#[test]
fn planes_are_explicit_and_large_counts_do_not_wrap() {
    let d = Dir::new("planes");
    let files = d.0.join("set");
    fs::create_dir_all(&files).unwrap();
    for k in 0..256 {
        let p = [2., 4., 5., 6., k as f32, 1., 2., 3.];
        image(&files.join(format!("{k:03}.fits")), (2, 2), &p, &[]);
    }
    d.ok(&["stack", "set", "--plane", "2", "--align", "none", "--threads", "1", "-o", "s.fits"]);
    assert_eq!(d.data("s.fits", 1), vec![256.; 4]);
    assert_eq!(d.data("s.fits", 0), [127.5, 1., 2., 3.]);
    d.ok(&["restore", "set/001.fits", "--plane", "2", "--fwhm", "3", "--amount", "0", "-o", "r.fits"]);
    assert_eq!(d.data("r.fits", 1), [1., 1., 2., 3.]);
}
