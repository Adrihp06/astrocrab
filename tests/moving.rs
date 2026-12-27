//! `astrocrab moving` on simulated exposures whose truth is known: the sky positions of stars and movers, the pointing of
//! every exposure and the dates come from a TAN projection and a clock written here, not from the program under test.
//! Nothing here asks the network: `--online` is never given, and one test checks that the command works with no data.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("moving-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .arg("moving")
        .args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap()
}

fn args(files: &[String], more: &[&str]) -> Vec<String> {
    let mut a: Vec<String> = files.to_vec();
    a.extend(more.iter().map(|s| s.to_string()));
    a
}

/// The JSON report and the exit code
fn json(files: &[String], more: &[&str]) -> (i32, Value) {
    let mut a = args(files, more);
    a.push("--json".into());
    a.push("--control-trials".into());
    a.push("0".into());
    let r = run(&a);
    let code = r.status.code().expect("it did not die of a signal");
    let v: Value = serde_json::from_slice(&r.stdout).unwrap_or_else(|e| {
        panic!("{e}: {} {}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr))
    });
    (code, v)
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

#[derive(Clone, Copy)]
struct Tan {
    crval: (f64, f64),
    crpix: (f64, f64),
    cd: [[f64; 2]; 2],
}

impl Tan {
    fn new(size: usize, turn: f64, crval: (f64, f64)) -> Self {
        let (s, c) = turn.to_radians().sin_cos();
        let k = 1.0 / 3600.0;
        Self {
            crval,
            crpix: (size as f64 / 2.0 + 0.5, size as f64 / 2.0 + 0.5),
            cd: [[-c * k, -s * k], [-s * k, c * k]],
        }
    }
    fn offsets_to_sky(&self, xi: f64, eta: f64) -> (f64, f64) {
        let (x, y) = ((xi / 3600.0).to_radians(), (eta / 3600.0).to_radians());
        let (a0, d0) = (self.crval.0.to_radians(), self.crval.1.to_radians());
        let rho = x.hypot(y);
        let c = rho.atan();
        let (sc, cc) = c.sin_cos();
        let dec = (cc * d0.sin() + if rho > 0.0 { y * sc * d0.cos() / rho } else { 0.0 }).asin();
        let ra = a0 + (x * sc).atan2(rho * d0.cos() * cc - y * d0.sin() * sc);
        (ra.to_degrees().rem_euclid(360.0), dec.to_degrees())
    }
    fn sky_to_offsets(&self, ra: f64, dec: f64) -> (f64, f64) {
        let (a0, d0) = (self.crval.0.to_radians(), self.crval.1.to_radians());
        let (a, d) = (ra.to_radians(), dec.to_radians());
        let da = a - a0;
        let c = d0.sin() * d.sin() + d0.cos() * d.cos() * da.cos();
        (
            (d.cos() * da.sin() / c).to_degrees() * 3600.0,
            ((d0.cos() * d.sin() - d0.sin() * d.cos() * da.cos()) / c).to_degrees() * 3600.0,
        )
    }
    fn to_sky(self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = (x - self.crpix.0, y - self.crpix.1);
        self.offsets_to_sky(
            (self.cd[0][0] * dx + self.cd[0][1] * dy) * 3600.0,
            (self.cd[1][0] * dx + self.cd[1][1] * dy) * 3600.0,
        )
    }
    fn to_pix(self, ra: f64, dec: f64) -> (f64, f64) {
        let (xi, eta) = self.sky_to_offsets(ra, dec);
        let (xi, eta) = (xi / 3600.0, eta / 3600.0);
        let det = self.cd[0][0] * self.cd[1][1] - self.cd[0][1] * self.cd[1][0];
        (
            (self.cd[1][1] * xi - self.cd[0][1] * eta) / det + self.crpix.0,
            (self.cd[0][0] * eta - self.cd[1][0] * xi) / det + self.crpix.1,
        )
    }
    fn cards(&self) -> Vec<String> {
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

#[derive(Clone)]
struct Mover {
    xi0: f64,
    eta0: f64,
    /// Arcseconds per hour
    rate: f64,
    pa: f64,
    amp: f64,
    missing: Vec<usize>,
}

struct Case {
    name: &'static str,
    size: usize,
    n: usize,
    base: Tan,
    /// Seconds after the start, and the date of the start (as seconds since 1970)
    start: f64,
    step: f64,
    exposure: f64,
    offsets: Vec<(f64, f64)>,
    stars: Vec<(f64, f64, f64)>,
    movers: Vec<Mover>,
    hot: Vec<(f64, f64, f64)>,
    no_date: Vec<usize>,
}

/// 2026-03-14T03:00:00Z
const T0: f64 = 1_773_457_200.0;

fn utc(t: f64) -> String {
    let secs = t.floor() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ((t - t.floor()) * 1000.0) as i64
    )
}

impl Case {
    fn new(name: &'static str, seed: u64, n: usize, crval: (f64, f64)) -> Self {
        let size = 192;
        let mut rng = Rng(seed);
        let base = Tan::new(size, 17.0, crval);
        let stars = (0..30)
            .map(|_| {
                let (x, y) = (rng.between(25.0, size as f64 - 25.0), rng.between(25.0, size as f64 - 25.0));
                let (ra, dec) = base.to_sky(x, y);
                (ra, dec, 40.0 * 10f64.powf(rng.next()))
            })
            .collect();
        Self {
            name,
            size,
            n,
            base,
            start: T0,
            step: 1800.0,
            exposure: 30.0,
            offsets: vec![(0.0, 0.0); n],
            stars,
            movers: vec![],
            hot: vec![],
            no_date: vec![],
        }
    }

    /// A mover that crosses `px` pixels between consecutive exposures, centred on the field
    fn mover(mut self, px: f64, pa: f64, amp: f64) -> Self {
        let span = px * (self.n - 1) as f64;
        let rate = px / (self.step / 3600.0);
        self.movers.push(Mover {
            xi0: -0.5 * span * pa.to_radians().sin(),
            eta0: -0.5 * span * pa.to_radians().cos(),
            rate,
            pa,
            amp,
            missing: vec![],
        });
        self
    }

    fn mid(&self, k: usize) -> f64 {
        self.start + self.step * k as f64 + self.exposure / 2.0
    }

    fn truth(&self, m: &Mover, t: f64) -> (f64, f64) {
        let h = (t - self.start) / 3600.0;
        self.base
            .offsets_to_sky(m.xi0 + m.rate * h * m.pa.to_radians().sin(), m.eta0 + m.rate * h * m.pa.to_radians().cos())
    }

    fn tan(&self, k: usize) -> Tan {
        let (dx, dy) = self.offsets[k];
        Tan { crval: self.base.to_sky(self.base.crpix.0 + dx, self.base.crpix.1 + dy), ..self.base }
    }

    fn write(&self, dir: &Path) -> Vec<String> {
        (0..self.n)
            .map(|k| {
                let tan = self.tan(k);
                let mut rng = Rng(0x5eed ^ ((k as u64 + 1) * 7919) ^ self.name.len() as u64);
                let mut px: Vec<f32> = (0..self.size * self.size).map(|_| (100.0 + rng.normal()) as f32).collect();
                let bump = |x: f64, y: f64, amp: f64, px: &mut Vec<f32>| {
                    for j in (y as i64 - 8).max(1)..=(y as i64 + 8).min(self.size as i64) {
                        for i in (x as i64 - 8).max(1)..=(x as i64 + 8).min(self.size as i64) {
                            let r2 = (i as f64 - x).powi(2) + (j as f64 - y).powi(2);
                            px[(j as usize - 1) * self.size + i as usize - 1] +=
                                (amp * (-r2 / (2.0 * 1.5 * 1.5)).exp()) as f32;
                        }
                    }
                };
                for (ra, dec, amp) in &self.stars {
                    let (x, y) = tan.to_pix(*ra, *dec);
                    bump(x, y, *amp, &mut px);
                }
                for m in self.movers.iter().filter(|m| !m.missing.contains(&k)) {
                    let (ra, dec) = self.truth(m, self.mid(k));
                    let (x, y) = tan.to_pix(ra, dec);
                    bump(x, y, m.amp, &mut px);
                }
                for (x, y, amp) in &self.hot {
                    px[(*y as usize - 1) * self.size + *x as usize - 1] += *amp as f32;
                }
                let mut header = vec![
                    "SIMPLE  =                    T".to_string(),
                    format!("BITPIX  = {:>20}", -32),
                    "NAXIS   =                    2".into(),
                    format!("NAXIS1  = {:>20}", self.size),
                    format!("NAXIS2  = {:>20}", self.size),
                ];
                header.extend(tan.cards());
                header.push(format!("{:<8}= {:>20}", "EXPTIME", self.exposure));
                if !self.no_date.contains(&k) {
                    header.push(format!("DATE-OBS= '{}'", utc(self.start + self.step * k as f64)));
                }
                header.push("END".into());
                let mut bytes: Vec<u8> = header.iter().flat_map(|c| format!("{c:<80}").into_bytes()).collect();
                bytes.resize(bytes.len().div_ceil(2880) * 2880, b' ');
                bytes.extend(px.iter().flat_map(|v| v.to_be_bytes()));
                bytes.resize(bytes.len().div_ceil(2880) * 2880, 0);
                let path = dir.join(format!("{}_{}.fits", self.name, k + 1));
                std::fs::write(&path, bytes).unwrap();
                path.display().to_string()
            })
            .collect()
    }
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

fn candidates(v: &Value) -> &Vec<Value> {
    v["candidates"].as_array().unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn pa_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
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

/// A clean mover: rate and direction within one pixel at each end of the track, in a unit that is stated.
#[test]
fn a_clean_mover_gives_its_direction_and_speed_within_a_pixel_at_each_end() {
    let dir = scratch("clean");
    let c = Case::new("clean", 11, 4, (150.0, 2.0)).mover(6.0, 33.0, 60.0);
    let files = c.write(&dir);
    let before: Vec<_> = files.iter().map(|f| sha(f)).collect();
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 0, "{v:#}");
    assert_eq!((v["schema"].as_str(), v["version"].as_u64()), (Some("astrocrab.moving"), Some(1)));
    let cs = candidates(&v);
    assert_eq!(cs.len(), 1, "{v:#}");
    let m = &cs[0]["motion"];
    let (rate, pa) = (f(&m["rate_arcsec_per_hour"]), f(&m["position_angle_deg"]));
    let span = f(&m["duration_s"]);
    // One pixel (1 arcsec) at each end: the rate may be wrong by 2 arcsec over the duration
    let bound = 2.0 / (span / 3600.0);
    assert!((rate - c.movers[0].rate).abs() <= bound, "rate {rate} against {} (bound {bound})", c.movers[0].rate);
    assert!(pa_diff(pa, 33.0) <= (bound / c.movers[0].rate).atan().to_degrees() + 0.01, "{pa}");
    assert_eq!(cs[0]["status"], "pending_review");
    assert_eq!(cs[0]["detections"].as_array().unwrap().len(), 4);
    // Dates: the middle of each exposure (start + 15 s), UTC, one every 1800 s
    let utcs: Vec<&str> = cs[0]["detections"].as_array().unwrap().iter().map(|d| d["utc"].as_str().unwrap()).collect();
    assert_eq!(
        utcs,
        [
            "2026-03-14T03:00:15.000Z",
            "2026-03-14T03:30:15.000Z",
            "2026-03-14T04:00:15.000Z",
            "2026-03-14T04:30:15.000Z"
        ]
    );
    assert_eq!(cs[0]["identity"]["status"], "not_evaluated");
    // The inputs were only read
    assert_eq!(before, files.iter().map(|f| sha(f)).collect::<Vec<_>>());
}

#[test]
fn stars_alone_give_no_candidate_and_the_words_say_what_that_means() {
    let dir = scratch("null");
    let files = Case::new("null", 12, 4, (150.0, 2.0)).write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!((code, candidates(&v).len()), (0, 0));
    let text = String::from_utf8(run(&args(&files, &["--control-trials", "0"])).stdout).unwrap();
    assert!(text.contains("not that nothing moves"), "{text}");
}

/// The trap: a telescope that moves in a line at a steady pace makes every hot pixel a perfect track in the sky.
#[test]
fn a_hot_pixel_is_not_an_asteroid_when_the_telescope_moves() {
    let dir = scratch("dither");
    let mut c = Case::new("dither", 13, 4, (150.0, 2.0)).mover(6.0, 120.0, 60.0);
    c.offsets = vec![(0.0, 0.0), (11.0, 7.0), (22.0, 14.0), (33.0, 21.0)];
    c.hot = vec![(100.0, 70.0, 600.0), (60.0, 150.0, 300.0)];
    // Seen from the sky, the hot pixel is on a perfect line at a steady rate (what a mover is)
    let sky: Vec<(f64, f64)> =
        (0..4).map(|k| c.base.sky_to_offsets(c.tan(k).to_sky(100.0, 70.0).0, c.tan(k).to_sky(100.0, 70.0).1)).collect();
    let (dx, dy) = ((sky[1].0 - sky[0].0), (sky[1].1 - sky[0].1));
    assert!(
        dx.hypot(dy) > 10.0
            && (0..4).all(|k| (sky[k].0 - sky[0].0 - k as f64 * dx).hypot(sky[k].1 - sky[0].1 - k as f64 * dy) < 0.3)
    );
    let files = c.write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 0, "{v:#}");
    let cs = candidates(&v);
    assert_eq!(cs.len(), 1, "only the mover: {v:#}");
    let m = &c.movers[0];
    assert!((f(&cs[0]["motion"]["rate_arcsec_per_hour"]) - m.rate).abs() < 1.0);
    for d in cs[0]["detections"].as_array().unwrap() {
        assert!(c.hot.iter().all(|h| (f(&d["x"]) - h.0).hypot(f(&d["y"]) - h.1) > 3.0));
    }
    let defects = &v["sensor_defects"];
    assert_eq!(defects["evaluated"], true);
    let items = defects["items"].as_array().unwrap();
    assert!(items.iter().filter(|i| i["kind"] == "fixed_pixel").count() >= 2, "{defects:#}");
    let item = items
        .iter()
        .find(|i| i["sources"].as_array().unwrap().iter().any(|s| (f(&s["x"]) - 100.0).abs() < 1.0))
        .expect("the hot pixel is reported");
    assert_eq!(item["sources"].as_array().unwrap().len(), 4);
    assert!(item["evidence"].as_str().unwrap().contains("same pixel"));
    // Pointings are counted as pairs of exposures (4 exposures make 6 pairs), not as sources
    assert_eq!(defects["pairs_of_exposures"], 6);
    assert_eq!(defects["pairs_of_exposures_apart"], 6);
    assert!(defects["reason"].as_str().unwrap().starts_with("6 of the 6 pairs of exposures"), "{defects:#}");
}

/// Aligned exposures: no sensor information. The hot pixel is fixed in the sky; and the report does not pretend it knows.
#[test]
fn in_aligned_exposures_the_sensor_cannot_be_told_from_the_sky_and_it_says_so() {
    let dir = scratch("aligned");
    let mut c = Case::new("aligned", 14, 4, (150.0, 2.0)).mover(6.0, 200.0, 60.0);
    c.hot = vec![(100.0, 70.0, 600.0)];
    let files = c.write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 0, "{v:#}");
    assert_eq!(v["sensor_defects"]["evaluated"], false);
    assert!(v["sensor_defects"]["reason"].as_str().unwrap().contains("cannot be told"));
    assert_eq!(candidates(&v).len(), 1);
    assert!(v["sources"]["fixed_in_sky"].as_u64().unwrap() >= 30);
}

#[test]
fn a_missing_detection_is_a_gap_and_never_an_absence() {
    let dir = scratch("gap");
    let mut c = Case::new("gap", 15, 5, (150.0, 2.0)).mover(5.0, 75.0, 60.0);
    c.movers[0].missing = vec![2];
    let files = c.write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 0);
    let cs = candidates(&v);
    assert_eq!(cs.len(), 1, "{v:#}");
    assert_eq!(cs[0]["exposures_in_track"], 4);
    let missing = cs[0]["missing"].as_array().unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0]["exposure"], 3);
    let why = missing[0]["why"].as_str().unwrap();
    assert!(why.contains("does not mean that nothing is there"), "{why}");
    // With only 3 exposures, a missing one leaves two points, and two points are always a line: no track
    let mut c3 = Case::new("gap3", 15, 3, (150.0, 2.0)).mover(5.0, 75.0, 60.0);
    c3.movers[0].missing = vec![1];
    let (code, v) = json(&c3.write(&dir), &[]);
    assert_eq!((code, candidates(&v).len()), (0, 0));
}

