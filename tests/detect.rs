//! `detect` as a program, on images made here with a fixed seed.
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Output};

const SKY: f64 = 100.0;
const NOISE: f64 = 5.0;
/// Width of the stars (sigma), in pixels
const STAR: f64 = 1.6;

struct Image {
    width: usize,
    height: usize,
    v: Vec<f32>,
}

/// Sky with noise, always the same for each size.
fn sky(width: usize, height: usize) -> Image {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut even = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut noise = || (0..12).map(|_| even()).sum::<f64>() - 6.0;
    let v = (0..width * height).map(|_| (SKY + NOISE * noise()) as f32).collect();
    Image { width, height, v }
}

impl Image {
    /// Adds a star; the centre of the first pixel is (1, 1).
    fn star(mut self, x: f64, y: f64, flux: f64) -> Self {
        for (i, v) in self.v.iter_mut().enumerate() {
            let (dx, dy) = ((i % self.width) as f64 + 1.0 - x, (i / self.width) as f64 + 1.0 - y);
            let r2 = (dx * dx + dy * dy) / (STAR * STAR);
            *v += (flux * (-0.5 * r2).exp() / (2.0 * std::f64::consts::PI * STAR * STAR)) as f32;
        }
        self
    }

    /// Bright stars in a grid, so that the program knows how a star is.
    fn with_stars(mut self) -> Self {
        for k in 0..12 {
            self = self.star(30.3 + 40.0 * (k % 6) as f64, 30.7 + 200.0 * (k / 6) as f64, 9000.0);
        }
        self
    }

    fn set(mut self, inside: impl Fn(usize, usize) -> bool, to: f32) -> Self {
        let w = self.width;
        self.v.iter_mut().enumerate().filter(|(i, _)| inside(i % w + 1, i / w + 1)).for_each(|(_, v)| *v = to);
        self
    }

    fn part(&self, first: bool, axes: &[usize], more: &[&str]) -> Vec<u8> {
        let mut cards = vec![if first { "SIMPLE  = T".into() } else { "XTENSION= 'IMAGE   '".into() }];
        cards.push("BITPIX  = -32".to_string());
        cards.push(format!("NAXIS   = {}", axes.len()));
        cards.extend(axes.iter().enumerate().map(|(i, n)| format!("NAXIS{:<3}= {n}", i + 1)));
        cards.extend(more.iter().map(|c| c.to_string()));
        cards.push("END".into());
        let mut out: Vec<u8> = cards.iter().flat_map(|c| format!("{c:<80}").into_bytes()).collect();
        out.resize(out.len().next_multiple_of(2880), b' ');
        let pixels = if axes.is_empty() { 0 } else { axes.iter().product::<usize>() };
        out.extend(self.v.iter().cycle().take(pixels).flat_map(|v| v.to_be_bytes()));
        out.resize(out.len().next_multiple_of(2880), 0);
        out
    }

    fn file(&self, more: &[&str]) -> Vec<u8> {
        self.part(true, &[self.width, self.height], more)
    }
}

const WCS: [&str; 8] = [
    "CTYPE1  = 'RA---TAN'",
    "CTYPE2  = 'DEC--TAN'",
    "CRVAL1  = 150.0",
    "CRVAL2  = 2.0",
    "CRPIX1  = 150.0",
    "CRPIX2  = 150.0",
    "CDELT1  = -0.0002777777777778",
    "CDELT2  = 0.0002777777777778",
];

fn run(name: &str, file: &[u8], options: &[&str]) -> Output {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("detect");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.fits"));
    std::fs::write(&path, file).unwrap();
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(["detect", path.to_str().unwrap()])
        .args(options)
        // It must not even open the base.
        .env("ASTROCRAB_DATA", folder.join("nothing"))
        .output()
        .unwrap()
}

type Row = HashMap<String, String>;

fn table(o: &Output) -> Vec<Row> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut r = csv::Reader::from_reader(&o.stdout[..]);
    r.deserialize().map(|r| r.unwrap()).collect()
}

fn sources(name: &str, image: &Image, more: &[&str]) -> Vec<Row> {
    table(&run(name, &image.file(more), &[]))
}

fn n(r: &Row, key: &str) -> f64 {
    r[key].parse().unwrap_or_else(|_| panic!("{key}: {:?}", r[key]))
}

