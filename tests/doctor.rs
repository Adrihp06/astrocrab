#![allow(clippy::too_many_arguments)]
//! `astrocrab doctor` on synthetic fields whose truth is known: a healthy frame and damaged copies of it (shifted WCS,
//! wrong scale, no date, saturation, a field with too few stars...). The sky positions of the stars come from a WCS of
//! our own, written here and not taken from the program under test; the reference catalogue is made from them, so it is
//! independent of the WCS in the header. Nothing here asks the network.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("doctor-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .arg("doctor")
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
        panic!("{args:?}: {e}: {} {}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr))
    });
    (code, v)
}

fn check<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("no check {id}"))
}

fn status(v: &Value, id: &str) -> String {
    check(v, id)["status"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------------------------------------------------------------
// A WCS of our own

#[derive(Clone, Copy)]
struct Wcs {
    crval: (f64, f64),
    crpix: (f64, f64),
    cd: [[f64; 2]; 2],
}

impl Wcs {
    fn new(size: usize, arcsec: f64, turn: f64, crval: (f64, f64)) -> Self {
        let (s, c) = turn.to_radians().sin_cos();
        let k = arcsec / 3600.0;
        let cd = [[-c * k, -s * k], [-s * k, c * k]];
        Self { crval, crpix: (size as f64 / 2.0 + 0.5, size as f64 / 2.0 + 0.5), cd }
    }

    fn to_sky(self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = (x - self.crpix.0, y - self.crpix.1);
        let xi = (self.cd[0][0] * dx + self.cd[0][1] * dy).to_radians();
        let eta = (self.cd[1][0] * dx + self.cd[1][1] * dy).to_radians();
        let (a0, d0) = (self.crval.0.to_radians(), self.crval.1.to_radians());
        let rho = xi.hypot(eta);
        let c = rho.atan();
        let (sc, cc) = c.sin_cos();
        let dec = (cc * d0.sin() + if rho > 0.0 { eta * sc * d0.cos() / rho } else { 0.0 }).asin();
        let ra = a0 + (xi * sc).atan2(rho * d0.cos() * cc - eta * d0.sin() * sc);
        (ra.to_degrees().rem_euclid(360.0), dec.to_degrees())
    }

    fn cards(self) -> Vec<String> {
        let c = |k: &str, v: String| format!("{k:<8}= {v:>20}");
        vec![
            c("CTYPE1", "'RA---TAN'".into()),
            c("CTYPE2", "'DEC--TAN'".into()),
            c("CRVAL1", format!("{}", self.crval.0)),
            c("CRVAL2", format!("{}", self.crval.1)),
            c("CRPIX1", format!("{}", self.crpix.0)),
            c("CRPIX2", format!("{}", self.crpix.1)),
            c("CD1_1", format!("{:e}", self.cd[0][0])),
            c("CD1_2", format!("{:e}", self.cd[0][1])),
            c("CD2_1", format!("{:e}", self.cd[1][0])),
            c("CD2_2", format!("{:e}", self.cd[1][1])),
        ]
    }
}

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
}

#[derive(Clone, Copy)]
struct Star {
    x: f64,
    y: f64,
    amp: f64,
}

/// `n` stars apart from each other, with amplitudes from 150 to 4000 times the noise
fn stars(size: usize, n: usize, seed: u64) -> Vec<Star> {
    let mut rng = Rng(seed);
    let mut out: Vec<Star> = vec![];
    while out.len() < n {
        let (x, y) = (25.0 + rng.next() * (size as f64 - 50.0), 25.0 + rng.next() * (size as f64 - 50.0));
        if out.iter().any(|s| (s.x - x).hypot(s.y - y) < 20.0) {
            continue;
        }
        out.push(Star { x, y, amp: 150.0 * (4000.0f64 / 150.0).powf(rng.next()) });
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Pixels {
    /// 32-bit floats around 100
    Float,
    /// Unsigned 16 bits: counts around 1000 and noise 20, as a camera writes them; the top is 65535
    Unsigned16,
}

/// A FITS file with noise, the stars, the cards, and `holes` (x0, y0, x1, y1 in FITS pixels) of NaN (floats only)
fn fits(
    dir: &Path,
    name: &str,
    size: usize,
    stars: &[Star],
    cards: &[String],
    pixels: Pixels,
    holes: &[(usize, usize, usize, usize)],
    seed: u64,
) -> String {
    let mut rng = Rng(seed);
    let (level, noise, gain) = if pixels == Pixels::Float { (100.0, 1.0, 1.0) } else { (1000.0, 20.0, 20.0) };
    let mut image = vec![0f64; size * size];
    for v in image.iter_mut() {
        *v = level + noise * rng.normal();
    }
    for s in stars {
        let reach = 11;
        for y in (s.y as i64 - reach).max(1)..=(s.y as i64 + reach).min(size as i64) {
            for x in (s.x as i64 - reach).max(1)..=(s.x as i64 + reach).min(size as i64) {
                let r2 = (x as f64 - s.x).powi(2) + (y as f64 - s.y).powi(2);
                image[(y as usize - 1) * size + x as usize - 1] += gain * s.amp * (-r2 / (2.0 * 1.7 * 1.7)).exp();
            }
        }
    }
    let mut header: Vec<String> = vec!["SIMPLE  =                    T".into()];
    header.push(format!("BITPIX  = {:>20}", if pixels == Pixels::Float { -32 } else { 16 }));
    header.push("NAXIS   =                    2".into());
    header.push(format!("NAXIS1  = {size:>20}"));
    header.push(format!("NAXIS2  = {size:>20}"));
    if pixels == Pixels::Unsigned16 {
        header.push("BZERO   =                32768".into());
        header.push("BSCALE  =                    1".into());
    }
    header.extend(cards.iter().cloned());
    header.push("END".into());
    let mut bytes = vec![];
    for card in &header {
        bytes.extend(format!("{card:<80}").bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(b' ');
    }
    for (i, v) in image.iter().enumerate() {
        let (x, y) = (i % size + 1, i / size + 1);
        let hole = holes.iter().any(|h| x >= h.0 && x <= h.2 && y >= h.1 && y <= h.3);
        match pixels {
            Pixels::Float => bytes.extend((if hole { f32::NAN } else { *v as f32 }).to_be_bytes()),
            Pixels::Unsigned16 => {
                // Stored as the signed value minus BZERO
                let raw = v.round().clamp(0.0, 65535.0) as i64 - 32768;
                bytes.extend((raw as i16).to_be_bytes());
            }
        }
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(0);
    }
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.display().to_string()
}

/// A catalogue CSV at the true positions of the stars, plus what a real catalogue also holds and should be ignored or
/// harmless: fainter stars that the image does not show, and galaxies.
fn catalogue(
    dir: &Path,
    name: &str,
    truth: Wcs,
    size: usize,
    seen: &[Star],
    extra: usize,
    galaxies: usize,
    seed: u64,
) -> String {
    let mut rng = Rng(seed);
    let mut text = String::from("name,ra,dec,kind,mag\n");
    for (i, s) in seen.iter().enumerate() {
        let (ra, dec) = truth.to_sky(s.x, s.y);
        text += &format!("S{i},{ra:.9},{dec:.9},star,{:.2}\n", 22.0 - 2.5 * s.amp.log10());
    }
    for i in 0..extra {
        let (ra, dec) = truth.to_sky(1.0 + rng.next() * size as f64, 1.0 + rng.next() * size as f64);
        text += &format!("F{i},{ra:.9},{dec:.9},star,{:.2}\n", 21.5 + rng.next());
    }
    for i in 0..galaxies {
        let (ra, dec) = truth.to_sky(1.0 + rng.next() * size as f64, 1.0 + rng.next() * size as f64);
        text += &format!("G{i},{ra:.9},{dec:.9},galaxy,{:.2}\n", 17.0 + rng.next());
    }
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.display().to_string()
}

/// The same catalogue as it is in real life: positions that are off by `sigma` pixels, and a share of stars that moved
/// or are blends, 3 to 6 pixels away
fn rough_catalogue(dir: &Path, name: &str, truth: Wcs, seen: &[Star], sigma: f64, outliers: f64, seed: u64) -> String {
    let mut rng = Rng(seed);
    let mut text = String::from("name,ra,dec,kind,mag\n");
    for (i, s) in seen.iter().enumerate() {
        let (mut x, mut y) = (s.x + sigma * rng.normal(), s.y + sigma * rng.normal());
        if rng.next() < outliers {
            let (r, a) = (3.0 + 3.0 * rng.next(), std::f64::consts::TAU * rng.next());
            (x, y) = (x + r * a.cos(), y + r * a.sin());
        }
        let (ra, dec) = truth.to_sky(x, y);
        text += &format!("S{i},{ra:.9},{dec:.9},star,{:.2}\n", 22.0 - 2.5 * s.amp.log10());
    }
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.display().to_string()
}

fn sha(path: &str) -> Vec<u8> {
    let b = std::fs::read(path).unwrap();
    b.iter().fold(vec![0u8; 8], |mut h, x| {
        for (i, v) in h.iter_mut().enumerate() {
            *v = v.wrapping_mul(31).wrapping_add(*x).rotate_left(i as u32 + 1);
        }
        h
    })
}

const SIZE: usize = 512;

/// Cards of a normal acquisition: a date, the exposure, the optics that give 1.0 arcsecond per pixel and the level of saturation.
fn camera() -> Vec<String> {
    let c = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    vec![
        c("DATE-OBS", "'2024-05-06T01:02:03.000'"),
        c("EXPTIME", "60"),
        c("XPIXSZ", "4.84813681"),
        c("YPIXSZ", "4.84813681"),
        c("FOCALLEN", "1000"),
        c("XBINNING", "1"),
        c("YBINNING", "1"),
        c("SATURATE", "60000"),
    ]
}

fn truth() -> Wcs {
    Wcs::new(SIZE, 1.0, 20.0, (150.0, 2.0))
}

/// The truth, a header made from it plus the camera, with a shift of the reference pixel
fn healthy(dir: &Path, name: &str, shift: (f64, f64)) -> (String, String, Vec<Star>) {
    let mut w = truth();
    let s = stars(SIZE, 120, 11);
    let cat = catalogue(dir, &format!("{name}.csv"), w, SIZE, &s, 60, 25, 5);
    w.crpix.0 += shift.0;
    w.crpix.1 += shift.1;
    let mut cards = w.cards();
    cards.extend(camera());
    (fits(dir, &format!("{name}.fits"), SIZE, &s, &cards, Pixels::Float, &[], 3), cat, s)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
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
fn a_healthy_frame_passes_every_check_and_is_not_changed() {
    let dir = scratch("healthy");
    let (image, cat, stars) = healthy(&dir, "h", (0.0, 0.0));
    let before = sha(&image);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(sha(&image), before, "doctor must not change the image");
    assert_eq!(code, 0, "{v:#}");
    assert_eq!(v["schema"], "astrocrab.doctor");
    assert_eq!(v["version"], 1);
    for id in ["fits", "date", "wcs", "scale", "stars", "saturation", "nodata", "astrometry"] {
        assert_eq!(status(&v, id), "ok", "{id}: {:#}", check(&v, id));
    }
    let a = &check(&v, "astrometry")["measurements"];
    // Independent evidence: how many of the stars we drew were associated, and how well
    assert!(num(&a["associations"]) >= 0.9 * stars.len() as f64, "{}", a["associations"]);
    assert!(num(&a["model"]["largest_displacement_pixels"]) < 0.2, "{}", a["model"]);
    assert!(num(&a["residual_after_fit"]["rms_pixels"]) < 0.3, "{}", a["residual_after_fit"]);
    assert_eq!(a["cross_validation"]["pairs"], a["associations"]);
    assert!(num(&a["cross_validation"]["rms_pixels"]) < 0.3);
    // Every association is listed with its residual, and the list gives back the medians that are reported
    let pairs = a["pairs"].as_array().unwrap();
    assert_eq!(pairs.len() as f64, a["associations"].as_f64().unwrap().min(1000.0));
    let mut east: Vec<f64> = pairs.iter().map(|p| num(&p["east_arcsec"])).collect();
    east.sort_by(f64::total_cmp);
    let median = if east.len() % 2 == 1 {
        east[east.len() / 2]
    } else {
        (east[east.len() / 2 - 1] + east[east.len() / 2]) / 2.0
    };
    assert!((median - num(&a["offsets_wcs_minus_reference"]["east_arcsec"]["median"])).abs() < 1e-9);
    let catalogue = std::fs::read_to_string(&cat).unwrap();
    for p in pairs {
        assert!(
            num(&p["residual_pixels"]) < 1.0 && catalogue.contains(&format!("{:.9}", num(&p["reference_ra"]))),
            "{p}"
        );
    }
    // The scale says it is confirmed by the optics and the stars
    assert!(check(&v, "scale")["summary"].as_str().unwrap().contains("agree"));
    // The text report says the same and has the same code
    let r = run(&[&image, "--catalogue", &cat]);
    assert_eq!(r.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&r.stdout).contains("Result: healthy"));
}

#[test]
fn a_shifted_wcs_is_found_and_the_shift_is_recovered_within_a_pixel() {
    let dir = scratch("shift");
    for (n, shift) in [(0.8, -0.6), (3.0, -2.0), (-12.0, 7.5), (40.0, 33.0)].into_iter().enumerate() {
        let (image, cat, _) = healthy(&dir, &format!("s{n}"), shift);
        let (code, v) = json(&[&image, "--catalogue", &cat]);
        let a = check(&v, "astrometry");
        let m = &a["measurements"]["model"]["shift_of_centre_pixels"];
        // The stars were drawn where the true WCS says; the header is shifted by `shift`
        let (dx, dy) = (num(&m[0]) - shift.0, num(&m[1]) - shift.1);
        assert!(dx.hypot(dy) < 0.25, "shift {shift:?}: recovered {m}, off by {dx:.3} {dy:.3}");
        assert!(dx.hypot(dy) < 1.0);
        let big = shift.0.hypot(shift.1) > 1.0;
        assert_eq!(a["status"], if big { "fail" } else { "warning" }, "{shift:?}: {a:#}");
        assert_eq!(code, if big { 4 } else { 2 }, "{shift:?}");
        // Everything else about the file is as healthy as before
        for id in ["fits", "date", "wcs", "stars", "saturation", "nodata"] {
            assert_eq!(status(&v, id), "ok", "{id}");
        }
        // And the remedy that the data suggest, applied to a copy, gives a healthy frame
        let remedy = a["remedies"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r.as_str())
            .find(|r| r.contains("CRPIX1"))
            .unwrap_or_else(|| panic!("{a:#}"))
            .to_string();
        let value = |key: &str| -> f64 {
            remedy.split(&format!("{key} = ")).nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()
        };
        let (c1, c2) = (value("CRPIX1"), value("CRPIX2"));
        assert!((c1 - truth().crpix.0).abs() < 0.25 && (c2 - truth().crpix.1).abs() < 0.25, "{remedy}");
        let mut w = truth();
        (w.crpix.0, w.crpix.1) = (c1, c2);
        let mut cards = w.cards();
        cards.extend(camera());
        let copy = fits(&dir, &format!("fixed{n}.fits"), SIZE, &stars(SIZE, 120, 11), &cards, Pixels::Float, &[], 3);
        assert_eq!(
            json(&[&copy, "--catalogue", &cat]).0,
            0,
            "{shift:?}: the suggested CRPIX did not make the frame healthy"
        );
    }
}

#[test]
fn a_shift_in_crval_is_found_in_arcseconds_east_and_north() {
    let dir = scratch("crval");
    let mut w = truth();
    let s = stars(SIZE, 120, 11);
    let cat = catalogue(&dir, "c.csv", w, SIZE, &s, 60, 25, 5);
    // The header says the centre is 6 arcsec to the north and 4 to the east of where the stars have it (1 arcsec pixels)
    w.crval = (150.0 + 4.0 / 3600.0 / 2.0f64.to_radians().cos(), 2.0 + 6.0 / 3600.0);
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "c.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(code, 4);
    let o = &check(&v, "astrometry")["measurements"]["offsets_wcs_minus_reference"];
    // The WCS puts the stars where they are plus the shift of CRVAL: east +4, north +6 (the stars sit at the old centre)
    assert!((num(&o["east_arcsec"]["median"]) - 4.0).abs() < 0.2, "{o}");
    assert!((num(&o["north_arcsec"]["median"]) - 6.0).abs() < 0.2, "{o}");
    assert!(num(&o["east_arcsec"]["uncertainty"]) < 0.1);
}

#[test]
fn a_wrong_scale_is_found_by_the_stars_and_by_the_optics() {
    let dir = scratch("scale");
    let mut w = truth();
    let s = stars(SIZE, 120, 11);
    let cat = catalogue(&dir, "w.csv", w, SIZE, &s, 60, 25, 5);
    for k in [0.88f64, 1.15] {
        w.cd = truth().cd;
        for row in &mut w.cd {
            for x in row.iter_mut() {
                *x *= k;
            }
        }
        let mut cards = w.cards();
        cards.extend(camera());
        let image = fits(&dir, "w.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
        let (code, v) = json(&[&image, "--catalogue", &cat]);
        assert_eq!(code, 4, "{k}: {v:#}");
        let sc = check(&v, "scale");
        assert_eq!(sc["status"], "fail", "{k}");
        let text = sc["summary"].as_str().unwrap();
        // The optics (1.0 arcsec per pixel) disagree, and so do the stars, which say the true scale is 1/k of the WCS one
        assert!(text.contains("optics") && text.contains("catalogued stars say"), "{text}");
        let ratio = num(&sc["measurements"]["stars"]["true_over_wcs_scale"]);
        assert!((ratio - 1.0 / k).abs() < 0.01, "{k}: {ratio}");
        assert_eq!(status(&v, "astrometry"), "fail");
    }
}

#[test]
fn the_optics_are_only_used_when_they_are_reliable_and_the_binning_is_told_apart() {
    let dir = scratch("optics");
    let s = stars(SIZE, 120, 11);
    let w = Wcs::new(SIZE, 2.0, 20.0, (150.0, 2.0));
    let cat = catalogue(&dir, "o.csv", w, SIZE, &s, 60, 0, 5);
    let c = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    let run_with = |name: &str, extra: Vec<String>| {
        let mut cards = w.cards();
        cards.extend(extra);
        let image = fits(&dir, name, SIZE, &s, &cards, Pixels::Float, &[], 3);
        let (_, v) = json(&[&image, "--catalogue", &cat]);
        check(&v, "scale").clone()
    };
    // 4.84813681 um at 1000 mm is 1 arcsec; the WCS says 2: 2x2 binning
    let unbinned = run_with(
        "a.fits",
        vec![c("XPIXSZ", "4.84813681"), c("FOCALLEN", "1000"), c("XBINNING", "2"), c("YBINNING", "2")],
    );
    assert_eq!(unbinned["status"], "ok", "{unbinned:#}");
    let hidden = run_with("b.fits", vec![c("XPIXSZ", "4.84813681"), c("FOCALLEN", "1000")]);
    assert_eq!(hidden["status"], "warning", "{hidden:#}");
    assert!(hidden["summary"].as_str().unwrap().contains("binning"));
    let wrong = run_with("c.fits", vec![c("XPIXSZ", "4.84813681"), c("FOCALLEN", "2500"), c("XBINNING", "1")]);
    assert_eq!(wrong["status"], "fail", "{wrong:#}");
    // The stars side with the WCS, and the check says that the suspect is the header
    assert!(wrong["evidence"].to_string().contains("suspect is the optics"), "{wrong:#}");
    // Nonsense optics (a focal length in metres) are not used to say anything
    let nonsense = run_with("d.fits", vec![c("XPIXSZ", "4.84813681"), c("FOCALLEN", "1.0")]);
    assert_eq!(nonsense["status"], "ok", "{nonsense:#}");
    assert!(nonsense["limits"].to_string().contains("not a focal length"), "{nonsense:#}");
}

#[test]
fn a_missing_date_and_a_missing_scale_are_found() {
    let dir = scratch("missing");
    let s = stars(SIZE, 120, 11);
    let w = truth();
    let cat = catalogue(&dir, "m.csv", w, SIZE, &s, 0, 0, 5);
    // No date
    let image = fits(&dir, "nodate.fits", SIZE, &s, &w.cards(), Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!((code, status(&v, "date").as_str()), (4, "fail"), "{:#}", check(&v, "date"));
    assert!(check(&v, "date")["summary"].as_str().unwrap().contains("no date"));
    // A date that is not a date, one with no time, one in the future, and one that disagrees with MJD-OBS
    let card = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    for (text, wanted, word) in [
        ("'2024-13-45T00:00:00'", "fail", "invalid"),
        ("'not a date'", "fail", "invalid"),
        ("'2024-05-06'", "warning", "time of day"),
        ("'2099-01-01T00:00:00'", "fail", "plausible"),
        ("'1066-10-14T00:00:00'", "fail", "plausible"),
    ] {
        let mut cards = w.cards();
        cards.push(card("DATE-OBS", text));
        let image = fits(&dir, "d.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
        let (_, v) = json(&[&image]);
        let d = check(&v, "date");
        assert_eq!(d["status"], wanted, "{text}: {d:#}");
        assert!(d["summary"].as_str().unwrap().contains(word), "{text}: {}", d["summary"]);
    }
    let mut cards = w.cards();
    cards.extend([card("DATE-OBS", "'2024-05-06T01:00:00'"), card("MJD-OBS", "60437.5"), card("EXPTIME", "30")]);
    let image = fits(&dir, "d2.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let d = json(&[&image]).1;
    assert_eq!(status(&d, "date"), "warning", "{:#}", check(&d, "date"));
    // No WCS at all, and then no scale either
    let image = fits(&dir, "nowcs.fits", SIZE, &s, &camera(), Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(code, 4);
    assert_eq!(status(&v, "wcs"), "fail");
    assert!(check(&v, "wcs")["summary"].as_str().unwrap().contains("no WCS"));
    // The header has the optics, so a scale is suggested but only as a guess
    assert_eq!(status(&v, "scale"), "warning");
    assert_eq!(status(&v, "astrometry"), "not_evaluable");
    let image = fits(&dir, "nothing.fits", SIZE, &s, &[], Pixels::Float, &[], 3);
    let (_, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(status(&v, "scale"), "fail", "{:#}", check(&v, "scale"));
    assert_eq!(status(&v, "astrometry"), "not_evaluable");
}

#[test]
fn wise_midpoint_is_available_to_sequences_but_never_turns_on_a_position_lookup() {
    let (_, v) = json(&["crabfits/tests/samples/wise_sky.fits"]);
    let d = check(&v, "date");
    let m = &d["measurements"];
    assert_eq!(d["status"], "warning", "{d:#}");
    assert_eq!(m["sequence_utc"], "2019-02-02T16:24:21.521+00:00", "{d:#}");
    assert_eq!(m["sequence_keyword"], "MJD_OBS");
    assert_eq!(m["keywords"].as_array().unwrap().len(), 2);
    assert!(m["used_utc"].is_null() && m["used_keyword"].is_null());
    assert!(d["evidence"].to_string().contains("agrees within one second"));
}

#[test]
fn archive_times_must_agree_and_never_hide_a_bad_or_ambiguous_time() {
    let dir = scratch("archive");
    let s = stars(SIZE, 40, 11);
    let check_time = |fields: &[&str]| {
        let mut cards = truth().cards();
        cards.extend(fields.iter().map(|s| s.to_string()));
        cards.push("EXPTIME = 10".into());
        let path = fits(&dir, "archive.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
        check(&json(&[&path]).1, "date").clone()
    };
    let midpoint = "DATE_OBS= '2019-02-02T16:24:21.521' / Observation midpoint UTC";
    for (fields, message) in [
        (vec![midpoint, "MJD_OBS = 58516.69 / midpoint"], "disagree"),
        (vec![midpoint, "MJD_OBS = 'unknown'"], "cannot be read"),
        (vec![midpoint, "TIMESYS = 'TT'"], "TIMESYS"),
        (vec!["DATE_OBS= '2019-02-02'"], "cannot be read"),
        (vec!["MJD_OBS = 1"], "plausible"),
    ] {
        let d = check_time(&fields);
        assert_eq!(d["status"], "fail", "{d:#}");
        assert!(d["summary"].as_str().unwrap().contains(message), "{d:#}");
        assert!(d["measurements"]["sequence_utc"].is_null());
    }
    // The word midnight is not a midpoint marker. The exposure starts at 00:00.
    let d = check_time(&["DATE_OBS= '2019-02-02T00:00:00' / exposure starts at midnight UTC"]);
    assert_eq!(d["measurements"]["sequence_utc"], "2019-02-02T00:00:05+00:00", "{d:#}");
    assert_eq!(d["measurements"]["sequence_keyword"], "DATE_OBS");
    // A standard date still wins.
    let d = check_time(&[midpoint, "DATE-OBS= '2024-05-06T01:00:00'"]);
    assert_eq!(d["status"], "ok", "{d:#}");
    assert_eq!(d["measurements"]["used_utc"], "2024-05-06T01:00:05+00:00");
}

#[test]
fn a_date_in_the_old_form_is_told_as_written_and_is_not_used() {
    let dir = scratch("old_dates");
    let s = stars(SIZE, 40, 11);
    let w = truth();
    let card = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    let date = |obs: &str, time: Option<&str>| {
        let mut cards = w.cards();
        cards.push(card("DATE-OBS", obs));
        cards.extend(time.map(|t| card("TIME-OBS", t)));
        cards.push(card("EXPTIME", "250"));
        let image = fits(&dir, "o.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
        check(&json(&[&image]).1, "date").clone()
    };
    // dd/mm/yy is of 1900 to 1999 (FITS 4.0, 4.4.2.2): the calendar and the hour are told, the instant of the exposure is not
    // chosen, so half the exposure is not added and nothing is used
    for (obs, time, written) in [
        ("'22/04/93'", "'03:12:17'", "1993-04-22T03:12:17+00:00"),
        ("' 2/07/96'", "'14:03:54'", "1996-07-02T14:03:54+00:00"),
        ("'01/01/99'", "'00:00:00.5'", "1999-01-01T00:00:00.500+00:00"),
    ] {
        let d = date(obs, Some(time));
        assert_eq!(d["status"], "warning", "{obs}: {d:#}");
        let k = &d["measurements"]["keywords"][0];
        assert_eq!((k["utc"].as_str(), k["usable"].as_bool()), (Some(written), Some(true)), "{obs}: {d:#}");
        assert!(k["form"].as_str().unwrap().contains("1900-1999"), "{d:#}");
        assert!(d["measurements"]["used_utc"].is_null() && d["measurements"]["used_keyword"].is_null(), "{d:#}");
        let text = d.to_string();
        assert!(text.contains("not used") && text.contains("TIMESYS") && text.contains("uncertain by up to"), "{text}");
        assert!(d["limits"].to_string().contains("start, middle or end"), "{d:#}");
    }
    // The day alone is the day alone
    let d = date("'22/04/93'", None);
    assert_eq!(d["status"], "warning", "{d:#}");
    assert!(d["summary"].as_str().unwrap().contains("time of day"), "{d:#}");
    assert!(d.to_string().contains("1993-04-22"), "the day that it names is told: {d:#}");
    // Only dd/mm/yy: not another order, not a 4-digit year, not another separator, not a day that does not exist
    for obs in ["'04/22/93'", "'22/04/1993'", "'22-04-93'", "'31/02/93'", "'22/04'", "'22/04/9x'", "'22/04/93/1'"] {
        let d = date(obs, Some("'03:12:17'"));
        assert_eq!(d["status"], "fail", "{obs}: {d:#}");
        assert!(d["summary"].as_str().unwrap().contains("invalid"), "{obs}: {d:#}");
        assert!(d["measurements"]["used_utc"].is_null(), "{obs}");
    }
    // The century is 19: 05 is 1905, which no digital image has
    let d = date("'22/04/05'", Some("'03:12:17'"));
    assert_eq!(d["status"], "fail", "{d:#}");
    assert!(
        d["summary"].as_str().unwrap().contains("1905") && d["summary"].as_str().unwrap().contains("plausible"),
        "{d:#}"
    );
    // A date in the form of today is as before: read, and the middle of the exposure used
    let d = date("'2024-05-06T01:00:00'", None);
    assert_eq!(d["status"], "ok", "{d:#}");
    assert_eq!(d["measurements"]["used_utc"], "2024-05-06T01:02:05+00:00", "{d:#}");
}

#[test]
fn an_inconsistent_wcs_is_flagged() {
    let dir = scratch("inconsistent");
    let s = stars(SIZE, 40, 11);
    let c = |k: &str, v: &str| format!("{k:<8}= {v:>20}");
    // A pixel that is 30% longer in one axis, axes 3 degrees from square, and a pointing 5 degrees away
    let mut w = truth();
    w.cd[0][0] *= 1.3;
    w.cd[0][1] += 1e-3;
    let mut cards = w.cards();
    cards.extend([c("RA", "155.0"), c("DEC", "2.0")]);
    let image = fits(&dir, "i.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (_, v) = json(&[&image]);
    let k = check(&v, "wcs");
    assert_eq!(k["status"], "warning", "{k:#}");
    let t = k["summary"].as_str().unwrap();
    assert!(t.contains("longer along one axis") && t.contains("away from square") && t.contains("pointing"), "{t}");
    // A WCS with a part missing is a failure, and a projection that is not read is not evaluable, not a failure
    let image = fits(
        &dir,
        "j.fits",
        SIZE,
        &s,
        &[
            c("CTYPE1", "'RA---TAN'"),
            c("CTYPE2", "'DEC--TAN'"),
            c("CRVAL1", "150.0"),
            c("CRVAL2", "2.0"),
            c("CRPIX1", "10.0"),
            c("CRPIX2", "10.0"),
        ],
        Pixels::Float,
        &[],
        3,
    );
    let (_, v) = json(&[&image]);
    assert_eq!(status(&v, "wcs"), "fail", "{:#}", check(&v, "wcs"));
    let mut cards = truth().cards();
    cards[0] = c("CTYPE1", "'RA---ARC'");
    cards[1] = c("CTYPE2", "'DEC--ARC'");
    let image = fits(&dir, "k.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (_, v) = json(&[&image]);
    assert_eq!(status(&v, "wcs"), "not_evaluable", "{:#}", check(&v, "wcs"));
}

#[test]
fn saturation_is_found_with_its_level_and_where_it_came_from() {
    let dir = scratch("saturation");
    let w = truth();
    // 16-bit camera counts with no SATURATE: the level can only be seen as a flat top
    let s: Vec<Star> = stars(SIZE, 60, 11)
        .into_iter()
        .enumerate()
        .map(|(i, mut s)| {
            s.amp = if i % 5 == 0 { 6000.0 } else { s.amp.min(1500.0) };
            s
        })
        .collect();
    let image = fits(&dir, "sat.fits", SIZE, &s, &w.cards(), Pixels::Unsigned16, &[], 3);
    let (code, v) = json(&[&image]);
    let sat = check(&v, "saturation");
    assert_eq!(sat["status"], "warning", "{sat:#}");
    assert_eq!(code, 4, "the date is missing in this one, so it fails for that");
    let m = &sat["measurements"];
    assert_eq!(num(&m["level"]), 65535.0);
    assert_eq!(m["level_source"], "flat top of the pixel values");
    assert!(num(&m["pixels_at_or_above"]) > 20.0 && num(&m["saturated_groups"]) >= 10.0, "{m}");
    assert!(sat["limits"].to_string().contains("95%"));
    // The header level is used when it is lower, and the count at 95% of it is a sensitivity
    let mut cards = w.cards();
    cards.push(format!("{:<8}= {:>20}", "SATURATE", "50000"));
    let image = fits(&dir, "sat2.fits", SIZE, &s, &cards, Pixels::Unsigned16, &[], 3);
    let m = check(&json(&[&image]).1, "saturation")["measurements"].clone();
    assert_eq!((num(&m["level"]), m["level_source"].as_str().unwrap()), (50000.0, "header SATURATE"));
    // No saturated pixel: ok, with the level. The same frame with weak stars
    let weak: Vec<Star> = stars(SIZE, 60, 11).into_iter().map(|s| Star { amp: s.amp.min(1500.0), ..s }).collect();
    let image = fits(&dir, "sat3.fits", SIZE, &weak, &cards, Pixels::Unsigned16, &[], 3);
    assert_eq!(check(&json(&[&image]).1, "saturation")["status"], "ok");
    // A frame that is saturated everywhere fails: the frame, not a few stars
    let bright: Vec<Star> =
        (0..40).map(|i| Star { x: 40.0 + (i % 8) as f64 * 60.0, y: 40.0 + (i / 8) as f64 * 90.0, amp: 1e6 }).collect();
    let image = fits(&dir, "sat4.fits", SIZE, &bright, &w.cards(), Pixels::Unsigned16, &[], 3);
    let v = json(&[&image]).1;
    assert_eq!(status(&v, "saturation"), "fail", "{:#}", check(&v, "saturation"));
    // Float pixels, no SATURATE, no flat top: nothing can be said, and it is said
    let image = fits(&dir, "float.fits", SIZE, &weak, &w.cards(), Pixels::Float, &[], 3);
    let v = json(&[&image]).1;
    assert_eq!(status(&v, "saturation"), "not_evaluable", "{:#}", check(&v, "saturation"));
}

#[test]
fn saturated_stars_are_not_used_to_check_the_astrometry() {
    let dir = scratch("sat-astro");
    let w = truth();
    let s: Vec<Star> = stars(SIZE, 100, 11)
        .into_iter()
        .enumerate()
        .map(|(i, mut s)| {
            s.amp = if i % 4 == 0 { 9000.0 } else { s.amp.min(1500.0) };
            s
        })
        .collect();
    let cat = catalogue(&dir, "s.csv", w, SIZE, &s, 0, 0, 5);
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "s.fits", SIZE, &s, &cards, Pixels::Unsigned16, &[], 3);
    let (_, v) = json(&[&image, "--catalogue", &cat]);
    let a = check(&v, "astrometry");
    assert_eq!(a["status"], "ok", "{a:#}");
    assert!(
        num(&a["measurements"]["associations"]) <= 76.0,
        "the 25 saturated stars must not be associated: {}",
        a["measurements"]["associations"]
    );
    assert!(num(&a["measurements"]["associations"]) >= 55.0);
}

#[test]
fn with_too_little_data_the_astrometry_is_not_evaluable_and_says_which_side_is_short() {
    let dir = scratch("sparse");
    let w = truth();
    let mut cards = w.cards();
    cards.extend(camera());
    // Few detected stars
    let few = stars(SIZE, 4, 11);
    let cat = catalogue(&dir, "few.csv", w, SIZE, &few, 80, 0, 5);
    let image = fits(&dir, "few.fits", SIZE, &few, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(status(&v, "stars"), "warning");
    let a = check(&v, "astrometry");
    assert_eq!(a["status"], "not_evaluable", "{a:#}");
    assert!(a["summary"].as_str().unwrap().contains("too few compact sources were detected"), "{}", a["summary"]);
    assert_eq!(code, 2, "a warning, and a check that could not be evaluated: the warning wins");
    // Plenty of stars, a reference with almost none: the other side is short
    let many = stars(SIZE, 100, 11);
    let thin = catalogue(&dir, "thin.csv", w, SIZE, &many[..3], 0, 0, 5);
    let image = fits(&dir, "many.fits", SIZE, &many, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &thin]);
    let a = check(&v, "astrometry");
    assert_eq!(a["status"], "not_evaluable", "{a:#}");
    assert!(
        a["summary"].as_str().unwrap().contains("reference has 3 catalogued stars")
            && a["summary"].as_str().unwrap().contains("says nothing about the WCS or about the sky"),
        "{}",
        a["summary"]
    );
    assert_eq!(code, 3, "everything is fine, and one check could not be evaluated");
    // No reference at all is not the same as an empty one
    let (_, v) = json(&[&image]);
    assert!(check(&v, "astrometry")["summary"].as_str().unwrap().contains("no reference catalogue"));
}

#[test]
fn an_unrelated_reference_is_never_taken_for_a_confirmation() {
    // The false-positive control: stars at random places and a catalogue of other random stars with the same density.
    let dir = scratch("false");
    let w = truth();
    let mut cards = w.cards();
    cards.extend(camera());
    let mut confirmed = 0;
    for seed in 0..12u64 {
        let s = stars(SIZE, 100, 100 + seed);
        let other = stars(SIZE, 160, 900 + seed);
        let cat = catalogue(&dir, "r.csv", w, SIZE, &other, 0, 0, 5);
        let image = fits(&dir, "r.fits", SIZE, &s, &cards, Pixels::Float, &[], 7 + seed);
        let (code, v) = json(&[&image, "--catalogue", &cat]);
        let a = check(&v, "astrometry");
        assert_eq!(a["status"], "warning", "seed {seed}: {a:#}");
        assert!(a["summary"].as_str().unwrap().contains("could not be confirmed"));
        assert_eq!(code, 2);
        confirmed += usize::from(a["measurements"].get("associations").is_some());
    }
    assert_eq!(confirmed, 0, "an unrelated catalogue produced an association");
}

#[test]
fn a_wcs_beyond_the_search_is_not_confirmed_until_the_search_is_widened() {
    let dir = scratch("far");
    let (image, cat, _) = healthy(&dir, "far", (180.0, -130.0));
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    let a = check(&v, "astrometry");
    assert_eq!((a["status"].as_str().unwrap(), code), ("warning", 2), "{a:#}");
    assert!(
        a["summary"].as_str().unwrap().contains("could not be confirmed")
            && !a["summary"].as_str().unwrap().contains("--search")
    );
    assert!(a["remedies"].to_string().contains("--search"));
    let (code, v) = json(&[&image, "--catalogue", &cat, "--search", "400"]);
    let a = check(&v, "astrometry");
    assert_eq!((a["status"].as_str().unwrap(), code), ("fail", 4), "{a:#}");
    let m = &a["measurements"]["model"]["shift_of_centre_pixels"];
    assert!((num(&m[0]) - 180.0).abs() < 0.5 && (num(&m[1]) + 130.0).abs() < 0.5, "{m}");
}

#[test]
fn it_works_across_ra_zero() {
    let dir = scratch("ra0");
    let mut w = Wcs::new(SIZE, 1.0, 20.0, (0.004, 2.0));
    let s = stars(SIZE, 120, 11);
    let cat = catalogue(&dir, "z.csv", w, SIZE, &s, 60, 20, 5);
    let ras: Vec<f64> = std::fs::read_to_string(&cat)
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| l.split(',').nth(1).unwrap().parse().unwrap())
        .collect();
    assert!(ras.iter().any(|r| *r > 359.9) && ras.iter().any(|r| *r < 0.1), "the field must hold both sides of RA 0");
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "z.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(code, 0, "{v:#}");
    let a = &check(&v, "astrometry")["measurements"];
    assert!(num(&a["associations"]) >= 100.0 && num(&a["model"]["largest_displacement_pixels"]) < 0.2, "{a}");
    // Shifted by CRVAL across the line: 5 arcsec east and 3 north
    w.crval = (0.004 + 5.0 / 3600.0 / 2.0f64.to_radians().cos(), 2.0 + 3.0 / 3600.0);
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "z2.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    assert_eq!(code, 4);
    let o = &check(&v, "astrometry")["measurements"]["offsets_wcs_minus_reference"];
    assert!(
        (num(&o["east_arcsec"]["median"]) - 5.0).abs() < 0.2 && (num(&o["north_arcsec"]["median"]) - 3.0).abs() < 0.2,
        "{o}"
    );
}

#[test]
fn empty_zones_are_found_and_stars_in_them_are_not_counted() {
    let dir = scratch("nan");
    let w = truth();
    let s = stars(SIZE, 120, 11);
    let cat = catalogue(&dir, "n.csv", w, SIZE, &s, 0, 0, 5);
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "n.fits", SIZE, &s, &cards, Pixels::Float, &[(1, 1, 200, 200), (400, 300, 420, 512)], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    let n = check(&v, "nodata");
    assert_eq!(n["status"], "warning", "{n:#}");
    assert_eq!(num(&n["measurements"]["non_finite_pixels"]), (200.0 * 200.0) + 21.0 * 213.0);
    assert_eq!(num(&n["measurements"]["regions"]), 2.0);
    assert_eq!(n["measurements"]["largest_region"]["x1"], 200);
    assert_eq!(code, 2);
    let a = check(&v, "astrometry");
    assert_eq!(a["status"], "ok", "{a:#}");
    assert!(
        num(&a["measurements"]["reference_stars_in_the_frame"]) < 110.0,
        "the reference stars on empty pixels must not count"
    );
    // Mostly empty
    let image = fits(&dir, "n2.fits", SIZE, &s, &cards, Pixels::Float, &[(1, 1, 512, 300)], 3);
    assert_eq!(status(&json(&[&image]).1, "nodata"), "fail");
}

#[test]
fn damaged_files_are_reported_and_never_panic() {
    let dir = scratch("damaged");
    let (image, cat, _) = healthy(&dir, "d", (0.0, 0.0));
    let bytes = std::fs::read(&image).unwrap();
    let cut = |name: &str, n: usize| {
        let p = dir.join(name);
        std::fs::write(&p, &bytes[..n]).unwrap();
        p.display().to_string()
    };
    // Data cut in the middle, the header cut, a file that is only one block, nothing at all, and text
    for (name, n, wanted) in [
        ("t1.fits", bytes.len() / 2, "pixels cannot be read"),
        ("t2.fits", 1000, "cannot be opened"),
        ("t3.fits", 2880, "pixels cannot be read"),
        ("t4.fits", 0, "cannot be opened"),
    ] {
        let path = cut(name, n);
        let r = run(&[&path, "--catalogue", &cat, "--json"]);
        let err = String::from_utf8_lossy(&r.stderr);
        assert!(!err.contains("panicked"), "{name}: {err}");
        assert_eq!(r.status.code(), Some(4), "{name}: {err}");
        let v: Value = serde_json::from_slice(&r.stdout).unwrap();
        assert_eq!(status(&v, "fits"), "fail", "{name}");
        assert!(
            check(&v, "fits")["summary"].as_str().unwrap().contains(wanted),
            "{name}: {}",
            check(&v, "fits")["summary"]
        );
        assert_eq!(status(&v, "astrometry"), "not_evaluable");
    }
    // The truncated one still tells what its header says
    let v = json(&[&cut("t1.fits", bytes.len() / 2), "--catalogue", &cat]).1;
    assert_eq!(status(&v, "wcs"), "ok");
    // Text that is not FITS
    let p = dir.join("text.fits");
    std::fs::write(&p, "this is not a FITS file\n".repeat(500)).unwrap();
    let r = run(&[p.to_str().unwrap()]);
    assert_eq!(r.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&r.stdout).contains("not a FITS file"));
    // A file that does not exist is an error of the command, not a finding
    let r = run(&["/nonexistent/doctor.fits"]);
    assert_eq!(r.status.code(), Some(1));
    // A bad catalogue is an error too, and says so
    let junk = dir.join("junk.csv");
    std::fs::write(&junk, "a,b\n1,2\n").unwrap();
    assert_eq!(run(&[&image, "--catalogue", junk.to_str().unwrap()]).status.code(), Some(1));
    // A report is never written over the image
    assert_eq!(run(&[&image, "--report", &image]).status.code(), Some(1));
}

#[test]
fn a_damaged_checksum_is_found() {
    let dir = scratch("sum");
    let w = truth();
    let s = stars(SIZE, 30, 11);
    let mut cards = w.cards();
    cards.extend(camera());
    cards.push(format!("{:<8}= {:>20}", "DATASUM", "'12345'"));
    let image = fits(&dir, "sum.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let v = json(&[&image]).1;
    assert_eq!(status(&v, "fits"), "fail", "{:#}", check(&v, "fits"));
    assert!(check(&v, "fits")["summary"].as_str().unwrap().contains("DATASUM"));
}

#[test]
fn the_catalogue_may_hold_anything_a_real_one_holds() {
    // Galaxies and objects of other kinds are not used to check the stars; duplicates and rows without a kind are
    let dir = scratch("kinds");
    let w = truth();
    let s = stars(SIZE, 120, 11);
    let mut text = std::fs::read_to_string(catalogue(&dir, "k0.csv", w, SIZE, &s, 0, 0, 5)).unwrap();
    // The same stars twice, once with no kind, and 200 galaxies placed on top of random places
    let lines: Vec<String> = text.lines().skip(1).map(|l| l.to_string()).collect();
    for l in &lines {
        let f: Vec<&str> = l.split(',').collect();
        text += &format!("D{},{},{},,{}\n", f[0], f[1], f[2], f[4]);
    }
    let mut rng = Rng(77);
    for i in 0..200 {
        let (ra, dec) = w.to_sky(1.0 + rng.next() * SIZE as f64, 1.0 + rng.next() * SIZE as f64);
        text += &format!("G{i},{ra:.9},{dec:.9},galaxy,18\n");
    }
    let cat = dir.join("k.csv");
    std::fs::write(&cat, text).unwrap();
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "k.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", cat.to_str().unwrap()]);
    assert_eq!(code, 0, "{:#}", check(&v, "astrometry"));
    assert_eq!(num(&v["reference"]["left_out_not_stars"]), 200.0);
    assert!(num(&check(&v, "astrometry")["measurements"]["associations"]) >= 100.0);
}

#[test]
fn the_text_output_is_in_english_and_says_what_to_do() {
    let dir = scratch("text");
    let (image, cat, _) = healthy(&dir, "x", (3.0, -2.0));
    let r = run(&[&image, "--catalogue", &cat]);
    let t = String::from_utf8_lossy(&r.stdout);
    assert_eq!(r.status.code(), Some(4));
    for word in ["FAIL", "astrometry", "remedy:", "limit:", "Result: failures", "Exit code 4", "CRPIX1"] {
        assert!(t.contains(word), "{word} missing in\n{t}");
    }
    let h = Command::new(env!("CARGO_BIN_EXE_astrocrab")).args(["doctor", "--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&h.stdout);
    for word in ["--catalogue", "--online", "--search", "--tolerance", "--json", "--report"] {
        assert!(help.contains(word), "{word}");
    }
    // The report file is the same JSON
    let out = dir.join("r.json");
    assert_eq!(run(&[&image, "--catalogue", &cat, "--report", out.to_str().unwrap()]).status.code(), Some(4));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    assert_eq!(saved["schema"], "astrocrab.doctor");
    assert_eq!(saved["overall"]["exit_code"], 4);
}

#[test]
fn a_rough_reference_does_not_change_the_answer() {
    // Positions off by 0.3 pixels and 12% of the stars displaced by 3 to 6 pixels: the median and the clipping hold
    let dir = scratch("rough");
    let s = stars(SIZE, 120, 11);
    let cat = rough_catalogue(&dir, "rough.csv", truth(), &s, 0.3, 0.12, 21);
    let mut cards = truth().cards();
    cards.extend(camera());
    let image = fits(&dir, "h.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    let a = check(&v, "astrometry");
    assert_eq!(code, 0, "{a:#}");
    let r = num(&a["measurements"]["residual_after_fit"]["rms_pixels"]);
    assert!((0.2..0.6).contains(&r), "the scatter of the reference is seen, not hidden: {r}");
    assert!(num(&a["measurements"]["associations"]) >= 90.0);
    // And a real shift is still found, with an uncertainty that is no longer tiny
    let mut w = truth();
    w.crpix = (w.crpix.0 + 2.0, w.crpix.1 - 1.0);
    let mut cards = w.cards();
    cards.extend(camera());
    let image = fits(&dir, "s.fits", SIZE, &s, &cards, Pixels::Float, &[], 3);
    let (code, v) = json(&[&image, "--catalogue", &cat]);
    let a = check(&v, "astrometry");
    assert_eq!(code, 4, "{a:#}");
    let m = &a["measurements"]["model"];
    let got = &m["shift_of_centre_pixels"];
    assert!((num(&got[0]) - 2.0).hypot(num(&got[1]) + 1.0) < 0.3, "{got}");
    assert!(num(&m["shift_uncertainty_pixels"]) > 0.02, "{m}");
}

/// "1 star", never "1 stars": every count in every message is in the right number, with one of each thing
#[test]
fn counts_are_said_in_the_singular_when_there_is_one() {
    let dir = scratch("singular");
    let w = truth();
    let mut cards = w.cards();
    cards.extend(camera());
    let one = stars(SIZE, 1, 11);
    let cat = catalogue(&dir, "one.csv", w, SIZE, &one, 0, 0, 5);
    let image = fits(&dir, "one.fits", SIZE, &one, &cards, Pixels::Float, &[(10, 10, 10, 10)], 3);
    let r = run(&[&image, "--catalogue", &cat]);
    let text = String::from_utf8_lossy(&r.stdout).to_string();
    let doc = json(&[&image, "--catalogue", &cat]).1.to_string();
    for t in [&text, &doc] {
        let nouns = [
            "star",
            "source",
            "pixel",
            "association",
            "pair",
            "group",
            "object",
            "row",
            "column",
            "zone",
            "service",
            "part",
        ];
        for noun in nouns {
            let wrong = format!("1 {noun}s");
            for (at, _) in t.match_indices(&wrong) {
                let before = t[..at].chars().last();
                assert!(before.is_some_and(|c| c.is_ascii_digit()), "\"1 {noun}s\" in:\n{t}");
            }
        }
    }
    assert!(text.contains("1 catalogued star of 1 object"), "{text}");
    assert!(text.contains("1 compact source") && text.contains("in 1 separate zone"), "{text}");
    assert!(text.contains("the largest zone has 1 pixel,"), "{text}");
    // Detected sources and catalogued stars are told apart by name
    assert!(text.contains("too few compact sources were detected") || text.contains("compact source"), "{text}");
}

/// The report goes where it is told, but never over an image: not over the one that is read, not through a link to it, not
/// over any FITS file, and not under a name that looks like one.
#[test]
fn a_report_never_overwrites_an_image() {
    let dir = scratch("overwrite");
    let (image, cat, _) = healthy(&dir, "o", (0.0, 0.0));
    let before = sha(&image);
    let other = dir.join("other.dat");
    std::fs::copy(&image, &other).unwrap();
    let hard = dir.join("hard.json");
    std::fs::hard_link(&image, &hard).unwrap();
    let soft = dir.join("soft.json");
    alias(&image, &soft);
    let relative = format!("{}/../doctor-overwrite/o.fits", dir.display());
    let named = dir.join("report.FITS");
    let gz = dir.join("report.fits.gz");
    for target in [
        image.as_str(),
        hard.to_str().unwrap(),
        soft.to_str().unwrap(),
        other.to_str().unwrap(),
        relative.as_str(),
        named.to_str().unwrap(),
        gz.to_str().unwrap(),
    ] {
        let r = run(&[&image, "--catalogue", &cat, "--report", target]);
        assert_eq!(r.status.code(), Some(1), "{target}: {}", String::from_utf8_lossy(&r.stdout));
        assert!(
            String::from_utf8_lossy(&r.stderr).contains("never writes"),
            "{target}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        assert!(r.stdout.is_empty(), "nothing is run when the report cannot be written");
    }
    assert_eq!(sha(&image), before, "the image is as it was");
    assert_eq!(sha(other.to_str().unwrap()), before);
    // A real report is written, and written again over the old one
    let ok = dir.join("ok.json");
    for _ in 0..2 {
        assert_ne!(run(&[&image, "--catalogue", &cat, "--report", ok.to_str().unwrap()]).status.code(), Some(1));
    }
    assert!(std::fs::read_to_string(&ok).unwrap().contains("astrocrab.doctor"));
    // A folder that is not there is an error before anything is run
    assert_eq!(run(&[&image, "--report", "/nonexistent-folder/r.json"]).status.code(), Some(1));
}