#[test]
fn the_exposures_may_cross_midnight_and_ra_zero() {
    let dir = scratch("ra0");
    let mut c = Case::new("ra0", 16, 4, (0.01, 30.0)).mover(6.0, 300.0, 60.0);
    c.start = T0 + 20.0 * 3600.0 + 1200.0; // 2026-03-14T23:20:00Z
    c.step = 1200.0;
    let files = c.write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 0, "{v:#}");
    let cs = candidates(&v);
    assert_eq!(cs.len(), 1, "{v:#}");
    let utcs: Vec<&str> = cs[0]["detections"].as_array().unwrap().iter().map(|d| d["utc"].as_str().unwrap()).collect();
    assert_eq!((utcs[0], utcs[3]), ("2026-03-14T23:20:15.000Z", "2026-03-15T00:20:15.000Z"));
    let m = &cs[0]["motion"];
    assert!(
        (f(&m["rate_arcsec_per_hour"]) - c.movers[0].rate).abs() < 1.5
            && pa_diff(f(&m["position_angle_deg"]), 300.0) < 2.0,
        "{m:#}"
    );
    assert!(cs[0]["detections"].as_array().unwrap().iter().all(|d| (0.0..360.0).contains(&f(&d["ra_deg"]))));
}

#[test]
fn archive_midpoints_keep_the_track_and_conflicting_clocks_exclude_an_exposure() {
    let dir = scratch("archive");
    let case = Case::new("archive", 17, 5, (150.0, 2.0)).mover(5.0, 40.0, 60.0);
    let files = case.write(&dir);
    let first = json(&files, &[]).1;
    for (i, path) in files.iter().enumerate() {
        let mut bytes = std::fs::read(path).unwrap();
        let card = bytes.as_chunks_mut::<80>().0.iter_mut().find(|card| card.starts_with(b"DATE-OBS")).unwrap();
        let line = format!("DATE_OBS= '{}' / midpoint UTC", utc(case.mid(i)));
        card.copy_from_slice(format!("{line:<80}").as_bytes());
        std::fs::write(path, bytes).unwrap();
    }
    let (code, timed) = json(&files, &[]);
    assert_eq!(code, 0, "{timed:#}");
    for i in 0..files.len() {
        let time = &timed["exposures"][i]["time"];
        assert_eq!(time["source"], "DATE_OBS");
        assert_eq!(time["utc"], first["exposures"][i]["time"]["utc"]);
    }
    assert_eq!(candidates(&timed)[0]["motion"], candidates(&first)[0]["motion"]);
    let mut bytes = std::fs::read(&files[1]).unwrap();
    let card = bytes.as_chunks_mut::<80>().0.iter_mut().find(|card| card.starts_with(b"EXPTIME")).unwrap();
    card.copy_from_slice(format!("{:<80}", "MJD_OBS = 58516.69 / midpoint UTC").as_bytes());
    std::fs::write(&files[1], bytes).unwrap();
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 2);
    assert!(v["exposures"][1]["time"].is_null());
    assert!(v["exposures"][1]["no_time_because"].as_str().unwrap().contains("disagree"));
    assert_eq!(candidates(&v)[0]["exposures_in_track"], 4);
}