fn near(rows: &[Row], x: f64, y: f64, radius: f64) -> Vec<&Row> {
    rows.iter().filter(|r| (n(r, "x") - x).hypot(n(r, "y") - y) < radius).collect()
}

fn has(r: &Row, flag: &str) -> bool {
    r["flags"].split(' ').any(|f| f == flag)
}

fn failure(name: &str, file: &[u8]) -> String {
    let o = run(name, file, &[]);
    assert_eq!(o.status.code(), Some(1), "{name}");
    assert!(o.stdout.is_empty(), "{name}: a failure must not look like an empty table");
    String::from_utf8(o.stderr).unwrap()
}

#[test]
fn a_star_between_pixels_is_measured() {
    let (x, y, flux) = (150.37, 121.81, 4000.0);
    let rows = sources("star", &sky(300, 300).with_stars().star(x, y, flux), &WCS);
    assert_eq!(rows.len(), 13, "and nothing else: {rows:?}");
    let r = near(&rows, x, y, 1.0)[0];
    assert!((n(r, "x") - x).hypot(n(r, "y") - y) < 4.0 * n(r, "error_pixels"), "{r:?}");
    assert!((n(r, "flux") - flux).abs() < 4.0 * n(r, "flux_error"), "{r:?}");
    // The best that anyone could do is the width over the signal to noise.
    let best = STAR / (flux / (2.0 * std::f64::consts::PI.sqrt() * STAR * NOISE));
    assert!((0.9..2.5).contains(&(n(r, "error_pixels") / best)), "{r:?}");
    assert!((n(r, "fwhm_pixels") - 2.355 * STAR).abs() < 0.2 && n(r, "ellipticity") < 0.1, "{r:?}");
    assert_eq!(r["flags"], "");
    // The scale is one arcsecond, and east is to the left.
    assert!((n(r, "error_arcsec") / n(r, "error_pixels") - 1.0).abs() < 0.02);
    let ra = 150.0 - (n(r, "x") - 150.0) / 3600.0 / 2f64.to_radians().cos();
    assert!((n(r, "ra") - ra).abs() < 1e-6 && (n(r, "dec") - 2.0 - (n(r, "y") - 150.0) / 3600.0).abs() < 1e-6, "{r:?}");
    assert_eq!(r["mag"], "", "without a zero point there is no magnitude");
}

#[test]
fn the_width_of_the_stars_is_measured_or_given() {
    let said = |o: Output| String::from_utf8(o.stderr).unwrap();
    assert!(said(run("wide", &sky(300, 300).with_stars().file(&[]), &[])).contains("stars are 3.7"));
    // With a single one it cannot be known. The right width finds faint stars better than a wrong one.
    let faint = sky(300, 300).star(150.0, 150.0, 260.0).file(&[]);
    assert!(said(run("lonely", &faint, &[])).contains("--fwhm"));
    let snr = |w: &str| {
        n(
            &table(&run("lonely", &faint, &["--fwhm", w, "--threshold", "3"]))
                .iter()
                .find(|r| (n(r, "x") - 150.0).hypot(n(r, "y") - 150.0) < 3.0)
                .cloned()
                .unwrap(),
            "snr",
        )
    };
    assert!(snr("3.77") > snr("1.5") && snr("3.77") > snr("12"));
}

#[test]
fn a_zero_point_gives_magnitudes_and_the_gain_wider_errors() {
    let image = sky(300, 300).with_stars().star(150.0, 120.0, 4000.0);
    let error = |more: &[&str]| {
        let rows = sources(&format!("zero{}", more.len()), &image, more);
        let r = near(&rows, 150.0, 120.0, 1.0)[0].clone();
        (n(&r, "flux"), n(&r, "flux_error"), r["mag"].clone())
    };
    let (flux, plain, _) = error(&[]);
    let (_, wider, mag) = error(&["MAGZP   = 25.0", "GAIN    = 0.5"]);
    assert!((mag.parse::<f64>().unwrap() - (25.0 - 2.5 * flux.log10())).abs() < 0.001);
    assert!(wider * wider > plain * plain + flux / 0.5 * 0.9, "{plain} {wider}");
}

