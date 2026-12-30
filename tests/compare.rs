//! `astrocrab compare` on simulated pairs whose truth is written here, not by the program under test: positions on a
//! tangent plane, fluxes, widths, noise from a generator of this file. Nothing asks the network.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SIZE: usize = 160;
const PIXEL: f64 = 0.5; // arcsec
const CRVAL: (f64, f64) = (150.0, 2.2);

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("compare-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .arg("compare")
        .args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap()
}

/// The JSON report and the exit code
fn json(args: &[&str]) -> (i32, Value) {
    let mut a = args.to_vec();
    a.push("--json");
    let r = run(&a);
    let code = r.status.code().expect("it did not die of a signal");
    let v: Value = serde_json::from_slice(&r.stdout).unwrap_or_else(|e| {
        panic!("{e}: {} {}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr))
    });
    (code, v)
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

// ---------------------------------------------------------------------------------------------------------------------
// The simulation

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        let (a, b) = (self.next(), self.next());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

/// What is in the sky, in arcsec east and north of the field centre, and how bright (counts of the reference)
struct Sky {
    stars: Vec<(f64, f64, f64)>,
    /// centre, flux, axis ratio, position angle (deg): four concentric Gaussians make the disc
    galaxy: (f64, f64, f64, f64, f64),
}

impl Sky {
    fn new(seed: u64) -> Self {
        Self::with_stars(seed, 40)
    }
    /// Few stars: the alignment, the PSF and the flux scale cannot be verified from them
    fn with_stars(seed: u64, n: usize) -> Self {
        let mut r = Rng(seed);
        let stars =
            (0..n).map(|_| (r.between(-32.0, 32.0), r.between(-32.0, 32.0), 10f64.powf(r.between(3.0, 4.5)))).collect();
        Self { stars, galaxy: (-6.0, 4.0, 8.0e4, 0.6, 30.0) }
    }
}

struct Look {
    seed: u64,
    fwhm: f64, // pixels
    width_gradient: f64,
    sky: f64,
    gradient: f64,
    noise: f64,
    flux_scale: f64,
    shift: (f64, f64), // pointing, in pixels
    filter: &'static str,
    date: &'static str,
    /// fake sources: east, north in arcsec and flux in counts of this image
    added: Vec<(f64, f64, f64)>,
    /// header only: how many pixels the WCS is wrong by
    wcs_error: (f64, f64),
    nan_strip: usize,
    /// noise that this image has in common with another one: seed and sigma (counts)
    shared: (u64, f64),
}

impl Look {
    fn reference() -> Self {
        Self {
            seed: 11,
            fwhm: 2.6,
            width_gradient: 0.,
            sky: 80.0,
            gradient: 0.0,
            noise: 2.5,
            flux_scale: 1.0,
            shift: (0.0, 0.0),
            filter: "r",
            date: "2026-03-01T03:00:00",
            added: vec![],
            wcs_error: (0.0, 0.0),
            nan_strip: 0,
            shared: (0, 0.0),
        }
    }
    fn science() -> Self {
        Self {
            seed: 12,
            fwhm: 3.4,
            width_gradient: 0.,
            sky: 300.0,
            gradient: 3.0,
            noise: 4.0,
            flux_scale: 2.2,
            shift: (0.7, -0.4),
            filter: "r",
            date: "2026-03-14T03:00:00",
            added: vec![],
            wcs_error: (0.0, 0.0),
            nan_strip: 0,
            shared: (0, 0.0),
        }
    }
}

fn card(k: &str, v: &str) -> String {
    format!("{k:<8}= {v:>20}").chars().chain(std::iter::repeat(' ')).take(80).collect()
}

fn text(v: &str) -> String {
    format!("'{v:<8}'")
}

fn render(path: &Path, sky: &Sky, look: &Look) {
    render_at_size(path, sky, look, SIZE)
}

fn render_at_size(path: &Path, sky: &Sky, look: &Look, size: usize) {
    let mut r = Rng(look.seed.wrapping_mul(7919).wrapping_add(13));
    let c = size as f64 / 2.0 + 0.5;
    let sigma = look.fwhm / 2.3548;
    let mut px = vec![0.0f64; size * size];
    for j in 0..size {
        for i in 0..size {
            px[j * size + i] = look.sky + look.gradient * (i as f64 / size as f64 - 0.5);
        }
    }
    let mut blob = |x: f64, y: f64, flux: f64, s: f64, q: f64, pa: f64| {
        let (cp, sp) = (pa.to_radians().cos(), pa.to_radians().sin());
        let reach = (5.0 * s / q.min(1.0)).ceil() as i64 + 1;
        for j in (y as i64 - reach).max(0)..=(y as i64 + reach).min(size as i64 - 1) {
            for i in (x as i64 - reach).max(0)..=(x as i64 + reach).min(size as i64 - 1) {
                let (dx, dy) = (i as f64 + 1.0 - x, j as f64 + 1.0 - y);
                let (u, v) = (dx * cp + dy * sp, -dx * sp + dy * cp);
                let e = (u / s).powi(2) + (v / (s * q)).powi(2);
                px[j as usize * size + i as usize] += flux / (std::f64::consts::TAU * s * s * q) * (-0.5 * e).exp();
            }
        }
    };
    // east is to the left of the image
    let at = |xi: f64, eta: f64| (c + look.shift.0 - xi / PIXEL, c + look.shift.1 + eta / PIXEL);
    for (xi, eta, f) in &sky.stars {
        let (x, y) = at(*xi, *eta);
        let width = sigma * (1. + look.width_gradient * (x / size as f64 - 0.5));
        blob(x, y, f * look.flux_scale, width, 1.0, 0.0);
    }
    let (gx, gy, gf, q, pa) = sky.galaxy;
    let (x, y) = at(gx, gy);
    for (s, share) in [(1.6, 0.35), (3.2, 0.35), (5.5, 0.2), (9.0, 0.1)] {
        // the PSF adds its variance to the width of each Gaussian
        let w = ((s / PIXEL) * (s / PIXEL) + sigma * sigma).sqrt();
        blob(x, y, gf * share * look.flux_scale, w, q, pa);
    }
    for (xi, eta, f) in &look.added {
        let (x, y) = at(*xi, *eta);
        blob(x, y, *f, sigma, 1.0, 0.0);
    }
    let mut bytes = Vec::with_capacity(size * size * 4);
    let mut common = Rng(look.shared.0.wrapping_mul(104_729).wrapping_add(7));
    for (k, v) in px.iter().enumerate() {
        let (i, j) = (k % size, k / size);
        let shared = if look.shared.1 > 0.0 { look.shared.1 * common.normal() } else { 0.0 };
        let mut v = (v + look.noise * r.normal() + shared) as f32;
        if look.nan_strip > 0 && (i < look.nan_strip || j < look.nan_strip) {
            v = f32::NAN;
        }
        bytes.extend_from_slice(&v.to_be_bytes());
    }
    let cards = [
        card("SIMPLE", "T"),
        card("BITPIX", "-32"),
        card("NAXIS", "2"),
        card("NAXIS1", &size.to_string()),
        card("NAXIS2", &size.to_string()),
        card("CTYPE1", "'RA---TAN'"),
        card("CTYPE2", "'DEC--TAN'"),
        card("CRVAL1", &format!("{:.9}", CRVAL.0)),
        card("CRVAL2", &format!("{:.9}", CRVAL.1)),
        card("CRPIX1", &format!("{:.4}", c + look.shift.0 + look.wcs_error.0)),
        card("CRPIX2", &format!("{:.4}", c + look.shift.1 + look.wcs_error.1)),
        card("CD1_1", &format!("{:.12E}", -PIXEL / 3600.0)),
        card("CD1_2", "0.0"),
        card("CD2_1", "0.0"),
        card("CD2_2", &format!("{:.12E}", PIXEL / 3600.0)),
        card("FILTER", &text(look.filter)),
        card("DATE-OBS", &text(look.date)),
        card("EXPTIME", "60.0"),
        card("BUNIT", &text("counts")),
        "END".chars().chain(std::iter::repeat(' ')).take(80).collect(),
    ];
    let mut out: Vec<u8> = cards.concat().into_bytes();
    out.resize(out.len().div_ceil(2880) * 2880, b' ');
    out.extend(bytes);
    out.resize(out.len().div_ceil(2880) * 2880, 0);
    std::fs::write(path, out).unwrap();
}

/// The pixel of a sky offset, in the science frame
fn science_pixel(look: &Look, xi: f64, eta: f64) -> (f64, f64) {
    let c = SIZE as f64 / 2.0 + 0.5;
    (c + look.shift.0 - xi / PIXEL, c + look.shift.1 + eta / PIXEL)
}

fn pair(name: &str, sci: Look, refr: Look) -> (PathBuf, PathBuf, PathBuf) {
    pair_in(name, Sky::new(5), sci, refr)
}

fn pair_in(name: &str, sky: Sky, sci: Look, refr: Look) -> (PathBuf, PathBuf, PathBuf) {
    let dir = scratch(name);
    render(&dir.join("science.fits"), &sky, &sci);
    render(&dir.join("reference.fits"), &sky, &refr);
    (dir.clone(), dir.join("science.fits"), dir.join("reference.fits"))
}

fn candidates(v: &Value, which: &str) -> Vec<Value> {
    v["residuals"][which].as_array().cloned().unwrap_or_default()
}

fn has_warning(v: &Value, code: &str) -> bool {
    v["warnings"].as_array().unwrap().iter().any(|w| w["code"] == code)
}

// ---------------------------------------------------------------------------------------------------------------------

/// Another name for a file that the command must see as the same one: a symbolic link where there are any (Unix), and a
/// hard link everywhere else, as `std::os::unix` does not exist on Windows.
fn alias(of: impl AsRef<std::path::Path>, name: impl AsRef<std::path::Path>) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(of, name).unwrap();
    #[cfg(not(unix))]
    std::fs::hard_link(of, name).unwrap();
}

#[test]
fn an_identical_pair_has_no_residuals_and_says_it_validates_nothing() {
    let (d, s, _) = pair("identical", Look::science(), Look::science());
    let (code, v) = json(&[p(&s), p(&s), "--output", p(&d.join("out"))]);
    assert_eq!(candidates(&v, "candidates").len(), 0);
    assert_eq!(candidates(&v, "negative_candidates").len(), 0);
    assert_eq!(code, 2, "the same exposure is degraded, not clean");
    assert!(has_warning(&v, "same_exposure_suspected"));
    assert_eq!(v["adequacy"]["level"], "poor");
    assert_eq!(v["sensitivity"]["valid"], false);
}

#[test]
fn comparison_keeps_the_exact_archive_time_keyword_and_reports_conflicts() {
    let (_, sci, reference) = pair("archive", Look::science(), Look::reference());
    let mut bytes = std::fs::read(&sci).unwrap();
    let replace = |bytes: &mut [u8], key: &[u8], line: &str| {
        let card = bytes.as_chunks_mut::<80>().0.iter_mut().find(|c| c.starts_with(key)).unwrap();
        card.copy_from_slice(format!("{line:<80}").as_bytes());
    };
    replace(&mut bytes, b"DATE-OBS", "DATE_OBS= '2019-02-02T16:24:21.521' / midpoint UTC");
    std::fs::write(&sci, &bytes).unwrap();
    let v = json(&[p(&sci), p(&reference)]).1;
    assert_eq!(v["science"]["date_utc"], "2019-02-02T16:24:21.521+00:00", "{v:#}");
    assert_eq!(v["science"]["date_keyword"], "DATE_OBS");
    assert_eq!(v["reference"]["image"]["date_keyword"], "DATE-OBS");
    replace(&mut bytes, b"EXPTIME", "MJD_OBS = 58516.69 / midpoint UTC");
    std::fs::write(&sci, bytes).unwrap();
    let v = json(&[p(&sci), p(&reference)]).1;
    assert!(v["science"]["date_utc"].is_null() && v["science"]["date_keyword"].is_null());
    assert!(v["science"]["notes"].to_string().contains("disagree"));
}

#[test]
fn two_independent_exposures_of_the_same_sky_leave_nothing() {
    let (_, s, r) = pair("null", Look::science(), Look::reference());
    let (code, v) = json(&[p(&s), p(&r)]);
    assert!(code == 0 || code == 2, "exit {code}");
    assert!(!has_warning(&v, "same_exposure_suspected"));
    // What is left over a bright star after the PSF matching is a residual, but it says so: every one lies on a reference source
    for c in candidates(&v, "candidates").iter().chain(candidates(&v, "negative_candidates").iter()) {
        assert!(c["flags"].as_array().unwrap().iter().any(|f| f == "on_reference_source"), "{c}");
    }
    assert_eq!(v["sensitivity"]["valid"], true);
    // A healthy independent control keeps its calibration: nothing is flagged unverified
    assert!(!has_warning(&v, "calibration_unverified"));
    assert!(!has_warning(&v, "noise_suppressed_possible_correlation"));
    assert_eq!(v["residuals"]["calibrated"], true);
    assert_eq!(v["sensitivity"]["calibration_verified"], true);
    for c in candidates(&v, "candidates").iter().chain(candidates(&v, "negative_candidates").iter()) {
        assert!(!c["flags"].as_array().unwrap().iter().any(|f| f == "scale_unverified"), "{c}");
    }
}

fn flagged(c: &Value, f: &str) -> bool {
    c["flags"].as_array().unwrap().iter().any(|x| x == f)
}

/// Sparse sky: two independent exposures with only a few stars in common, a bright source added to the science one.
fn sparse_pair(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let mut sci = Look::science();
    sci.added = vec![(8.0, -9.0, 6000.0)];
    pair_in(name, Sky::with_stars(5, 16), sci, Look::reference())
}

#[test]
fn few_stars_with_trust_wcs_do_not_give_calibrated_fluxes_significances_or_sensitivity() {
    let (d, s, r) = sparse_pair("sparse");
    // Without --trust-wcs the pair is refused, as before
    let (code, v) = json(&[p(&s), p(&r), "--min-stars", "30"]);
    assert_eq!(code, 4);
    assert_eq!(v["status"], "rejected");
    // With it, it is used and says what it cannot vouch for
    let out = d.join("out");
    let (code, v) = json(&[p(&s), p(&r), "--trust-wcs", "--min-stars", "30", "--output", p(&out)]);
    assert_eq!(code, 2, "{v}");
    assert!(has_warning(&v, "alignment_not_verified"));
    assert!(has_warning(&v, "calibration_unverified"));
    assert_eq!(v["residuals"]["calibrated"], false);
    assert_eq!(v["sensitivity"]["valid"], false);
    assert_eq!(v["sensitivity"]["calibration_verified"], false);
    assert_eq!(v["sensitivity"]["depth_verified"], false);
    assert_ne!(v["adequacy"]["level"], "good");
    let mut all = candidates(&v, "candidates");
    all.extend(candidates(&v, "negative_candidates"));
    assert!(!all.is_empty());
    for c in &all {
        assert!(flagged(c, "scale_unverified"), "{c}");
    }
    // Text, CSV and HTML say it too
    let text = String::from_utf8(run(&[p(&s), p(&r), "--trust-wcs", "--min-stars", "30"]).stdout).unwrap();
    assert!(text.contains("CALIBRATION NOT VERIFIED") && text.contains("scale_unverified"), "{text}");
    let csv = std::fs::read_to_string(out.join("residuals.csv")).unwrap();
    assert!(csv.lines().skip(1).all(|l| l.contains("scale_unverified")), "{csv}");
    let html = std::fs::read_to_string(out.join("report.html")).unwrap();
    assert!(html.contains("calibration_unverified") && html.contains("scale_unverified"));
}

#[test]
fn the_injection_of_a_pair_that_is_not_verified_says_it_is_not_a_validation() {
    let (_, s, r) = sparse_pair("sparse-inject");
    let (_, v) = json(&[p(&s), p(&r), "--trust-wcs", "--min-stars", "30", "--inject", "100,60,3000"]);
    assert_eq!(v["injection"]["calibration_verified"], false, "{}", v["injection"]);
    assert!(v["injection"]["calibration_note"].as_str().unwrap().contains("not a validation"));
    for c in candidates(&v, "candidates") {
        assert!(flagged(&c, "scale_unverified"), "{c}");
    }
    let text =
        String::from_utf8(run(&[p(&s), p(&r), "--trust-wcs", "--min-stars", "30", "--inject", "100,60,3000"]).stdout)
            .unwrap();
    assert!(text.contains("calibration NOT verified"), "{text}");
}

#[test]
fn images_that_share_part_of_their_noise_are_not_told_to_be_independent() {
    // The two images have one noise in common and a smaller one of their own
    // same PSF, scale and pointing, so that the shared noise is shared after the matching too
    let mut sci = Look::science();
    let mut refr = Look::science();
    refr.seed = 77;
    sci.noise = 1.5;
    refr.noise = 1.5;
    sci.shared = (9, 4.0);
    refr.shared = (9, 4.0);
    let (_, s, r) = pair("shared", sci, refr);
    let (code, v) = json(&[p(&s), p(&r)]);
    let zsd = v["noise"]["significance_scatter"].as_f64().unwrap();
    assert!((0.25..0.6).contains(&zsd), "scatter {zsd}");
    assert_eq!(code, 2);
    assert!(has_warning(&v, "noise_suppressed_possible_correlation"));
    assert!(!has_warning(&v, "same_exposure_suspected"), "not a copy");
    assert_eq!(v["sensitivity"]["valid"], false);
    assert_eq!(v["sensitivity"]["depth_verified"], false);
    assert_eq!(v["sensitivity"]["noise_suppressed_possible_correlation"], true);
    let text = String::from_utf8(run(&[p(&s), p(&r)]).stdout).unwrap();
    assert!(text.contains("NOISE CLEARLY SUPPRESSED") && text.contains("not verified"), "{text}");
}

#[test]
fn a_bright_transient_over_a_galaxy_is_measured_listed_with_its_host_and_not_removed() {
    let mut sci = Look::science();
    sci.added = vec![(-3.0, 1.0, 9000.0)]; // 3 arcsec east and 3 north of the galaxy centre, flux in science counts
    let truth = science_pixel(&sci, -3.0, 1.0);
    let (d, s, r) = pair("galaxy", sci, Look::reference());
    // the catalogue holds the galaxy: RA and Dec of its centre
    let (ra, dec) = (CRVAL.0 + (-6.0) / 3600.0 / CRVAL.1.to_radians().cos(), CRVAL.1 + 4.0 / 3600.0);
    let cat = d.join("catalogue.csv");
    std::fs::write(&cat, format!("name,ra,dec,kind,diameter_arcmin\nSimulated host,{ra:.7},{dec:.7},galaxy,0.3\n"))
        .unwrap();
    let (_, with) = json(&[p(&s), p(&r), "--catalogue", p(&cat)]);
    let (_, without) = json(&[p(&s), p(&r)]);
    let found = candidates(&with, "candidates");
    let one = found
        .iter()
        .find(|c| (c["x"].as_f64().unwrap() - truth.0).hypot(c["y"].as_f64().unwrap() - truth.1) < 1.0)
        .expect("the transient");
    let flux = one["flux"].as_f64().unwrap();
    let err = one["flux_error"].as_f64().unwrap();
    assert!((flux - 9000.0).abs() < 4.0 * err.max(90.0), "flux {flux} +- {err}");
    assert!(one["significance"].as_f64().unwrap() > 20.0);
    assert!(one["flags"].as_array().unwrap().iter().any(|f| f == "on_reference_source"), "{one}");
    assert_eq!(one["catalogue"]["status"], "associated");
    // the association did not remove it: the same residual is there without the catalogue
    assert_eq!(found.len(), candidates(&without, "candidates").len());
    assert!(
        candidates(&without, "candidates")
            .iter()
            .any(|c| (c["x"].as_f64().unwrap() - truth.0).hypot(c["y"].as_f64().unwrap() - truth.1) < 1.0)
    );
}

#[test]
fn the_sign_of_the_difference_is_science_minus_reference() {
    // a source only in the science image is positive; one only in the reference is negative
    let mut sci = Look::science();
    sci.added = vec![(10.0, 10.0, 7000.0)];
    let mut refr = Look::reference();
    refr.added = vec![(-12.0, -9.0, 3000.0)];
    let (_, s, r) = pair("sign", sci, refr);
    let (_, v) = json(&[p(&s), p(&r)]);
    let pos = candidates(&v, "candidates");
    let neg = candidates(&v, "negative_candidates");
    assert!(pos.iter().any(|c| c["flux"].as_f64().unwrap() > 0.0));
    assert!(!neg.is_empty(), "a source that is only in the reference is a negative residual");
    assert!(neg.iter().all(|c| c["flux"].as_f64().unwrap() < 0.0));
}

#[test]
fn a_wcs_that_is_wrong_is_corrected_from_the_stars() {
    let mut sci = Look::science();
    sci.added = vec![(8.0, -8.0, 6000.0)];
    sci.wcs_error = (2.2, -1.5);
    let truth = science_pixel(&Look::science(), 8.0, -8.0);
    let (_, s, r) = pair("wcs", sci, Look::reference());
    let (code, v) = json(&[p(&s), p(&r)]);
    assert!(code == 0 || code == 2, "exit {code}");
    assert!(v["registration"]["status"] == "ok", "{}", v["registration"]);
    assert!(v["registration"]["wcs_offset_arcsec"].as_f64().unwrap() > 0.5, "the offset of the header is measured");
    let found = candidates(&v, "candidates");
    // the transient is where the pixels have it (the header is 2.2 and 1.5 pixels off, and the stars say so)
    let clean: Vec<_> =
        found.iter().filter(|c| !c["flags"].as_array().unwrap().iter().any(|f| f == "on_reference_source")).collect();
    assert_eq!(clean.len(), 1, "{found:?}");
    let (x, y) = (clean[0]["x"].as_f64().unwrap(), clean[0]["y"].as_f64().unwrap());
    assert!((x - truth.0).hypot(y - truth.1) < 0.5, "found at {x},{y}, truth {truth:?}");
}

#[test]
fn different_bands_are_refused_unless_allowed_and_a_declaration_is_never_silent() {
    let mut refr = Look::reference();
    refr.filter = "g";
    let (_, s, r) = pair("bands", Look::science(), refr);
    let (code, v) = json(&[p(&s), p(&r)]);
    assert_eq!(code, 4);
    assert_eq!(v["band"]["status"], "incompatible");
    let (code, v) = json(&[p(&s), p(&r), "--allow-different-bands"]);
    assert_eq!(code, 2);
    assert!(has_warning(&v, "bands_differ_allowed"));
    let (code, v) = json(&[p(&s), p(&r), "--same-band"]);
    assert_eq!(code, 2);
    assert_eq!(v["band"]["status"], "declared_against_headers");
    assert!(has_warning(&v, "band_declared_against_headers"));
}

#[test]
fn a_border_without_data_leaves_no_spurious_residual() {
    let mut sci = Look::science();
    sci.nan_strip = 12;
    let (_, s, r) = pair("edge", sci, Look::reference());
    let (_, v) = json(&[p(&s), p(&r)]);
    for c in candidates(&v, "candidates").iter().chain(candidates(&v, "negative_candidates").iter()) {
        let (x, y) = (c["x"].as_f64().unwrap(), c["y"].as_f64().unwrap());
        assert!(x > 12.0 && y > 12.0, "a residual at the empty border: {c}");
    }
    assert!(v["difference"]["valid_fraction"].as_f64().unwrap() < 0.9);
}

#[test]
fn a_reference_that_covers_part_of_the_image_says_how_much() {
    let mut refr = Look::reference();
    refr.shift = (20.0, 0.0);
    let (_, s, r) = pair("partial", Look::science(), refr);
    let (code, v) = json(&[p(&s), p(&r)]);
    assert_eq!(code, 2);
    assert!(has_warning(&v, "partial_overlap"));
    let f = v["overlap_fraction"].as_f64().unwrap();
    assert!((0.8..0.95).contains(&f), "{f}");
}

#[test]
fn a_reference_of_another_place_is_rejected_and_says_why() {
    let dir = scratch("elsewhere");
    render(&dir.join("science.fits"), &Sky::new(5), &Look::science());
    render(&dir.join("reference.fits"), &Sky::new(99), &Look::reference());
    let (code, v) = json(&[p(&dir.join("science.fits")), p(&dir.join("reference.fits"))]);
    assert_eq!(code, 4);
    assert_eq!(v["status"], "rejected");
}

#[test]
fn injections_are_counted_with_their_right_number_and_are_reproducible() {
    let (_, s, r) = pair("inject", Look::science(), Look::reference());
    let (code, one) = json(&[p(&s), p(&r), "--inject", "30,130,4000"]);
    assert_eq!(code, 2, "a simulated run is not clean");
    assert!(has_warning(&one, "simulated_injection"));
    let w = one["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "simulated_injection").unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(w.starts_with("1 fake source "), "{w}");
    assert_eq!(one["injection"]["injected"], 1);
    assert_eq!(one["injection"]["found"], 1);
    let text = String::from_utf8_lossy(&run(&[p(&s), p(&r), "--inject", "30,130,4000"]).stdout).to_string();
    assert!(text.contains("1 source injected"), "{text}");
    let (_, a) = json(&[p(&s), p(&r), "--inject-random", "8", "--seed", "3", "--inject-snr", "8,40", "--threads", "1"]);
    let (_, b) = json(&[p(&s), p(&r), "--inject-random", "8", "--seed", "3", "--inject-snr", "8,40", "--threads", "4"]);
    assert_eq!(a["injection"]["sources"], b["injection"]["sources"], "same seed, same result, whatever the threads");
    assert!(a["injection"]["found"].as_u64().unwrap() >= 7, "{}", a["injection"]);
    // the star left over by the matching (flagged) may make a second residual; nothing else is allowed
    assert!(a["injection"]["spurious_residuals_not_injected_and_not_in_baseline"].as_u64().unwrap() <= 1);
}

#[test]
fn the_quoted_error_is_the_size_of_the_real_error() {
    // Ten injected stars of known flux on ten noise realisations: the pull (found - true) / quoted error has a scatter near 1.
    let mut pulls = vec![];
    for k in 0..8u64 {
        let mut sci = Look::science();
        sci.seed = 40 + k;
        let mut refr = Look::reference();
        refr.seed = 60 + k;
        let (_, s, r) = pair(&format!("pull{k}"), sci, refr);
        let (_, v) = json(&[p(&s), p(&r), "--inject", "40,40,3000", "--inject", "120,120,3000"]);
        for c in v["injection"]["sources"].as_array().unwrap() {
            if let (Some(f), Some(e)) = (c["recovered_flux"].as_f64(), c["recovered_error"].as_f64()) {
                pulls.push((f - 3000.0) / e);
            }
        }
    }
    assert!(pulls.len() >= 12, "{}", pulls.len());
    let rms = (pulls.iter().map(|x| x * x).sum::<f64>() / pulls.len() as f64).sqrt();
    assert!((0.5..1.8).contains(&rms), "rms of the pulls {rms}: {pulls:?}");
}

#[test]
fn outputs_never_replace_an_input_and_never_replace_files_without_overwrite() {
    let (d, s, r) = pair("protect", Look::science(), Look::reference());
    let before = std::fs::read(&s).unwrap();
    let o = run(&[p(&s), p(&r), "--report", p(&s)]);
    assert_ne!(o.status.code(), Some(0));
    assert_eq!(std::fs::read(&s).unwrap(), before, "the input is intact");
    // a link to the input is the input
    let link = d.join("link.json");
    alias(&s, &link);
    let o = run(&[p(&s), p(&r), "--report", p(&link), "--overwrite"]);
    assert_ne!(o.status.code(), Some(0));
    assert_eq!(std::fs::read(&s).unwrap(), before);
    let out = d.join("out");
    assert!(run(&[p(&s), p(&r), "--output", p(&out)]).status.code().is_some_and(|c| c == 0 || c == 2));
    let again = run(&[p(&s), p(&r), "--output", p(&out)]);
    assert_eq!(again.status.code(), Some(1), "{}", String::from_utf8_lossy(&again.stderr));
    assert!(run(&[p(&s), p(&r), "--output", p(&out), "--overwrite"]).status.code().is_some_and(|c| c == 0 || c == 2));
    // the output folder is not the folder of the inputs by accident: the inputs are unchanged
    assert_eq!(std::fs::read(&s).unwrap(), before);
}

#[test]
fn stamps_come_with_a_manifest_that_does_not_pass_for_a_ztf_alert() {
    let mut sci = Look::science();
    sci.added = vec![(8.0, 8.0, 8000.0)];
    let (d, s, r) = pair("stamps", sci, Look::reference());
    let out = d.join("out");
    let o = run(&[p(&s), p(&r), "--output", p(&out), "--stamps", "63"]);
    assert!(o.status.code().is_some_and(|c| c == 0 || c == 2), "{}", String::from_utf8_lossy(&o.stderr));
    let m: Value = serde_json::from_slice(&std::fs::read(out.join("stamps/manifest.json")).unwrap()).unwrap();
    assert_eq!(m["schema"], "astrocrab.compare.stamps");
    assert_eq!(m["calibration_verified"], true);
    assert_eq!(m["mask_reject_bits"], 191);
    assert_eq!(m["identifier"], serde_json::json!(["sign", "residual"]));
    assert!(m["extensions"][0]["what"].as_str().unwrap().contains("finite"));
    assert_eq!(m["size_pixels"], 63);
    let statement = m["statement"].as_str().unwrap();
    assert!(statement.contains("not ZTF alert packages"), "{statement}");
    let all = m.to_string().to_lowercase();
    assert!(!all.contains("real/bogus score\": "), "no score");
    let files = m["files"].as_array().unwrap();
    assert!(!files.is_empty());
    let f = out.join("stamps").join(files[0]["file"].as_str().unwrap());
    let origin = &files[0]["stamp_first_pixel_in_science_image_fits"];
    let (dx, dy) = (origin[0].as_f64().unwrap() - 1., origin[1].as_f64().unwrap() - 1.);
    let source = crabfits::open(&s).unwrap().sky(0).unwrap();
    for (product, x0, y0) in [(&f, dx, dy), (&out.join("difference.fits"), 0., 0.)] {
        let file = crabfits::open(product).unwrap();
        for i in 0..file.parts().len() {
            assert!(file.parts()[i].header.is_true("CALVER"));
            let sky = crabfits::Sky::new(&file.parts()[i].header).unwrap();
            for (x, y) in [(1., 1.), (32., 32.), (50., 61.)] {
                let (a, b) = source.to_sky(x + x0, y + y0);
                let (c, d) = sky.to_sky(x, y);
                assert!((a - c).hypot(b - d) < 1e-9, "{product:?}, part {i}, pixel {x},{y}");
            }
        }
    }
    let bytes = std::fs::read(&f).unwrap();
    let header = String::from_utf8_lossy(&bytes[..2880]).to_string();
    assert!(header.contains("SIMPLE"));
    // every extension is 63 x 63
    let all = String::from_utf8_lossy(&bytes).to_string();
    assert!(all.matches("NAXIS1  =").count() >= 7);
    assert!(all.contains("EXTNAME") && all.contains("MASK"));
    for e in m["extensions"].as_array().unwrap() {
        assert!(e["unit"].is_string() && e["what"].is_string());
    }
    assert!(m["scale_and_psf"]["flux_ratio_science_over_reference"].is_number());
    assert!(m["provenance"].is_object());
    // a size that is not allowed is refused
    let bad = run(&[p(&s), p(&r), "--output", p(&d.join("o2")), "--stamps", "64"]);
    assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("odd number"));
}

#[test]
fn the_json_has_its_schema_and_every_exit_code_matches_the_status() {
    let (_, s, r) = pair("schema", Look::science(), Look::reference());
    let (code, v) = json(&[p(&s), p(&r)]);
    assert_eq!(v["schema"], "astrocrab.compare");
    assert_eq!(v["version"], 1);
    assert_eq!(v["exit_code"], code);
    assert!(v["limits"].as_array().unwrap().len() >= 5);
    assert!(v["residuals"]["negative_control"].is_object());
    assert!(!v["sign"].as_str().unwrap().is_empty());
}

#[test]
fn spatial_trial_uses_validation_stars_and_retains_a_global_fallback() {
    let (a, b) = (Look::science(), Look::reference());
    let (_, s, r) = pair("spatial-sparse", a, b);
    let (_, v) = json(&[p(&s), p(&r), "--spatial-psf"]);
    assert_eq!(v["psf"]["spatial"]["selected"], "global", "{}", v["psf"]);
    assert!(has_warning(&v, "spatial_psf_fallback"));
    let mut sky = Sky::with_stars(5, 0);
    sky.galaxy.2 = 0.;
    let mut rng = Rng(38);
    for j in -5..=5 {
        for i in -5..=5 {
            sky.stars.push((
                i as f64 * 6.4 + rng.between(-0.45, 0.45),
                j as f64 * 6.4 + rng.between(-0.45, 0.45),
                rng.between(7000., 28000.),
            ));
        }
    }
    let mut a = Look::science();
    a.width_gradient = 0.48;
    a.fwhm = 3.65;
    let (_, s, r) = pair_in("spatial-dense", sky, a, Look::reference());
    let (_, v) = json(&[p(&s), p(&r), "--spatial-psf"]);
    assert_eq!(v["psf"]["spatial"]["reason"], "large_validation_residuals", "{}", v["psf"]);
    assert_eq!(v["residuals"]["calibrated"], false);
    assert_eq!(v["sensitivity"]["valid"], false);
    assert!(candidates(&v, "candidates").is_empty() && candidates(&v, "negative_candidates").is_empty());
    let mut sky = Sky::with_stars(8, 0);
    sky.galaxy.2 = 0.;
    let mut rng = Rng(42);
    for j in -5..=5 {
        for i in -5..=5 {
            sky.stars.push((
                i as f64 * 15.0 + rng.between(-1.5, 1.5),
                j as f64 * 15.0 + rng.between(-1.5, 1.5),
                rng.between(7000., 28000.),
            ));
        }
    }
    let dir = scratch("spatial-isolated");
    let (s, r) = (dir.join("s.fits"), dir.join("r.fits"));
    let mut a = Look::science();
    a.width_gradient = 0.4;
    a.fwhm = 3.65;
    render_at_size(&s, &sky, &a, 360);
    render_at_size(&r, &sky, &Look::reference(), 360);
    let (_, v) = json(&[p(&s), p(&r), "--spatial-psf"]);
    let trial = &v["psf"]["spatial"];
    assert_eq!(trial["selected"], "bilinear_quadrants", "{} {}", v["psf"], v["warnings"]);
    assert!(trial["validation_stars"].as_u64().unwrap() >= 6);
    assert!(trial["local_median"].as_f64().unwrap() < 0.9 * trial["global_median"].as_f64().unwrap());
    assert!(v["psf"]["systematic_error_stars"].as_u64().unwrap() >= 3);
    assert!(candidates(&v, "candidates").is_empty() && candidates(&v, "negative_candidates").is_empty());
    assert_eq!(v["sensitivity"]["valid"], false, "excess scatter remains despite improvement");
    let (_, v) = json(&[p(&s), p(&r)]);
    assert_eq!(v["psf"]["spatial"]["reason"], "not_requested");
}

#[test]
fn matching_is_stable_across_fractional_search_radii() {
    // At 11.88 px the first of nine tied, smoothed histogram bins was
    // nearly two pixels from a perfect match. The gate was only 1.5 px.
    let mut science = Look::science();
    science.fwhm = 2.85;
    let (_, s, r) = pair("search-bin", science, Look::reference());
    for radius in ["6", "5.94", "6.05", "5.475"] {
        let (code, v) = json(&[p(&s), p(&r), "--search", radius]);
        assert!(matches!(code, 0 | 2), "{radius}, {}", v["rejected"]);
        assert_eq!(v["registration"]["status"], "ok");
        assert!(v["registration"]["wcs_offset_arcsec"].as_f64().unwrap() < 0.1);
    }
}

#[test]
fn the_chosen_hdu_and_plane_drive_both_images_in_a_comparison() {
    // Primary HDU and plane 1 are deliberately unrelated to the requested image.
    // The local CDELT matrix must not be overwritten by the primary CD keys.
    fn wrap(path: &Path) {
        let old = std::fs::read(path).unwrap();
        let mut bytes = old.clone();
        let cd = bytes.windows(8).position(|k| k == b"CD1_1   ").unwrap();
        bytes[cd..cd + 80].copy_from_slice(card("CD1_1", "-0.007").as_bytes());
        let mut ext = String::new();
        for row in old[..2880].as_chunks::<80>().0 {
            let item = std::str::from_utf8(row).unwrap();
            let key = item[..8].trim();
            match key {
                "SIMPLE" => ext += &card("XTENSION", "'IMAGE   '"),
                "NAXIS" => ext += &card("NAXIS", "3"),
                "NAXIS2" => {
                    ext += item;
                    for (k, v) in [("NAXIS3", "2"), ("PCOUNT", "0"), ("GCOUNT", "1")] {
                        ext += &card(k, v);
                    }
                }
                "CD1_1" | "CD2_2" => ext += &card(if key == "CD1_1" { "CDELT1" } else { "CDELT2" }, item[10..].trim()),
                "CD1_2" | "CD2_1" => (),
                "END" => {
                    ext += item;
                    break;
                }
                _ => ext += item,
            }
        }
        let mut ext = ext.into_bytes();
        ext.resize(2880, b' ');
        bytes.extend(ext);
        bytes.resize(bytes.len() + SIZE * SIZE * 4, 0);
        bytes.extend(&old[2880..2880 + SIZE * SIZE * 4]);
        bytes.resize(bytes.len().next_multiple_of(2880), 0);
        std::fs::write(path, bytes).unwrap();
    }
    let (_, s, r) = pair("selected-slices", Look::science(), Look::reference());
    let (code, before) = json(&[p(&s), p(&r)]);
    assert!(matches!(code, 0 | 2));
    wrap(&s);
    wrap(&r);
    let (actual, after) = json(&[
        p(&s),
        p(&r),
        "--science-part",
        "1",
        "--reference-part",
        "1",
        "--science-plane",
        "2",
        "--reference-plane",
        "2",
    ]);
    assert_eq!(actual, code);
    for (a, b) in
        [(&before["science"], &after["science"]), (&before["reference"]["image"], &after["reference"]["image"])]
    {
        assert_eq!((b["part"].as_u64(), b["plane"].as_u64()), (Some(1), Some(2)));
        for field in ["sources_detected", "pixel_scale_arcsec", "sky_level", "star_fwhm_pixels"] {
            assert!(a[field].is_number());
            assert_eq!(a[field], b[field], "{field}");
        }
    }
    assert_eq!(before["residuals"], after["residuals"]);
    let doc = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(["doctor", p(&s), "--part", "1", "--plane", "2", "--json"])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!((v["part"].as_u64(), v["plane"].as_u64()), (Some(1), Some(2)));
    assert!(v["checks"].to_string().contains("Checking plane 2"));
    assert!(!run(&[p(&s), p(&r), "--science-part", "1", "--science-plane", "3"]).status.success());
}

#[test]
fn different_pixels_from_one_cube_cannot_establish_different_dates() {
    let (d, s, r) = pair("one-cube", Look::science(), Look::reference());
    let a = std::fs::read(&s).unwrap();
    let b = std::fs::read(&r).unwrap();
    let mut cube = a[..2880].to_vec();
    let axis = cube.windows(8).position(|k| k == b"NAXIS   ").unwrap();
    cube[axis..axis + 80].copy_from_slice(card("NAXIS", "3").as_bytes());
    cube.copy_within(axis + 240..2800, axis + 320);
    cube[axis + 240..axis + 320].copy_from_slice(card("NAXIS3", "2").as_bytes());
    for bytes in [&a, &b] {
        cube.extend_from_slice(&bytes[2880..2880 + 4 * SIZE * SIZE]);
    }
    cube.resize(cube.len().next_multiple_of(2880), 0);
    let path = d.join("cube.fits");
    std::fs::write(&path, &cube).unwrap();
    let (code, v) = json(&[p(&path), p(&path), "--reference-plane", "2"]);
    assert_eq!(code, 2, "{}", v["rejected"]);
    assert_eq!(v["reference"]["source"]["identical_to_science"], false);
    assert_eq!(v["reference"]["source"]["same_container"], true);
    assert!(has_warning(&v, "same_exposure_suspected"));
    assert_eq!(v["sensitivity"]["valid"], false);
    assert_eq!(std::fs::read(path).unwrap(), cube);
}