#[test]
fn an_exposure_without_a_date_is_not_used_for_tracks_unless_the_times_are_supplied_and_said_so() {
    let dir = scratch("dates");
    let mut c = Case::new("dates", 17, 5, (150.0, 2.0)).mover(5.0, 40.0, 60.0);
    c.no_date = vec![1];
    let files = c.write(&dir);
    let (code, v) = json(&files, &[]);
    assert_eq!(code, 2, "an exposure that could not be used is a partial result: {v:#}");
    assert_eq!(candidates(&v)[0]["exposures_in_track"], 4);
    assert!(v["exposures"][1]["no_time_because"].as_str().unwrap().contains("no date"));
    // Supplying the time (simulated)
    let times = dir.join("times.csv");
    std::fs::write(&times, format!("file,utc\n{}_2.fits,{}Z\n", "dates", utc(c.start + c.step))).unwrap();
    let (code, v) = json(&files, &["--times", times.to_str().unwrap()]);
    assert_eq!(code, 0, "{v:#}");
    assert_eq!(candidates(&v)[0]["exposures_in_track"], 5);
    assert_eq!(v["exposures"][1]["time"]["supplied_by_user"], true);
    assert_eq!(v["exposures"][0]["time"]["supplied_by_user"], false);
    // The report says how each time was taken (a header without EXPTIME says that the middle is not known)
    assert!(v["exposures"][0]["time"]["how"].as_str().unwrap().contains("half of EXPTIME"));
    // A time that matches no file is an error, not a silently undated exposure
    std::fs::write(&times, "file,utc\nnot_there.fits,2026-03-14T03:30:00Z\n").unwrap();
    let r = run(&args(&files, &["--times", times.to_str().unwrap()]));
    assert_eq!(r.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&r.stderr).contains("do not match any input file"));
    // Fewer than three dated exposures say nothing about a motion
    let few = Case::new("few", 18, 2, (150.0, 2.0)).mover(5.0, 40.0, 60.0).write(&dir);
    let (code, v) = json(&few, &[]);
    assert_eq!((code, candidates(&v).len()), (4, 0));
    assert!(v["incomplete"][0].as_str().unwrap().contains("at least 3"));
}