#[test]
fn close_pairs_split_and_closer_ones_do_not() {
    let base = sky(300, 300).with_stars();
    let pair = base
        .star(120.2, 120.4, 6000.0)
        .star(126.4, 120.9, 4000.0)
        .star(200.0, 150.0, 6000.0)
        .star(201.2, 150.0, 6000.0);
    let rows = sources("pairs", &pair, &[]);
    let (a, b) = (near(&rows, 120.2, 120.4, 0.5), near(&rows, 126.4, 120.9, 0.5));
    assert!(a.len() == 1 && b.len() == 1, "{rows:?}");
    assert!(has(a[0], "blended") && has(b[0], "blended"));
    assert!((n(a[0], "flux") / 6000.0 - 1.0).abs() < 0.1 && (n(b[0], "flux") / 4000.0 - 1.0).abs() < 0.1);
    let one = near(&rows, 200.6, 150.0, 3.0);
    assert!(one.len() == 1 && !has(one[0], "blended"), "{one:?}");
}

#[test]
fn what_may_be_wrong_is_marked_and_not_removed() {
    let hole = |x: usize, y: usize| x == 120 && (118..=122).contains(&y);
    let image = sky(300, 300)
        .with_stars()
        .star(1.5, 150.0, 5000.0)
        .star(121.0, 120.0, 6000.0)
        .star(200.0, 120.0, 90_000.0)
        .set(hole, f32::NAN)
        .set(|x, y| (x, y) == (160, 160), 900.0)
        .set(|x, y| y == 180 && (60..180).contains(&x), 260.0);
    let top = Image { v: image.v.iter().map(|v| if *v > 2000.0 { 2000.0 } else { *v }).collect(), ..image };
    let rows = sources("flags", &top, &[]);
    let one = |x: f64, y: f64, flag: &str| {
        let found = near(&rows, x, y, 1.5);
        assert!(found.len() == 1 && has(found[0], flag), "{flag}: {found:?}");
    };
    one(1.5, 150.0, "edge");
    one(121.0, 120.0, "bad_pixels");
    one(200.0, 120.0, "saturated");
    one(160.0, 160.0, "cosmic_ray");
    let trail: Vec<_> = rows.iter().filter(|r| (n(r, "y") - 180.0).abs() < 2.0).collect();
    assert!(!trail.is_empty() && trail.iter().all(|r| has(r, "trail")), "{trail:?}");
    assert_eq!(rows.iter().filter(|r| r["flags"].is_empty()).count(), 12, "the normal stars have no marks");
    // The header can say where the detector is full.
    let rows = sources("full", &sky(300, 300).with_stars(), &["SATURATE= 500.0"]);
    assert!(rows.len() == 12 && rows.iter().all(|r| has(r, "saturated")), "{rows:?}");
}