#[test]
fn two_movers_that_cross_are_not_given_an_identity() {
    let dir = scratch("crossing");
    let mut c = Case::new("crossing", 19, 5, (150.0, 2.0));
    for (pa, amp) in [(45.0, 60.0), (135.0, 60.0)] {
        c = c.mover(5.0, pa, amp);
    }
    // They meet in the middle exposure, half a pixel apart
    let k = 2;
    let (m0, m1) = (c.movers[0].clone(), c.movers[1].clone());
    let (a, b) = (c.truth(&m0, c.mid(k)), c.truth(&m1, c.mid(k)));
    let (ao, bo) = (c.base.sky_to_offsets(a.0, a.1), c.base.sky_to_offsets(b.0, b.1));
    let (dx, dy) = (ao.0 - bo.0 + 0.5, ao.1 - bo.1);
    c.movers[1].xi0 += dx;
    c.movers[1].eta0 += dy;
    let files = c.write(&dir);
    let (_, v) = json(&files, &[]);
    let cs = candidates(&v);
    assert!(!cs.is_empty(), "{v:#}");
    assert!(
        cs.iter().all(|c| c["ambiguity"]["ambiguous"] == true && c["identity"]["status"] == "track_ambiguous"),
        "{v:#}"
    );
}

/// Regression: a mover that crosses a fixed star was taken for that star (a real case, 128 Nemesis in WISE data).
#[test]
fn a_mover_over_a_fainter_fixed_star_is_not_taken_for_the_star() {
    let dir = scratch("over");
    let mut c = Case::new("over", 31, 4, (150.0, 2.0)).mover(6.0, 100.0, 90.0);
    let (ra, dec) = c.truth(&c.movers[0].clone(), c.mid(2));
    c.stars.push((ra, dec, 12.0));
    let (_, v) = json(&c.write(&dir), &[]);
    let cs = candidates(&v);
    assert_eq!(cs.len(), 1, "{v:#}");
    assert_eq!(cs[0]["exposures_in_track"], 4, "{:#}", cs[0]["missing"]);
}

#[test]
fn ephemerides_are_compared_with_two_epochs_the_same_observer_and_never_with_one_coincidence() {
    let dir = scratch("eph");
    let mut c = Case::new("sat", 21, 4, (150.0, 2.0));
    c.step = 120.0;
    c.exposure = 10.0;
    let c = c.mover(6.0, 40.0, 60.0);
    let m = c.movers[0].clone();
    let files = c.write(&dir);
    let table = |observer: &str, kind: &str, name: &str, dec_shift: f64, from: f64| {
        // `from`: the seconds from which the body leaves the track by 0.05 degrees
        let mut t = format!(
            "# observer: {observer}\n# kind: {kind}\n# source: simulated by this test\nname,utc,ra_deg,dec_deg\n"
        );
        let mut s = -60.0;
        while s <= 3.0 * 120.0 + 60.0 {
            let (ra, dec) = c.truth(&m, c.start + s);
            let off = dec_shift + if c.start + s >= from { 0.05 } else { 0.0 };
            t += &format!("{name},{}Z,{ra:.8},{:.8}\n", utc(c.start + s), dec + off);
            s += 30.0;
        }
        t
    };
    let eph = |name: &str, text: String| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.display().to_string()
    };
    let (code, v) = json(
        &files,
        &[
            "--observatory",
            "568",
            "--ephemeris",
            &eph("ok.csv", table("mpc:568", "artificial_satellite", "SAT-A", 0.0, f64::MAX)),
        ],
    );
    assert_eq!(code, 0, "{v:#}");
    let id = &candidates(&v)[0]["identity"];
    assert_eq!(id["status"], "matched", "{id:#}");
    assert!(
        id["text"].as_str().unwrap().contains("SAT-A") && id["text"].as_str().unwrap().contains("artificial satellite")
    );
    assert_eq!(id["citations"][0], dir.join("ok.csv").display().to_string());
    // Another observer: a satellite cannot be compared
    let (_, v) = json(
        &files,
        &[
            "--observatory",
            "568",
            "--ephemeris",
            &eph("geo.csv", table("geocentre", "artificial_satellite", "SAT-A", 0.0, f64::MAX)),
        ],
    );
    let k = &candidates(&v)[0]["known_data"]["contrasts"][0];
    assert_eq!(k["verdict"], "not_evaluable", "{k:#}");
    assert_eq!(candidates(&v)[0]["identity"]["status"], "not_evaluated");
    // An observer that is not stated
    let (_, v) = json(
        &files,
        &[
            "--observatory",
            "568",
            "--ephemeris",
            &eph("unk.csv", table("unknown", "artificial_satellite", "SAT-A", 0.0, f64::MAX)),
        ],
    );
    assert_eq!(candidates(&v)[0]["known_data"]["contrasts"][0]["verdict"], "not_evaluable");
    // The same body in an ephemeris that agrees at the first epoch only: one coincidence is not an identification
    let (_, v) = json(
        &files,
        &[
            "--observatory",
            "568",
            "--ephemeris",
            &eph("one.csv", table("mpc:568", "artificial_satellite", "SAT-A", 0.0, c.start + 60.0)),
        ],
    );
    let id = &candidates(&v)[0]["identity"];
    assert_eq!(id["status"], "one_epoch_only", "{id:#}");
    // Two bodies that follow the track: ambiguous, and no name
    let both = table("mpc:568", "artificial_satellite", "SAT-A", 0.0, f64::MAX)
        + &table("mpc:568", "artificial_satellite", "SAT-B", 0.0003, f64::MAX)
            .lines()
            .skip(4)
            .collect::<Vec<_>>()
            .join("\n");
    let (_, v) = json(&files, &["--observatory", "568", "--ephemeris", &eph("two.csv", both + "\n")]);
    assert_eq!(candidates(&v)[0]["identity"]["status"], "ambiguous");
    // A minor body is a different class from a satellite and is said so
    let (_, v) = json(
        &files,
        &[
            "--observatory",
            "568",
            "--ephemeris",
            &eph("mb.csv", table("mpc:568", "minor_body", "(1) Ceres", 0.0, f64::MAX)),
        ],
    );
    let text = candidates(&v)[0]["identity"]["text"].as_str().unwrap().to_string();
    assert!(text.contains("minor body") && !text.contains("artificial satellite"), "{text}");
    assert_eq!(candidates(&v)[0]["identity"]["status"], "matched");
    // The text says whose data these are and does not call them published: the program cannot know
    assert!(
        text.contains("simulated by this test") && text.contains("cannot tell whether those data are published"),
        "{text}"
    );
    assert!(!text.contains("comparison with published data"), "{text}");
    // A minor body whose observer is not stated, or is another place, is compatible in position, not matched
    for observer in ["unknown", "geocentre"] {
        let (code, v) = json(
            &files,
            &[
                "--observatory",
                "568",
                "--ephemeris",
                &eph("mb2.csv", table(observer, "minor_body", "(1) Ceres", 0.0, f64::MAX)),
            ],
        );
        assert_eq!(code, 0, "{v:#}");
        let id = &candidates(&v)[0]["identity"];
        assert_eq!(id["status"], "positionally_compatible", "{observer}: {id:#}");
        assert!(id["text"].as_str().unwrap().contains("not a confirmation"), "{id:#}");
        assert_eq!(candidates(&v)[0]["known_data"]["contrasts"][0]["verdict"], "agrees");
    }
    // --site and --observatory both name the place of the camera: giving both is refused, not resolved silently
    let r = run(&args(&files, &["--observatory", "568", "--site", "28.3,-16.5,2400"]));
    assert!(!r.status.success() && String::from_utf8_lossy(&r.stderr).contains("cannot be used with"));
    // A bad file is refused with its reason
    let r = run(&args(
        &files,
        &["--ephemeris", &eph("bad.csv", "name,utc,ra_deg,dec_deg\nX,2026-03-14T03:00:00Z,400,0\n".into())],
    ));
    assert_eq!(r.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&r.stderr).contains("out of range"));
}