#[test]
fn a_steep_sky_and_a_padded_image_are_no_sources() {
    let mut image = sky(400, 400).with_stars();
    for (i, v) in image.v.iter_mut().enumerate() {
        *v += (i % 400) as f32 * 0.5;
    }
    assert_eq!(sources("slope", &image, &[]).len(), 12);
    // Zeros where there is no image, as many programs leave.
    let image = sky(400, 400).with_stars().set(|x, y| x + y > 520, 0.0);
    let o = run("padded", &image.file(&[]), &[]);
    let rows = table(&o);
    assert_eq!(near(&rows, 30.3, 30.7, 1.0).len(), 1);
    assert!(rows.iter().filter(|r| r["flags"].is_empty()).count() <= 12, "{rows:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("filled with 0"));
}

#[test]
fn without_noise_or_data_it_fails_and_says_why() {
    let flat = |v: f32| Image { width: 200, height: 200, v: vec![v; 40_000] };
    assert!(failure("constant", &flat(7.0).file(&[])).contains("equal"));
    assert!(failure("empty", &flat(f32::NAN).file(&[])).contains("no pixel of the image has data"));
    let photons = flat(0.0).set(|x, y| (x * 31 + y * 17) % 97 == 0, 1.0);
    assert!(failure("photons", &photons.file(&[])).contains("equal"));
    let whole = sky(300, 300).file(&[]);
    failure("cut", &whole[..200_000]);
    failure("text", b"this is not an image");
    assert!(failure("line", &sky(500, 1).part(true, &[500], &[])).contains("single axis"));
    assert!(failure("header", &sky(1, 1).part(true, &[], &[])).contains("no images"));
}

#[test]
fn narrow_and_tiny_images_do_not_break_it() {
    for (w, h) in [(1, 700), (700, 1), (3, 5), (64, 2), (33, 129)] {
        table(&run(&format!("size{w}x{h}"), &sky(w, h).file(&[]), &[]));
    }
}

#[test]
fn it_says_which_part_and_which_plane_it_reads() {
    let image = sky(300, 300).with_stars();
    let other = sky(200, 200);
    let mut file = image.part(true, &[], &[]);
    file.extend(image.part(false, &[300, 300], &WCS));
    file.extend(other.part(false, &[200, 200], &[]));
    let o = run("parts", &file, &[]);
    let text = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(table(&o).len() == 12 && text.contains("in part 1") && text.contains("2 images"), "{text}");
    let o = run("parts", &file, &["--part", "2"]);
    assert!(table(&o).is_empty() && String::from_utf8_lossy(&o.stderr).contains("in part 2"));
    assert_eq!(run("parts", &file, &["--part", "7"]).status.code(), Some(1));
    let o = run("cube", &image.part(true, &[300, 300, 2], &[]), &[]);
    assert!(table(&o).len() == 12 && String::from_utf8_lossy(&o.stderr).contains("2 planes"));
}

#[test]
fn without_a_place_in_the_sky_there_are_still_pixels() {
    let image = sky(300, 300).with_stars();
    for (name, more) in
        [("none", &[][..]), ("other", &["CTYPE1  = 'RA---ZEA'", "CTYPE2  = 'DEC--ZEA'"]), ("half", &WCS[..3])]
    {
        let o = run(&format!("wcs_{name}"), &image.file(more), &[]);
        let rows = table(&o);
        assert!(rows.len() == 12 && rows.iter().all(|r| r["ra"].is_empty() && r["error_arcsec"].is_empty()), "{name}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("no positions in the sky"), "{name}");
    }
}

#[test]
fn the_threads_do_not_change_a_byte() {
    let mut image = sky(700, 900);
    for k in 0..300u32 {
        let (x, y) = ((k * 7919 % 7000) as f64 / 10.0, (k * 104_729 % 9000) as f64 / 10.0);
        image = image.star(x, y, 300.0 + (k * k % 9000) as f64);
    }
    // One that crosses many strips.
    let file = image.set(|x, _| x == 350, 400.0).file(&WCS);
    let one = run("threads", &file, &["--threads", "1"]);
    assert!(table(&one).len() > 200);
    for threads in ["2", "8", "33"] {
        assert_eq!(one.stdout, run("threads", &file, &["--threads", threads]).stdout, "{threads} threads");
    }
}

#[test]
fn json_and_the_table_say_the_same() {
    let file = sky(300, 300).with_stars().star(122.0, 111.0, 5000.0).star(126.5, 111.0, 5000.0).file(&WCS);
    let rows = table(&run("json", &file, &[]));
    let o = run("json", &file, &["--json"]);
    let lines: Vec<serde_json::Value> =
        std::str::from_utf8(&o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), lines.len());
    for (r, l) in rows.iter().zip(&lines) {
        assert_eq!(r["name"], l["name"].as_str().unwrap());
        for key in ["ra", "dec", "error_arcsec", "x", "y", "flux", "snr", "fwhm_pixels"] {
            assert_eq!(n(r, key), l[key].as_f64().unwrap(), "{key}");
        }
        let words: Vec<&str> = l["flags"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert_eq!(r["flags"], words.join(" "));
        assert!(l["mag"].is_null());
    }
}

#[test]
fn the_threshold_and_the_size_leave_out_the_faint() {
    let file = sky(300, 300).with_stars().star(150.0, 120.0, 330.0).file(&[]);
    let count = |options: &[&str]| table(&run("limits", &file, options)).len();
    assert_eq!((count(&[]), count(&["--threshold", "30"]), count(&["--min-size", "120"])), (13, 12, 12));
    assert!(table(&run("limits", &file, &[])).iter().all(|r| n(r, "snr") >= 5.0));
}

const OFF: &str = " left out: the level";

fn said(o: &Output) -> String {
    assert!(o.status.success());
    let text = String::from_utf8_lossy(&o.stderr).into_owned();
    text.lines().filter(|l| l.contains(OFF)).collect::<Vec<_>>().join("; ")
}

#[test]
fn lines_at_the_border_with_their_own_level_are_no_sources() {
    // Of each side: how much the lines rise or fall, in times the noise, from the border on.
    let cases: [(&str, [f64; 3], &str); 4] = [
        ("top", [11.5, 6.1, 1.9], "last 3 rows were"),
        ("bottom", [23.0, 1.5, 0.0], "first 2 rows were"),
        ("left", [-17.0, 0.0, 0.0], "first column was"),
        ("right", [3.0, 0.0, 0.0], "last column was"),
    ];
    for (side, levels, lines) in cases {
        let mut i = sky(300, 400).star(150.0, 200.0, 5000.0).star(150.0, 396.0, 5000.0).star(5.0, 90.0, 5000.0);
        for (k, v) in i.v.iter_mut().enumerate() {
            let (x, y) = (k % 300, k / 300);
            let from = match side {
                "top" => 399 - y,
                "bottom" => y,
                "left" => x,
                _ => 299 - x,
            };
            *v += (levels.get(from).unwrap_or(&0.0) * NOISE) as f32;
        }
        let o = run(&format!("border_{side}"), &i.file(&[]), &[]);
        assert!(said(&o).starts_with(&format!("note: the {lines} left out")), "{side}: {}", said(&o));
        let t = table(&o);
        assert_eq!(t.len(), 3, "{side}: {t:?}");
        for (x, y) in [(150.0, 200.0), (150.0, 396.0), (5.0, 90.0)] {
            assert_eq!(near(&t, x, y, 0.5).len(), 1, "{side}: {x} {y}");
        }
    }
}

#[test]
fn light_at_the_border_does_not_take_the_line_with_it() {
    let add = |mut i: Image, light: &dyn Fn(f64, f64) -> f64| {
        i.v.iter_mut().enumerate().for_each(|(k, v)| *v += light((k % i.width) as f64, (k / i.width) as f64) as f32);
        i
    };
    let mut crowded = sky(400, 400);
    for k in 0..900 {
        // Half of them within 8 pixels of the top.
        let (x, y) = ((k * 137 % 4000) as f64 / 10.0, (k * 89 % 4000) as f64 / 10.0);
        crowded = crowded.star(x, if k % 2 == 0 { y } else { 393.0 + y / 50.0 }, 300.0 + (k % 7) as f64 * 700.0);
    }
    let glow = |x0: f64, wide: f64, high: f64| {
        move |x: f64, y: f64| high * (-(((x - x0) / wide).powi(2) + ((y - 402.0) / wide).powi(2)).sqrt()).exp()
    };
    let cases = [
        ("nothing", sky(400, 400)),
        ("star", sky(400, 400).star(200.0, 399.5, 3e6)),
        ("galaxy", add(sky(400, 400), &glow(200.0, 40.0, 2000.0))),
        ("nebula", add(sky(400, 400), &glow(100.0, 300.0, 500.0))),
        ("slope", add(sky(400, 400), &|x, y| 0.5 * y + 0.2 * x)),
        ("trail", add(sky(400, 400), &|x, y| if y > 397.0 && x < 280.0 { 100.0 } else { 0.0 })),
        ("crowded", crowded),
    ];
    for (name, i) in cases {
        assert_eq!(said(&run(&format!("light_{name}"), &i.file(&[]), &[])), "", "{name}");
    }
}

#[test]
fn a_bad_line_is_found_after_others_without_data() {
    let mut i = sky(300, 400);
    i.v[..5 * 300].fill(f32::NAN);
    i.v[5 * 300..6 * 300].iter_mut().for_each(|v| *v += 60.0);
    let o = run("border_after", &i.file(&[]), &[]);
    assert!(said(&o).starts_with("note: the first 6 rows were"), "{}", said(&o));
    assert_eq!(table(&o).len(), 0);
}

#[test]
fn sensitive_checks_a_compact_pair_and_keeps_isolated_stars_single() {
    let file =
        sky(300, 300).with_stars().star(100.1, 120.3, 850.).star(104.81, 120.3, 850.).star(145.0, 170., 850.).file(&[]);
    let one = run("sensitive", &file, &["--sensitive", "--threads", "1"]);
    let rows = table(&one);
    assert_eq!(one.stdout, run("sensitive", &file, &["--threads", "4", "--sensitive", "--threshold", "4.65"]).stdout);
    assert_eq!(near(&rows, 145., 170., 6.).len(), 1);
    assert_eq!(near(&rows, 102.45, 120.3, 6.).len(), 2);
    for x in [100.1, 104.81] {
        let pair = near(&rows, x, 120.3, 1.5);
        assert_eq!(pair.len(), 1);
        assert!(has(pair[0], "blended"));
    }
    let high = table(&run("sensitive", &file, &["--threshold", "100", "--sensitive"]));
    assert!(near(&high, 102.45, 120.3, 6.).is_empty());
}