#[test]
fn outputs_are_written_valid_and_never_over_an_input() {
    let dir = scratch("outputs");
    let c = Case::new("out", 22, 4, (150.0, 2.0)).mover(6.0, 33.0, 60.0);
    let files = c.write(&dir);
    let before: Vec<_> = files.iter().map(|f| sha(f)).collect();
    let (csv, gif, report) = (dir.join("c.csv"), dir.join("a.gif"), dir.join("r.json"));
    let r = run(&args(
        &files,
        &[
            "--control-trials",
            "0",
            "--candidates",
            csv.to_str().unwrap(),
            "--animation",
            gif.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ],
    ));
    assert_eq!(r.status.code(), Some(0), "{}", String::from_utf8_lossy(&r.stderr));
    // The CSV: one row for each exposure, with its date
    let mut rd = csv::Reader::from_path(&csv).unwrap();
    let rows: Vec<csv::StringRecord> = rd.records().map(|r| r.unwrap()).collect();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| &r[1] == "pending_review" && r[4].ends_with('Z')));
    // The GIF: a header, four images, a trailer, and the size of the sky it shows
    let bytes = std::fs::read(&gif).unwrap();
    assert_eq!(&bytes[..6], b"GIF89a");
    assert_eq!(*bytes.last().unwrap(), 0x3B);
    // Walk the blocks: the application extension, then (control, image) for each exposure
    let (mut at, mut images) = (13 + 768, 0);
    while bytes[at] != 0x3B {
        match bytes[at] {
            0x21 => {
                at += 2;
                while bytes[at] != 0 {
                    at += bytes[at] as usize + 1;
                }
                at += 1;
            }
            0x2C => {
                images += 1;
                at += 11;
                while bytes[at] != 0 {
                    at += bytes[at] as usize + 1;
                }
                at += 1;
            }
            b => panic!("block {b:#x} at {at}"),
        }
    }
    assert_eq!(images, 4);
    let (w, h) = (u16::from_le_bytes([bytes[6], bytes[7]]), u16::from_le_bytes([bytes[8], bytes[9]]));
    assert!(w >= 64 && h >= 64 && w <= 640 && h <= 640, "{w}x{h}");
    let v: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(v["schema"], "astrocrab.moving");
    // The animation of one candidate
    let one = dir.join("one.gif");
    let r = run(&args(
        &files,
        &["--control-trials", "0", "--animation", one.to_str().unwrap(), "--animation-candidate", "1"],
    ));
    assert_eq!(r.status.code(), Some(0));
    let cut = std::fs::read(&one).unwrap();
    assert!(u16::from_le_bytes([cut[6], cut[7]]) >= 64);
    // Nothing over an input, even with another name for it
    for target in [files[0].clone(), format!("{}/link.json", dir.display())] {
        if target.ends_with("link.json") {
            alias(&files[1], &target);
        }
        for flag in ["--report", "--candidates", "--animation"] {
            let r = run(&args(&files, &["--control-trials", "0", flag, &target]));
            assert_eq!(r.status.code(), Some(1), "{flag} {target}");
        }
    }
    let times = dir.join("t.csv");
    std::fs::write(&times, "file,utc\n").unwrap();
    assert_eq!(
        run(&args(&files, &["--times", times.to_str().unwrap(), "--report", times.to_str().unwrap()])).status.code(),
        Some(1)
    );
    let r = run(&args(&files, &["--report", report.to_str().unwrap(), "--candidates", report.to_str().unwrap()]));
    assert_eq!(r.status.code(), Some(1));
    assert_eq!(before, files.iter().map(|f| sha(f)).collect::<Vec<_>>());
}

#[test]
fn bad_input_is_refused_with_a_reason_and_a_file_given_twice_counts_once() {
    let dir = scratch("bad");
    let files = Case::new("bad", 23, 3, (150.0, 2.0)).mover(6.0, 33.0, 60.0).write(&dir);
    let r = run(&args(&[files[0].clone(), files[0].clone(), files[1].clone()], &[]));
    assert_eq!(r.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&r.stderr).contains("given twice"));
    let r = run(&args(&[format!("{}/nothing.fits", dir.display())], &[]));
    assert_eq!(r.status.code(), Some(1));
    // A file that is not FITS is said, and the others still run
    let junk = dir.join("junk.fits");
    std::fs::write(&junk, "not fits").unwrap();
    let mut all = files.clone();
    all.push(junk.display().to_string());
    let (code, v) = json(&all, &[]);
    assert_eq!(code, 2, "{v:#}");
    assert_eq!(v["not_used"].as_array().unwrap().len(), 1);
    assert_eq!(candidates(&v).len(), 1);
}

#[test]
fn it_works_locally_with_no_catalogue_no_network_and_a_bare_home() {
    let dir = scratch("local");
    let files = Case::new("loc", 24, 4, (150.0, 2.0)).mover(6.0, 33.0, 60.0).write(&dir);
    let mut a = args(&files, &["--json", "--control-trials", "1"]);
    a.insert(0, "moving".into());
    let r = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(&a)
        .env_clear()
        .env("HOME", &dir)
        .env("ASTROCRAB_DATA", &dir)
        .env("http_proxy", "http://127.0.0.1:9")
        .env("https_proxy", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(0), "{}", String::from_utf8_lossy(&r.stderr));
    let v: Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(candidates(&v).len(), 1);
    assert_eq!(v["chance_control"]["trials"], 1);
}

#[test]
fn the_online_comparison_needs_an_observer_and_does_not_invent_one() {
    let dir = scratch("online");
    let files = Case::new("on", 25, 4, (150.0, 2.0)).mover(6.0, 33.0, 60.0).write(&dir);
    // The image says nothing about where it was taken: the services are not asked, and the report says why
    let (code, v) = json(&files, &["--online"]);
    assert_eq!(code, 2, "{v:#}");
    let why = v["incomplete"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect::<Vec<_>>().join(" ");
    assert!(why.contains("observer") && why.contains("never assumed"), "{why}");
    assert_eq!(candidates(&v)[0]["identity"]["status"], "not_evaluated");
}

#[test]
fn help_is_in_english_and_lists_the_options() {
    let r = Command::new(env!("CARGO_BIN_EXE_astrocrab")).args(["moving", "--help"]).output().unwrap();
    let t = String::from_utf8(r.stdout).unwrap();
    for w in [
        "--ephemeris",
        "--online",
        "--candidates",
        "--animation",
        "--times",
        "--observatory",
        "--tolerance",
        "--max-rate",
    ] {
        assert!(t.contains(w), "{w}");
    }
}
