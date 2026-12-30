//! `astrocrab annotate` on the published image and on synthetic fields with a rotated WCS, crowds and neighbours. Nothing
//! here asks the network. The outputs are read back with parsers that are not the writers: an XML parser for the SVG, a
//! decoder of the PNG, the CSV rules of Siril and the syntax of the DS9 regions.
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SKY: &str = "site/sky.fits";
const TEXT: [u8; 3] = [245, 245, 245];
const PLAIN: [u8; 3] = [18, 18, 24];

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("annotate-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .arg("annotate")
        .args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> Output {
    let r = run(args);
    assert!(r.status.success(), "{args:?}: {}", String::from_utf8_lossy(&r.stderr));
    r
}

fn err(args: &[&str]) -> String {
    let r = run(args);
    assert_eq!(r.status.code(), Some(1), "{args:?} should fail: {}", String::from_utf8_lossy(&r.stdout));
    String::from_utf8_lossy(&r.stderr).to_string()
}

// ---------------------------------------------------------------------------------------------------------------------
// A WCS of our own, to tell where things must be without asking the program under test.

#[derive(Clone, Copy)]
struct Wcs {
    crval: (f64, f64),
    crpix: (f64, f64),
    cd: [[f64; 2]; 2],
}

impl Wcs {
    /// North up and east left when `flip` is false, turned by `turn` degrees.
    fn new(size: usize, arcsec: f64, turn: f64, flip: bool) -> Self {
        let (s, c) = turn.to_radians().sin_cos();
        let k = arcsec / 3600.0;
        // A rotation of the plane times the parity: east to the left, or to the right if flipped.
        let p = if flip { 1.0 } else { -1.0 };
        let cd = [[c * p * k, -s * k], [s * p * k, c * k]];
        Self { crval: (150.0, 2.0), crpix: (size as f64 / 2.0 + 0.5, size as f64 / 2.0 + 0.5), cd }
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

    fn to_pixel(self, ra: f64, dec: f64) -> (f64, f64) {
        let (a, d) = (ra.to_radians(), dec.to_radians());
        let (a0, d0) = (self.crval.0.to_radians(), self.crval.1.to_radians());
        let cosc = d0.sin() * d.sin() + d0.cos() * d.cos() * (a - a0).cos();
        let xi = (d.cos() * (a - a0).sin() / cosc).to_degrees();
        let eta = ((d0.cos() * d.sin() - d0.sin() * d.cos() * (a - a0).cos()) / cosc).to_degrees();
        let det = self.cd[0][0] * self.cd[1][1] - self.cd[0][1] * self.cd[1][0];
        let dx = (self.cd[1][1] * xi - self.cd[0][1] * eta) / det;
        let dy = (-self.cd[1][0] * xi + self.cd[0][0] * eta) / det;
        (dx + self.crpix.0, dy + self.crpix.1)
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

struct Star {
    x: f64,
    y: f64,
    amp: f64,
    sigma: f64,
}

fn star(x: f64, y: f64, amp: f64) -> Star {
    Star { x, y, amp, sigma: 1.7 }
}

/// A FITS file with noise of 1 around 100, the stars given, the cards given, and `holes` (x0, y0, x1, y1 in FITS pixels)
/// of NaN.
fn fits(
    dir: &Path,
    name: &str,
    size: usize,
    stars: &[Star],
    cards: &[String],
    holes: &[(usize, usize, usize, usize)],
) -> String {
    let mut seed = 987654321u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut pixels = vec![0f32; size * size];
    for v in pixels.iter_mut() {
        let (a, b) = (next(), next());
        *v = (100.0 + (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32;
    }
    for s in stars {
        let reach = (6.0 * s.sigma).ceil() as i64;
        for y in (s.y as i64 - reach).max(1)..=(s.y as i64 + reach).min(size as i64) {
            for x in (s.x as i64 - reach).max(1)..=(s.x as i64 + reach).min(size as i64) {
                let r2 = (x as f64 - s.x).powi(2) + (y as f64 - s.y).powi(2);
                pixels[(y as usize - 1) * size + x as usize - 1] +=
                    (s.amp * (-r2 / (2.0 * s.sigma * s.sigma)).exp()) as f32;
            }
        }
    }
    for &(x0, y0, x1, y1) in holes {
        for y in y0..=y1 {
            for x in x0..=x1 {
                pixels[(y - 1) * size + x - 1] = f32::NAN;
            }
        }
    }
    let mut header: Vec<String> = vec![
        "SIMPLE  =                    T".into(),
        "BITPIX  =                  -32".into(),
        "NAXIS   =                    2".into(),
        format!("NAXIS1  = {size:>20}"),
        format!("NAXIS2  = {size:>20}"),
    ];
    header.extend(cards.iter().cloned());
    header.push("END".into());
    let mut bytes = vec![];
    for card in &header {
        bytes.extend(format!("{card:<80}").bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(b' ');
    }
    for v in &pixels {
        bytes.extend(v.to_be_bytes());
    }
    while bytes.len() % 2880 != 0 {
        bytes.push(0);
    }
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.display().to_string()
}

// ---------------------------------------------------------------------------------------------------------------------
// Readers of what was written

struct Png {
    width: usize,
    height: usize,
    points: Vec<[u8; 3]>,
}

fn png(path: &Path) -> Png {
    let b = std::fs::read(path).unwrap();
    assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
    let (mut at, mut data, mut size) = (8, vec![], (0, 0));
    while at < b.len() {
        let len = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let name = &b[at + 4..at + 8];
        let body = &b[at + 8..at + 8 + len];
        if name == b"IHDR" {
            size = (
                u32::from_be_bytes(body[..4].try_into().unwrap()) as usize,
                u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize,
            );
            assert_eq!(&body[8..], &[8, 2, 0, 0, 0]);
        } else if name == b"IDAT" {
            data.extend_from_slice(body);
        }
        at += 12 + len;
    }
    let mut raw = vec![];
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&data[..]), &mut raw).unwrap();
    let (w, h) = size;
    let mut above = vec![0u8; w * 3];
    let mut points = vec![];
    for row in raw.chunks(w * 3 + 1) {
        assert_eq!(row[0], 2, "the encoder keeps each row as the difference from the one above");
        above.iter_mut().zip(&row[1..]).for_each(|(a, d)| *a = a.wrapping_add(*d));
        points.extend(above.chunks(3).map(|p| [p[0], p[1], p[2]]));
    }
    Png { width: w, height: h, points }
}

impl Png {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.points[y * self.width + x]
    }

    /// Centre of what is drawn over a plain background, weighted by how much of the point is the line, inside a square
    /// around a point, and the weight
    fn centroid(&self, background: [u8; 3], cx: f64, cy: f64, half: f64) -> Option<(f64, f64, f64)> {
        let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
        for y in ((cy - half).floor().max(0.0) as usize)..=((cy + half).ceil() as usize).min(self.height - 1) {
            for x in ((cx - half).floor().max(0.0) as usize)..=((cx + half).ceil() as usize).min(self.width - 1) {
                // The white of the letters is not the colour of a line
                let p = self.at(x, y);
                let w = if p[0] > 150 { 0.0 } else { (p[1] as f64 - background[1] as f64).max(0.0) };
                sx += w * (x as f64 + 0.5);
                sy += w * (y as f64 + 0.5);
                n += w;
            }
        }
        (n > 0.0).then_some((sx / n, sy / n, n))
    }

    fn count_in(&self, colour: [u8; 3], x: f64, y: f64, w: f64, h: f64) -> usize {
        let mut n = 0;
        for j in (y as usize)..((y + h) as usize).min(self.height) {
            for i in (x as usize)..((x + w) as usize).min(self.width) {
                n += (self.at(i, j) == colour) as usize;
            }
        }
        n
    }
}

type Rows = Vec<HashMap<String, String>>;

fn csv_rows(text: &str) -> Rows {
    let mut r = csv::ReaderBuilder::new().from_reader(text.as_bytes());
    let head: Vec<String> = r.headers().unwrap().iter().map(String::from).collect();
    r.records().map(|x| head.iter().cloned().zip(x.unwrap().iter().map(String::from)).collect()).collect()
}

fn num(r: &HashMap<String, String>, k: &str) -> f64 {
    r[k].parse().unwrap_or_else(|_| panic!("{k} is {:?} in {r:?}", r[k]))
}

fn has(r: &HashMap<String, String>, k: &str) -> bool {
    !r[k].is_empty()
}

struct Svg {
    marks: HashMap<usize, (String, HashMap<String, String>)>,
    boxes: HashMap<usize, (f64, f64, f64, f64)>,
    texts: HashMap<usize, String>,
    scripts: usize,
}

/// Parsed with a real XML parser, so that anything that is not well formed fails here.
fn svg(path: &Path) -> Svg {
    let text = std::fs::read_to_string(path).unwrap();
    let doc = roxmltree::Document::parse(&text).expect("the SVG is well formed XML");
    let mut s = Svg { marks: HashMap::new(), boxes: HashMap::new(), texts: HashMap::new(), scripts: 0 };
    for n in doc.descendants().filter(|n| n.is_element()) {
        let tag = n.tag_name().name();
        let attrs: HashMap<String, String> =
            n.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect();
        let id = attrs.get("data-id").and_then(|v| v.parse::<usize>().ok());
        assert!(attrs.keys().all(|k| !k.starts_with("on")), "an event attribute in {tag}");
        match (tag, id) {
            ("script", _) | ("foreignObject", _) => s.scripts += 1,
            ("circle" | "ellipse" | "rect" | "polygon", Some(id))
                if attrs.get("class").is_some_and(|c| c != "label-box") =>
            {
                s.marks.insert(id, (tag.to_string(), attrs));
            }
            ("rect", Some(id)) => {
                let f = |k: &str| attrs[k].parse::<f64>().unwrap();
                s.boxes.insert(id, (f("x"), f("y"), f("width"), f("height")));
            }
            ("text", Some(id)) => {
                s.texts.insert(id, n.text().unwrap_or("").to_string());
            }
            _ => {}
        }
    }
    s
}

/// A region file of DS9 as its syntax says: optional header and comments, `global`, a coordinate system, then a shape
/// with its arguments in parentheses, separated by commas or spaces, and properties after a `#`.
struct Region {
    shape: String,
    args: Vec<f64>,
    props: String,
}

fn ds9(text: &str) -> Vec<Region> {
    let mut system = None;
    let mut out = vec![];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.starts_with("global") {
            continue;
        }
        if matches!(line, "image" | "physical" | "fk5" | "icrs" | "galactic") {
            system = Some(line.to_string());
            continue;
        }
        assert_eq!(system.as_deref(), Some("image"), "regions come after the coordinate system: {line}");
        let (shape_part, props) = line.split_once('#').unwrap_or((line, ""));
        let open = shape_part.find('(').unwrap_or_else(|| panic!("{line}"));
        assert!(shape_part.trim_end().ends_with(')'));
        let args = shape_part[open + 1..shape_part.rfind(')').unwrap()]
            .split([',', ' '])
            .filter(|x| !x.is_empty())
            .map(|x| x.parse().unwrap())
            .collect();
        out.push(Region { shape: shape_part[..open].trim().to_string(), args, props: props.trim().to_string() });
    }
    out
}

fn ds9_text(r: &Region) -> String {
    let i = r.props.find("text={").expect("a text") + 6;
    let rest = &r.props[i..];
    rest[..rest.find('}').unwrap()].to_string()
}

// ---------------------------------------------------------------------------------------------------------------------
// The published image

fn drawn(label: &str) -> String {
    if label.chars().count() <= 28 { label.into() } else { label.chars().take(25).chain("...".chars()).collect() }
}

/// Another name for a file that the command must see as the same one: a symbolic link where there are any (Unix), and a
/// hard link everywhere else, as `std::os::unix` does not exist on Windows.
fn alias(of: impl AsRef<std::path::Path>, name: impl AsRef<std::path::Path>) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(of, name).unwrap();
    #[cfg(not(unix))]
    std::fs::hard_link(of, name).unwrap();
}

#[test]
fn the_published_image_agrees_with_detect_and_between_every_output() {
    let d = scratch("sky");
    let p = |n: &str| d.join(n).display().to_string();
    let detect = Command::new(env!("CARGO_BIN_EXE_astrocrab")).args(["detect", SKY]).output().unwrap();
    let det = csv_rows(&String::from_utf8(detect.stdout).unwrap());
    ok(&[
        SKY,
        "--offline",
        "--png",
        &p("a.png"),
        "--svg",
        &p("a.svg"),
        "--csv",
        &p("a.csv"),
        "--siril",
        &p("a.siril.csv"),
        "--ds9",
        &p("a.reg"),
        "--report",
        &p("a.json"),
    ]);
    // The same marks over a plain background, to measure where the lines are.
    ok(&[SKY, "--offline", "--background", "none", "--png", &p("plain.png")]);
    let plain = png(&d.join("plain.png"));
    let rows = csv_rows(&std::fs::read_to_string(d.join("a.csv")).unwrap());
    assert_eq!(rows.len(), det.len(), "one mark for each detection of `detect`");
    let mut worst = 0f64;
    // The mark of every detection is where `detect` says the source is, whatever the output.
    for (r, s) in rows.iter().zip(&det) {
        assert_eq!(r["class"], "detection");
        assert_eq!(r["name"], s["name"]);
        assert!((num(r, "x") - num(s, "x")).abs() <= 1e-3 && (num(r, "y") - num(s, "y")).abs() <= 1e-3);
        assert!((num(r, "ra") - num(s, "ra")).abs() <= 1e-7 && (num(r, "dec") - num(s, "dec")).abs() <= 1e-7);
        assert!(
            !has(r, "match_name") && !has(r, "redshift") && !has(r, "diameter_arcmin"),
            "nothing is invented: {r:?}"
        );
    }
    let d6 = rows.iter().find(|r| r["name"] == "d6").unwrap();
    assert!((num(d6, "x") - 50.263).abs() < 0.01 && (num(d6, "y") - 34.660).abs() < 0.01);
    let report: Value = serde_json::from_str(&std::fs::read_to_string(d.join("a.json")).unwrap()).unwrap();
    assert_eq!((report["schema"].as_str(), report["version"].as_u64()), (Some("astrocrab.annotate"), Some(1)));
    let pic = &report["settings"]["picture"];
    let (x0, y1, zoom) = (pic["x0"].as_f64().unwrap(), pic["y1"].as_f64().unwrap(), pic["zoom"].as_f64().unwrap());
    assert_eq!((x0, y1, zoom), (0.5, 256.5, 4.0));
    let sv = svg(&d.join("a.svg"));
    let pg = png(&d.join("a.png"));
    assert_eq!((pg.width, pg.height), (1024, 1024));
    assert_eq!(sv.scripts, 0);
    let mut checked_rings = 0;
    for r in &rows {
        let id: usize = r["id"].parse().unwrap();
        let (px, py) = (num(r, "picture_x"), num(r, "picture_y"));
        // The table says where the point of the picture is; the picture says the same, to a point.
        assert!((px - (num(r, "x") - x0) * zoom).abs() < 1e-2 && (py - (y1 - num(r, "y")) * zoom).abs() < 1e-2);
        let (tag, a) = &sv.marks[&id];
        let (cx, cy): (f64, f64) = (a["cx"].parse().unwrap(), a["cy"].parse().unwrap());
        assert!(matches!(tag.as_str(), "circle" | "ellipse"));
        assert!((cx - px).abs() < 1e-3 && (cy - py).abs() < 1e-3, "svg {cx} {cy} table {px} {py}");
        // In native pixels: far inside a pixel.
        assert!(((x0 + cx / zoom) - num(r, "x")).abs() < 1e-3 && ((y1 - cy / zoom) - num(r, "y")).abs() < 1e-3);
        // The label: same box and same text, and the PNG has letters in it.
        if has(r, "label_x") {
            let b = sv.boxes[&id];
            assert_eq!(b, (num(r, "label_x"), num(r, "label_y"), num(r, "label_width"), num(r, "label_height")));
            assert_eq!(sv.texts[&id], drawn(&r["label"]));
            assert!(pg.count_in(TEXT, b.0, b.1, b.2, b.3) >= 6, "letters of {}", r["label"]);
            // Marks whose label is not apart have no leader to disturb the ring.
            let reach = num(r, "mark_a_pixels") * zoom;
            let alone = rows.iter().all(|o| {
                o["id"] == r["id"]
                    || (num(o, "picture_x") - px).hypot(num(o, "picture_y") - py)
                        > reach + num(o, "mark_a_pixels") * zoom + 8.0
            });
            let inside = px - reach - 2.0 >= 0.0
                && py - reach - 2.0 >= 0.0
                && px + reach + 2.0 < pg.width as f64
                && py + reach + 2.0 < pg.height as f64;
            // The window is the ring and its surroundings, without the label.
            let w = reach + 2.5;
            let apart = b.0 >= px + w || b.0 + b.2 <= px - w || b.1 >= py + w || b.1 + b.3 <= py - w;
            if alone && inside && apart {
                let (mx, my, n) = plain.centroid(PLAIN, px, py, w).expect("a ring");
                assert!(n > 100.0);
                let off = (mx - px).hypot(my - py);
                worst = worst.max(off);
                assert!(off <= 0.25, "ring of {} at {mx} {my}, table {px} {py}", r["name"]);
                checked_rings += 1;
            }
        } else {
            assert!(has(r, "label_missing"));
        }
    }
    assert!(checked_rings >= 20, "{checked_rings} rings were compared");
    // A quarter of a point at the most: a sixteenth of a pixel of the image at this zoom.
    println!("rings compared: {checked_rings}, worst centre error {worst:.3} points = {:.3} pixels", worst / zoom);
    // Siril: the rules of its page.
    let siril = std::fs::read_to_string(d.join("a.siril.csv")).unwrap();
    assert!(siril.starts_with("ra,dec,name,diameter,mag,type\n"));
    let s = csv_rows(&siril);
    assert_eq!(s.len(), rows.len());
    for (a, r) in s.iter().zip(&rows) {
        assert!((num(a, "ra") - num(r, "ra")).abs() < 1e-7 && (num(a, "dec") - num(r, "dec")).abs() < 1e-7);
        assert!((0.0..360.0).contains(&num(a, "ra")) && (-90.0..=90.0).contains(&num(a, "dec")));
        assert_eq!(
            (a["name"].as_str(), a["type"].as_str(), a["diameter"].as_str()),
            (r["label"].as_str(), "detection", "")
        );
    }
    // DS9
    let regions = ds9(&std::fs::read_to_string(d.join("a.reg")).unwrap());
    assert_eq!(regions.len(), rows.len());
    for (g, r) in regions.iter().zip(&rows) {
        assert!((g.args[0] - num(r, "x")).abs() < 1e-3 && (g.args[1] - num(r, "y")).abs() < 1e-3);
        assert_eq!(g.shape, r["mark_shape"]);
        assert_eq!(ds9_text(g), r["label"]);
        assert!(g.props.contains("tag={detection}"));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// A rotated field with every class of mark, and names that must not become code

const SIZE: usize = 300;

struct Field {
    dir: PathBuf,
    image: String,
    wcs: Wcs,
}

fn names() -> Vec<(&'static str, String)> {
    vec![
        ("plain", "Plain name".to_string()),
        ("comma", "a,b".to_string()),
        ("quote", "q\"uote 'x'".to_string()),
        ("script", "<script>alert(1)</script>".to_string()),
        ("newline", "new\nline".to_string()),
        ("bidi", "rtl \u{202e}evil".to_string()),
        ("brace", "{brace};x # y".to_string()),
        ("long", "L".repeat(500)),
        ("formula", "=cmd|' /C calc'!A0".to_string()),
        ("unicode", "NGC 224 \u{2013} Andr\u{f3}meda".to_string()),
    ]
}

/// Stars with known pixels; the catalogue as a CSV with a match, a catalogue-only object with every kind of data, one with
/// none, an ambiguous pair, one outside the image, and the special names.
fn field(tag: &str, turn: f64, flip: bool) -> Field {
    let dir = scratch(&format!("field-{tag}-{}-{}", turn as i64, flip));
    let wcs = Wcs::new(SIZE, 0.4, turn, flip);
    let stars = vec![
        star(60.3, 70.6, 600.0),
        star(200.7, 80.2, 500.0),
        star(120.4, 220.8, 700.0),
        // The two of the ambiguity, 7 pixels apart and resolved
        star(240.0, 240.0, 600.0),
        star(247.0, 240.0, 600.0),
        star(40.2, 250.9, 400.0),
    ];
    let image = fits(&dir, "f.fits", SIZE, &stars, &wcs.cards(), &[(150, 150, 170, 170)]);
    let at = |x: f64, y: f64| wcs.to_sky(x, y);
    let mut text = String::from(
        "# a catalogue made for the test\nname,ra,dec,kind,class,mag,band,z,diameter,axis_ratio,angle,source\n",
    );
    let mut put = |name: &str, p: (f64, f64), rest: [&str; 9]| {
        let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        text.push_str(&format!("{},{:.8},{:.8},{}\n", q(name), p.0, p.1, rest.join(",")));
    };
    // 0.3 arcsecond (0.75 pixel) from a star: a match, with a catalogue magnitude that is not the star's
    put("Alpha", wcs.to_sky(60.3 + 0.75, 70.6), ["star", "*", "12.5", "G", "", "", "", "", "test"]);
    // Far from every star, with all the data a catalogue can give. It is not at the edge nor in the hole.
    put("Gal-1", at(100.0, 150.0), ["galaxy", "G", "17.2", "r", "0.0123", "1.2", "0.5", "30", "test"]);
    // Nothing else known
    put("Bare", at(30.0, 130.0), [""; 9]);
    // Between two resolved stars: ambiguous with both
    put("Between", at(243.5, 240.0), ["galaxy", "G", "", "", "", "", "", "", "test"]);
    // In the hole of the image
    put("Hole", at(160.0, 160.0), ["star", "*", "", "", "", "", "", "", "test"]);
    // Outside the image
    put("Outside", at(-500.0, 50.0), ["star", "*", "", "", "", "", "", "", "test"]);
    // At 2.5 pixels of the edge
    put("Edge", at(2.5, 30.0), ["star", "*", "", "", "", "", "", "", "test"]);
    for (i, (_, n)) in names().iter().enumerate() {
        put(
            n,
            at(30.0 + (i % 5) as f64 * 40.0, 190.0 + (i / 5) as f64 * 30.0),
            ["galaxy", "", "", "", "", "", "", "", "test"],
        );
    }
    std::fs::write(dir.join("cat.csv"), text).unwrap();
    Field { dir, image, wcs }
}

fn star_pixels() -> Vec<(f64, f64)> {
    vec![(60.3, 70.6), (200.7, 80.2), (120.4, 220.8), (240.0, 240.0), (247.0, 240.0), (40.2, 250.9)]
}

#[test]
fn a_rotated_field_has_every_class_in_its_place() {
    for (turn, flip) in [(37.0, false), (-120.0, true), (0.0, false)] {
        let f = field("places", turn, flip);
        let p = |n: &str| f.dir.join(n).display().to_string();
        ok(&[
            &f.image,
            "--catalogue",
            &p("cat.csv"),
            "--csv",
            &p("o.csv"),
            "--ds9",
            &p("o.reg"),
            "--siril",
            &p("o.siril.csv"),
            "--svg",
            &p("o.svg"),
            "--png",
            &p("o.png"),
            "--report",
            &p("o.json"),
            "--match-radius",
            "2",
        ]);
        let rows = csv_rows(&std::fs::read_to_string(f.dir.join("o.csv")).unwrap());
        let by = |c: &str| rows.iter().filter(|r| r["class"] == c).collect::<Vec<_>>();
        // Detections are where the stars were put, to a tenth of a pixel, and their sky is that of our own WCS.
        let dets: Vec<_> = rows.iter().filter(|r| has(r, "snr")).collect();
        for (sx, sy) in star_pixels() {
            let r = dets
                .iter()
                .find(|r| (num(r, "x") - sx).hypot(num(r, "y") - sy) < 0.5)
                .unwrap_or_else(|| panic!("star {sx} {sy} ({turn}, {flip})"));
            assert!((num(r, "x") - sx).hypot(num(r, "y") - sy) < 0.1, "{r:?}");
            let (ra, dec) = f.wcs.to_sky(sx, sy);
            let off = ((num(r, "ra") - ra) * dec.to_radians().cos()).hypot(num(r, "dec") - dec) * 3600.0;
            assert!(off < 0.04, "{off} arcsec ({turn}, {flip})");
        }
        // Match: Alpha belongs to the first star; the report says it is a coincidence, with its separation.
        let alpha = rows.iter().find(|r| r["match_name"] == "Alpha").expect("a match");
        assert_eq!(alpha["class"], "detection");
        assert!((num(alpha, "x") - 60.3).abs() < 0.1);
        assert!((num(alpha, "match_separation_arcsec") - 0.3).abs() < 0.06, "{}", alpha["match_separation_arcsec"]);
        assert!((num(alpha, "match_separation_pixels") - 0.75).abs() < 0.2);
        assert!(["high", "moderate", "low"].contains(&alpha["match_confidence"].as_str()));
        assert!(alpha["label"].contains('~') && alpha["label"].starts_with(&alpha["name"]));
        // The catalogue magnitude belongs to the catalogue object, not to the measured source: nothing is copied.
        assert!(!has(alpha, "mag") && !has(alpha, "redshift"));
        // Ambiguity: two detections and the object between them, all three said so.
        let amb = by("ambiguous");
        assert_eq!(amb.len(), 3, "{amb:?}");
        assert!(amb.iter().all(|r| r["group"] == "1" && r["group_members"].split('|').count() == 3));
        // Only in the catalogue: Gal-1 with all its data and Bare with none.
        let only = by("catalogue");
        let gal = only.iter().find(|r| r["name"] == "Gal-1").expect("Gal-1");
        let (ex, ey) = (100.0, 150.0);
        let back = f.wcs.to_pixel(f.wcs.to_sky(ex, ey).0, f.wcs.to_sky(ex, ey).1);
        assert!((back.0 - ex).hypot(back.1 - ey) < 1e-6, "the WCS of the test inverts");
        assert!((num(gal, "x") - ex).abs() < 0.01 && (num(gal, "y") - ey).abs() < 0.01, "{ex} {ey}");
        assert_eq!((gal["kind"].as_str(), num(gal, "mag"), num(gal, "redshift")), ("galaxy", 17.2, 0.0123));
        assert!(gal["mag_from"].contains("band r") && !has(gal, "snr") && gal["position_basis"] == "catalogue");
        assert_eq!((gal["mark_shape"].as_str(), num(gal, "diameter_arcmin")), ("ellipse", 1.2));
        // Semi-major axis of 1.2 arcminutes / 2 at 0.4 arcsec per pixel; minor axis is half of it.
        assert!(
            (num(gal, "mark_a_pixels") - 90.0).abs() < 0.1 && (num(gal, "mark_b_pixels") - 45.0).abs() < 0.1,
            "{gal:?}"
        );
        // Its angle in the pixels: where the position angle of 30 degrees from north through east leads, by our own WCS.
        let (ra, dec) = f.wcs.to_sky(100.0, 150.0);
        let d = 2.0 / 3600.0;
        let (px, py) = f
            .wcs
            .to_pixel(ra + 30f64.to_radians().sin() * d / dec.to_radians().cos(), dec + 30f64.to_radians().cos() * d);
        let want = (py - 150.0).atan2(px - 100.0).to_degrees();
        let got = num(gal, "mark_angle_deg");
        assert!(((got - want + 540.0) % 360.0 - 180.0).abs() < 0.5, "angle {got} not {want} ({turn}, {flip})");
        let bare = only.iter().find(|r| r["name"] == "Bare").expect("Bare");
        for k in [
            "kind",
            "mag",
            "redshift",
            "diameter_arcmin",
            "axis_ratio",
            "position_angle_deg",
            "snr",
            "flux",
            "match_name",
        ] {
            assert!(!has(bare, k), "Bare has no {k}: {:?}", bare[k]);
        }
        assert_eq!(bare["mark_shape"], "square");
        assert!(bare["notes"].contains("no source of 5 sigma"), "{}", bare["notes"]);
        // The one in the hole has no data there, and the one near the edge says so.
        let hole = only.iter().find(|r| r["name"] == "Hole").expect("Hole");
        assert!(hole["notes"].contains("no data"), "{}", hole["notes"]);
        let edge = only.iter().find(|r| r["name"] == "Edge").expect("Edge");
        assert!(edge["notes"].contains("edge"), "{}", edge["notes"]);
        assert!(only.iter().all(|r| r["name"] != "Outside"), "outside the image");
        let report: Value = serde_json::from_str(&std::fs::read_to_string(f.dir.join("o.json")).unwrap()).unwrap();
        assert_eq!(report["counts"]["catalogue_objects_outside_the_picture"], 1);
        assert_eq!(report["catalogue"]["summary"]["mode"], "file");
        assert!(report["catalogue"]["summary"]["sha256"].as_str().unwrap().len() == 64);
        // JSON leaves out what is not known.
        let objects = report["objects"].as_array().unwrap();
        let jb = objects.iter().find(|o| o["name"] == "Bare").unwrap();
        for k in ["magnitude", "redshift", "published_shape", "kind", "measured", "catalogue_match"] {
            assert!(jb.get(k).is_none(), "Bare has no {k} in the JSON");
        }
        let jg = objects.iter().find(|o| o["name"] == "Gal-1").unwrap();
        assert_eq!((jg["redshift"]["value"].as_f64(), jg["magnitude"]["value"].as_f64()), (Some(0.0123), Some(17.2)));
        // DS9: the ellipse is the same as in the table, and every region is where its mark is.
        let regions = ds9(&std::fs::read_to_string(f.dir.join("o.reg")).unwrap());
        assert_eq!(regions.len(), rows.len());
        for (g, r) in regions.iter().zip(&rows) {
            assert!((g.args[0] - num(r, "x")).abs() < 1e-3 || g.shape == "polygon", "{} {:?}", r["name"], g.args);
            if g.shape == "ellipse" {
                assert!(
                    (g.args[2] - num(r, "mark_a_pixels")).abs() < 1e-3
                        && (g.args[3] - num(r, "mark_b_pixels")).abs() < 1e-3
                );
                assert!((g.args[4] - num(r, "mark_angle_deg")).abs() < 0.01);
            }
        }
        // Siril: the diameter only where a catalogue gives it, in arcminutes, and the type says what the mark is.
        let siril = csv_rows(&std::fs::read_to_string(f.dir.join("o.siril.csv")).unwrap());
        let sg = siril.iter().find(|r| r["name"] == "Gal-1").unwrap();
        assert_eq!((num(sg, "diameter"), num(sg, "mag"), sg["type"].as_str()), (1.2, 17.2, "catalogue galaxy"));
        assert_eq!(siril.iter().filter(|r| has(r, "diameter")).count(), 1, "only Gal-1 has a published diameter");
        assert!(siril.iter().filter(|r| r["type"] == "detection").all(|r| !has(r, "diameter")));
        // The picture and the table agree on the ellipse centre in the SVG too.
        let sv = svg(&f.dir.join("o.svg"));
        let id: usize = gal["id"].parse().unwrap();
        let (tag, a) = &sv.marks[&id];
        assert_eq!(tag, "ellipse");
        assert!((a["cx"].parse::<f64>().unwrap() - num(gal, "picture_x")).abs() < 1e-3);
        let zoom = report["settings"]["picture"]["zoom"].as_f64().unwrap();
        assert!((a["rx"].parse::<f64>().unwrap() - num(gal, "mark_a_pixels") * zoom).abs() < 1e-2, "{a:?}");
        assert!(a["transform"].starts_with("rotate("));
    }
}

#[test]
fn names_that_are_not_safe_are_text_everywhere_and_nothing_else() {
    let f = field("names", 37.0, false);
    let p = |n: &str| f.dir.join(n).display().to_string();
    ok(&[
        &f.image,
        "--catalogue",
        &p("cat.csv"),
        "--csv",
        &p("o.csv"),
        "--ds9",
        &p("o.reg"),
        "--siril",
        &p("o.siril.csv"),
        "--svg",
        &p("o.svg"),
        "--png",
        &p("o.png"),
        "--report",
        &p("o.json"),
        "--labels",
        "1000",
    ]);
    let rows = csv_rows(&std::fs::read_to_string(f.dir.join("o.csv")).unwrap());
    let sv = svg(&f.dir.join("o.svg"));
    assert_eq!(sv.scripts, 0, "no script element");
    let raw_svg = std::fs::read_to_string(f.dir.join("o.svg")).unwrap();
    assert!(!raw_svg.contains("<script") && !raw_svg.contains("alert(1)</"), "the tag is escaped");
    assert!(raw_svg.contains("&lt;script&gt;"));
    let regions = ds9(&std::fs::read_to_string(f.dir.join("o.reg")).unwrap());
    let siril = csv_rows(&std::fs::read_to_string(f.dir.join("o.siril.csv")).unwrap());
    let report: Value = serde_json::from_str(&std::fs::read_to_string(f.dir.join("o.json")).unwrap()).unwrap();
    for (key, name) in names() {
        // Control and bidirectional characters are removed, the rest is kept: the name is the same in every output.
        let want: String = name
            .chars()
            .filter(|c| !c.is_control() && !('\u{202a}'..='\u{202e}').contains(c))
            .take(200)
            .collect::<String>()
            .trim()
            .to_string();
        let i = rows.iter().position(|r| r["name"] == want).unwrap_or_else(|| panic!("{key}: {want:?} not in the CSV"));
        let r = &rows[i];
        // Siril does not read CSV quoting: a comma or a double quote is written as `;` or `'` so that it reads the whole list.
        let want_siril: String = r["label"]
            .chars()
            .map(|c| match c {
                ',' => ';',
                '"' => '\'',
                c => c,
            })
            .collect();
        assert_eq!(siril[i]["name"], want_siril, "{key}");
        assert_eq!(report["objects"][i]["name"], want.as_str(), "{key}");
        assert!(r["label"].chars().count() <= 200);
        // The SVG text is the label as drawn: at most 28 characters, with three dots if it was cut.
        let id: usize = r["id"].parse().unwrap();
        if has(r, "label_x") {
            assert_eq!(sv.texts[&id], drawn(&r["label"]), "{key}");
            assert!(sv.texts[&id].chars().count() <= 28);
        }
        let want_ds9: String = r["label"]
            .chars()
            .map(|c| match c {
                '{' => '(',
                '}' => ')',
                ';' => ',',
                c => c,
            })
            .collect();
        assert_eq!(ds9_text(&regions[i]), want_ds9, "{key}");
        assert!(!r["label"].contains(['\n', '\u{202e}']));
    }
    // The formula name is only a name in a table meant for Siril; it is kept as it is.
    assert!(rows.iter().any(|r| r["name"].starts_with("=cmd")));
    // And the table of an image with these names is still a table: every row has all its columns.
    assert!(rows.iter().all(|r| r.len() == rows[0].len()));
}

#[test]
fn overlapped_neighbours_are_ambiguous_and_never_chosen() {
    let dir = scratch("neighbours");
    let wcs = Wcs::new(200, 0.4, 20.0, false);
    // Two resolved stars 7 pixels apart; a catalogue object between them is 3.5 pixels (1.4") from each.
    let image = fits(&dir, "n.fits", 200, &[star(90.0, 100.0, 700.0), star(97.0, 100.0, 700.0)], &wcs.cards(), &[]);
    let (ra, dec) = wcs.to_sky(93.5, 100.0);
    std::fs::write(dir.join("c.csv"), format!("name,ra,dec,kind\nMid,{ra:.8},{dec:.8},galaxy\n")).unwrap();
    let p = |n: &str| dir.join(n).display().to_string();
    // With a radius of 2 arcseconds the object is a candidate of both: ambiguous
    ok(&[&image, "--catalogue", &p("c.csv"), "--match-radius", "2", "--csv", &p("a.csv")]);
    let a = csv_rows(&std::fs::read_to_string(dir.join("a.csv")).unwrap());
    assert_eq!(a.iter().filter(|r| r["class"] == "ambiguous").count(), 3);
    assert!(a.iter().all(|r| !has(r, "match_name")), "no pairing is chosen");
    // With a radius of 1 arcsecond it is alone in the catalogue, and the stars are plain detections.
    ok(&[&image, "--catalogue", &p("c.csv"), "--match-radius", "1", "--csv", &p("b.csv")]);
    let b = csv_rows(&std::fs::read_to_string(dir.join("b.csv")).unwrap());
    let classes: Vec<&str> = b.iter().map(|r| r["class"].as_str()).collect();
    assert_eq!(classes.iter().filter(|c| **c == "detection").count(), 2);
    assert_eq!(classes.iter().filter(|c| **c == "catalogue").count(), 1);
    assert!(b.iter().all(|r| !has(r, "match_name")));
}

// ---------------------------------------------------------------------------------------------------------------------
// Crowds: no label over another one

#[test]
fn in_a_crowded_field_no_label_covers_another_label_or_a_mark() {
    let dir = scratch("crowd");
    let wcs = Wcs::new(400, 0.5, 15.0, false);
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 11) as f64) / (1u64 << 53) as f64
    };
    let stars: Vec<Star> = (0..700)
        .map(|_| Star { x: 8.0 + next() * 384.0, y: 8.0 + next() * 384.0, amp: 150.0 + next() * 400.0, sigma: 1.4 })
        .collect();
    let image = fits(&dir, "c.fits", 400, &stars, &wcs.cards(), &[]);
    let p = |n: &str| dir.join(n).display().to_string();
    let t = std::time::Instant::now();
    ok(&[&image, "--offline", "--csv", &p("c.csv"), "--svg", &p("c.svg"), "--png", &p("c.png"), "--zoom", "2"]);
    assert!(t.elapsed().as_secs() < 20);
    let rows = csv_rows(&std::fs::read_to_string(dir.join("c.csv")).unwrap());
    assert!(rows.len() > 300, "{} detections", rows.len());
    let boxes: Vec<(f64, f64, f64, f64)> = rows
        .iter()
        .filter(|r| has(r, "label_x"))
        .map(|r| (num(r, "label_x"), num(r, "label_y"), num(r, "label_width"), num(r, "label_height")))
        .collect();
    let (pw, ph) = (800.0, 800.0);
    assert!(boxes.len() > 100 && boxes.len() <= 300, "{} labels", boxes.len());
    for (i, a) in boxes.iter().enumerate() {
        assert!(a.0 >= 0.0 && a.1 >= 0.0 && a.0 + a.2 <= pw && a.1 + a.3 <= ph, "{a:?} is inside the picture");
        for b in &boxes[i + 1..] {
            assert!(
                !(a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3),
                "labels {a:?} and {b:?} overlap"
            );
        }
    }
    // Nor a mark: the box of a label does not meet the circle that holds any mark.
    for a in &boxes {
        for r in &rows {
            let (cx, cy, reach) = (num(r, "picture_x"), num(r, "picture_y"), num(r, "mark_a_pixels") * 2.0);
            let (nx, ny) = (cx.clamp(a.0, a.0 + a.2), cy.clamp(a.1, a.1 + a.3));
            // The circle is held in a square for the layout, so a corner of the square may be touched; the circle is not.
            assert!((nx - cx).hypot(ny - cy) >= reach - 1e-6, "label {a:?} covers the mark of {}", r["name"]);
        }
    }
    // Those that were left out say why, and are still in the table.
    for r in rows.iter().filter(|r| !has(r, "label_x")) {
        assert!(["no free place", "over the limit of labels"].contains(&r["label_missing"].as_str()), "{r:?}");
    }
    // The SVG has the same boxes.
    let sv = svg(&dir.join("c.svg"));
    assert_eq!(sv.boxes.len(), boxes.len());
    // A limit of labels is kept.
    ok(&[&image, "--offline", "--csv", &p("d.csv"), "--labels", "25"]);
    let d = csv_rows(&std::fs::read_to_string(dir.join("d.csv")).unwrap());
    assert_eq!(d.iter().filter(|r| has(r, "label_x")).count(), 25);
    assert!(d.iter().any(|r| r["label_missing"] == "over the limit of labels"));
}

// ---------------------------------------------------------------------------------------------------------------------
// Filters, scale, crop and zoom

#[test]
fn filters_by_kind_and_by_class_change_what_is_shown_and_nothing_else() {
    let f = field("filters", 37.0, false);
    let p = |n: &str| f.dir.join(n).display().to_string();
    let cat = f.dir.join("cat.csv").display().to_string();
    let count = |args: &[&str]| -> Rows {
        let mut a = vec![f.image.as_str(), "--catalogue", cat.as_str(), "--format", "csv"];
        a.extend(args);
        csv_rows(&String::from_utf8(ok(&a).stdout).unwrap())
    };
    let all = count(&[]);
    let galaxies = count(&["--type", "galaxy"]);
    assert!(galaxies.iter().filter(|r| r["class"] == "catalogue").all(|r| r["kind"] == "galaxy"));
    assert!(galaxies.iter().all(|r| r["kind"] != "star"));
    // The star Alpha is not asked for: its detection stays, but it has no match with a galaxy.
    assert!(all.iter().any(|r| r["match_name"] == "Alpha") && galaxies.iter().all(|r| r["match_name"] != "Alpha"));
    let again = count(&["--type", "galaxy"]);
    assert_eq!(galaxies.len(), again.len(), "the same every time");
    // `--show` keeps whole marks only
    let only = count(&["--show", "catalogue"]);
    assert!(!only.is_empty() && only.iter().all(|r| r["class"] == "catalogue"));
    let both = count(&["--show", "detection,ambiguous"]);
    assert!(both.iter().all(|r| r["class"] != "catalogue"));
    assert_eq!(only.len() + both.len(), all.len());
    // The same ids in the same marks, whatever the filter
    for r in &only {
        assert_eq!(all.iter().find(|a| a["id"] == r["id"]).unwrap()["name"], r["name"]);
    }
    let e = err(&[&f.image, "--offline", "--type", "solar-system"]);
    assert!(e.contains("Solar System"), "{e}");
    let _ = p("");
}

#[test]
fn marks_scale_and_the_crop_and_the_zoom_keep_their_places() {
    let f = field("marks", 37.0, false);
    let cat = f.dir.join("cat.csv").display().to_string();
    let get = |args: &[&str]| -> Rows {
        let mut a = vec![f.image.as_str(), "--catalogue", cat.as_str(), "--format", "csv"];
        a.extend(args);
        csv_rows(&String::from_utf8(ok(&a).stdout).unwrap())
    };
    let one = get(&["--zoom", "2"]);
    let two = get(&["--zoom", "2", "--mark-scale", "2"]);
    let bare = |rows: &Rows| num(rows.iter().find(|r| r["name"] == "Bare").unwrap(), "mark_a_pixels");
    assert!((bare(&two) / bare(&one) - 2.0).abs() < 1e-9, "{} {}", bare(&one), bare(&two));
    // The published size of a galaxy does not follow the scale of the marks
    let g = |rows: &Rows| num(rows.iter().find(|r| r["name"] == "Gal-1").unwrap(), "mark_a_pixels");
    assert_eq!(g(&one), g(&two));
    // The zoom changes the picture and nothing in the sky
    let (z1, z8) = (get(&["--zoom", "1"]), get(&["--zoom", "8"]));
    for (a, b) in z1.iter().zip(&z8) {
        assert_eq!(
            (&a["x"], &a["y"], &a["ra"], &a["dec"], &a["name"]),
            (&b["x"], &b["y"], &b["ra"], &b["dec"], &b["name"])
        );
        assert!(
            (num(b, "picture_x") - 8.0 * (num(a, "x") - 0.5)).abs() < 1e-2
                && (num(a, "picture_x") - (num(a, "x") - 0.5)).abs() < 1e-2
        );
    }
    // A crop keeps what is inside, with the same coordinates in the image, and the picture starts at its corner.
    let c = get(&["--zoom", "3", "--crop", "100", "100", "200", "199"]);
    assert!(!c.is_empty());
    for r in &c {
        let (x, y) = (num(r, "x"), num(r, "y"));
        assert!((99.5..=200.5).contains(&x) && (99.5..=199.5).contains(&y), "{r:?}");
        assert!(
            (num(r, "picture_x") - (x - 99.5) * 3.0).abs() < 1e-2
                && (num(r, "picture_y") - (199.5 - y) * 3.0).abs() < 1e-2
        );
        let whole = z1.iter().find(|a| a["name"] == r["name"]).unwrap();
        assert_eq!((&whole["x"], &whole["y"]), (&r["x"], &r["y"]));
    }
    assert!(c.len() < z1.len());
    let e = err(&[&f.image, "--offline", "--crop", "0", "0", "10", "10"]);
    assert!(e.contains("not inside the image"), "{e}");
    let e = err(&[&f.image, "--offline", "--crop", "10", "10", "5", "50"]);
    assert!(e.contains("X0 <= X1"), "{e}");
}

// ---------------------------------------------------------------------------------------------------------------------
// Saved catalogues, and what is refused

#[test]
fn a_saved_report_and_a_region_answer_are_read_back_without_the_network() {
    let f = field("saved", 37.0, false);
    let p = |n: &str| f.dir.join(n).display().to_string();
    ok(&[&f.image, "--catalogue", &p("cat.csv"), "--report", &p("r.json"), "--csv", &p("a.csv")]);
    // The report carries its catalogue: with it and no network the same marks come out
    ok(&[&f.image, "--catalogue", &p("r.json"), "--offline", "--csv", &p("b.csv")]);
    let (a, b) = (
        csv_rows(&std::fs::read_to_string(f.dir.join("a.csv")).unwrap()),
        csv_rows(&std::fs::read_to_string(f.dir.join("b.csv")).unwrap()),
    );
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        for k in [
            "class",
            "name",
            "x",
            "y",
            "ra",
            "dec",
            "kind",
            "mag",
            "redshift",
            "diameter_arcmin",
            "match_name",
            "group",
            "mark_shape",
            "mark_a_pixels",
        ] {
            assert_eq!(x[k], y[k], "{k} of {}", x["name"]);
        }
    }
    // The JSON of `region --json`, with the redshift and the size that a service gave and the services that gave them.
    let (ra, dec) = f.wcs.to_sky(100.0, 150.0);
    let region = serde_json::json!({
        "schema_version": 4, "position": {"ra": 150.0, "dec": 2.0}, "radius_arcsec": 100.0, "filter": ["galaxy"],
        "asked": ["ned", "sga"], "failed": [], "failures": {}, "replaced": {},
        "objects": [
            {"name": "Saved galaxy", "class": "G", "kind": "galaxy", "position": {"ra": ra, "dec": dec}, "date": null,
             "separation_arcsec": 1.0, "sources": ["ned", "sga"],
             "redshift": {"value": 0.0345, "source": "ned"},
             "magnitude": {"value": {"value": 15.25, "band": "G"}, "source": "gaia"},
             "outline": {"value": {"diameter_arcmin": 0.8, "axis_ratio": 0.6, "angle": 100.0}, "source": "sga"}},
            {"name": "No data galaxy", "class": null, "kind": "galaxy", "position": {"ra": f.wcs.to_sky(30.0, 130.0).0, "dec": f.wcs.to_sky(30.0, 130.0).1},
             "date": null, "separation_arcsec": 1.0, "sources": ["simbad"]},
        ]
    });
    std::fs::write(f.dir.join("region.json"), region.to_string()).unwrap();
    ok(&[&f.image, "--catalogue", &p("region.json"), "--csv", &p("c.csv"), "--report", &p("c.json")]);
    let c = csv_rows(&std::fs::read_to_string(f.dir.join("c.csv")).unwrap());
    let g = c.iter().find(|r| r["name"] == "Saved galaxy").unwrap();
    assert_eq!(
        (num(g, "redshift"), g["redshift_source"].as_str(), g["catalogue_sources"].as_str()),
        (0.0345, "ned", "ned;sga")
    );
    assert_eq!((num(g, "diameter_arcmin"), num(g, "axis_ratio"), num(g, "position_angle_deg")), (0.8, 0.6, 100.0));
    // The brightness that a service gave comes with its band and the service, and the report keeps them to be replayed
    assert_eq!(num(g, "mag"), 15.25);
    assert_eq!(g["mag_from"], "catalogue (gaia), band G");
    ok(&[&f.image, "--catalogue", &p("c.json"), "--offline", "--csv", &p("d.csv")]);
    let d = csv_rows(&std::fs::read_to_string(f.dir.join("d.csv")).unwrap());
    let again = d.iter().find(|r| r["name"] == "Saved galaxy").unwrap();
    assert_eq!((num(again, "mag"), again["mag_from"].as_str()), (15.25, "catalogue (gaia), band G"));
    let n = c.iter().find(|r| r["name"] == "No data galaxy").unwrap();
    assert!(!has(n, "redshift") && !has(n, "diameter_arcmin") && !has(n, "mag"), "{n:?}");
    let rep: Value = serde_json::from_str(&std::fs::read_to_string(f.dir.join("c.json")).unwrap()).unwrap();
    assert_eq!(rep["catalogue"]["summary"]["format"], "region JSON");
}

#[test]
fn what_cannot_be_used_is_refused_or_reported_and_never_invented() {
    let f = field("refused", 37.0, false);
    let p = |n: &str| f.dir.join(n).display().to_string();
    let e = err(&[&f.image, "--catalogue", &p("missing.csv")]);
    assert!(e.contains("missing.csv"), "{e}");
    std::fs::write(f.dir.join("nodec.csv"), "name,ra\nx,10\n").unwrap();
    assert!(err(&[&f.image, "--catalogue", &p("nodec.csv")]).contains("ra and dec"));
    std::fs::write(f.dir.join("bad.csv"), "name,ra,dec\nx,abc,1\ny,400,2\nz,10,95\n").unwrap();
    assert!(err(&[&f.image, "--catalogue", &p("bad.csv")]).contains("no usable object"));
    // Some rows bad: the rest is used and the bad ones are counted in the report.
    std::fs::write(
        f.dir.join("mix.csv"),
        format!("name,ra,dec,z\nx,abc,1,\nOk,{},{},nan\n", f.wcs.to_sky(100.0, 100.0).0, f.wcs.to_sky(100.0, 100.0).1),
    )
    .unwrap();
    ok(&[&f.image, "--catalogue", &p("mix.csv"), "--report", &p("mix.json")]);
    let rep: Value = serde_json::from_str(&std::fs::read_to_string(f.dir.join("mix.json")).unwrap()).unwrap();
    assert_eq!(rep["catalogue"]["summary"]["rejected_count"], 1);
    assert_eq!(rep["catalogue"]["summary"]["objects_read"], 1);
    std::fs::write(f.dir.join("other.json"), "{\"a\": 1}").unwrap();
    assert!(err(&[&f.image, "--catalogue", &p("other.json")]).contains("not the JSON"));
    // An image that does not say where it points
    let none = fits(&f.dir, "nowcs.fits", 64, &[], &[], &[]);
    assert!(err(&[&none, "--offline"]).contains("no WCS"));
    // A folder that does not exist
    assert!(err(&[&f.image, "--offline", "--png", "/nonexistent-folder/x.png"]).contains("does not exist"));
    // Extreme numbers
    for bad in [
        ["--zoom", "0"],
        ["--zoom", "9"],
        ["--mark-scale", "0"],
        ["--mark-scale", "100"],
        ["--match-radius", "0"],
        ["--threshold", "1"],
    ] {
        let r = run(&[&f.image, "--offline", bad[0], bad[1]]);
        assert_eq!(r.status.code(), Some(2), "{bad:?}");
    }
    // A tiny image and the largest zoom: it works and says nothing it does not know.
    let tiny = fits(&f.dir, "tiny.fits", 3, &[], &Wcs::new(3, 1.0, 0.0, false).cards(), &[]);
    let r = ok(&[&tiny, "--offline", "--zoom", "8", "--png", &p("tiny.png"), "--format", "csv"]);
    assert_eq!(csv_rows(&String::from_utf8(r.stdout).unwrap()).len(), 0);
    assert_eq!((png(&f.dir.join("tiny.png")).width, png(&f.dir.join("tiny.png")).height), (24, 24));
}

#[tokio::test(flavor = "current_thread")]
async fn services_that_do_not_answer_leave_the_field_incomplete_and_empty_handed() {
    use astrocrab::engine::Engine;
    use astrocrab::geo::Position;
    use astrocrab::model::Kind;
    use std::sync::Arc;
    let mut dead: Vec<_> = astrocrab::sources::load()
        .unwrap()
        .into_iter()
        .filter(|s| matches!(s.id.as_str(), "gaia_vizier" | "ned"))
        .collect();
    for s in &mut dead {
        s.urls = vec!["https://services-that-do-not-exist.invalid/ask".into()];
    }
    let db = rusqlite::Connection::open_in_memory().unwrap();
    astrocrab::store::prepare(&db).unwrap();
    let engine = Arc::new(Engine::with(db, false).unwrap());
    let a = astrocrab::annotate::ask_field(
        engine,
        dead,
        Position { ra: 150.1, dec: 2.2 },
        60.0,
        &[Kind::Galaxy, Kind::Star],
    )
    .await;
    assert!(a.objects.is_empty());
    assert!(!a.failed.is_empty(), "failures are listed: an empty field is not an answer");
}

// ---------------------------------------------------------------------------------------------------------------------
// Controls on the published image: a galaxy on d6, a galaxy with no detection, a star on d1 (tests/samples)

const CONTROLS: &str = "tests/samples/annotate_controls.csv";

fn controls(args: &[&str]) -> Rows {
    let mut a = vec![SKY, "--catalogue", CONTROLS, "--format", "csv"];
    a.extend(args);
    csv_rows(&String::from_utf8(ok(&a).stdout).unwrap())
}

fn row<'a>(rows: &'a Rows, name: &str) -> &'a HashMap<String, String> {
    rows.iter().find(|r| r["name"] == name).unwrap_or_else(|| panic!("no mark {name}"))
}

#[test]
fn without_a_type_every_detection_stays_and_a_match_keeps_the_measurement_apart() {
    let all = controls(&[]);
    assert_eq!(all.len(), 73, "72 detections and the galaxy that nothing detected");
    assert_eq!(all.iter().filter(|r| r["class"] == "detection").count(), 72);
    let d6 = row(&all, "d6");
    assert_eq!((d6["match_name"].as_str(), d6["match_kind"].as_str()), ("Galaxy QA", "galaxy"));
    // What the catalogue says is the catalogue's, and is called so; the measurement does not get it.
    assert_eq!((num(d6, "match_mag"), d6["match_band"].as_str(), num(d6, "match_redshift")), (18.0, "r", 0.12));
    assert!(!has(d6, "mag") && !has(d6, "redshift") && !has(d6, "diameter_arcmin"), "{d6:?}");
    assert!(d6["label"] == "d6 ~ Galaxy QA" && d6["position_basis"] == "measured");
    assert!(d6["mark_basis"].contains("published by the catalogue"), "{}", d6["mark_basis"]);
    let nd = row(&all, "NoDetection");
    assert_eq!((nd["class"].as_str(), nd["position_basis"].as_str()), ("catalogue", "catalogue"));
    assert_eq!(row(&all, "d1")["match_name"], "StarQA");
}

#[test]
fn a_type_shows_only_what_has_to_do_with_it_in_every_output() {
    let d = scratch("type");
    let p = |n: &str| d.join(n).display().to_string();
    ok(&[
        SKY,
        "--catalogue",
        CONTROLS,
        "--type",
        "galaxy",
        "--csv",
        &p("g.csv"),
        "--siril",
        &p("g.siril.csv"),
        "--ds9",
        &p("g.reg"),
        "--svg",
        &p("g.svg"),
        "--png",
        &p("g.png"),
        "--report",
        &p("g.json"),
    ]);
    let rows = csv_rows(&std::fs::read_to_string(d.join("g.csv")).unwrap());
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str()).collect();
    assert_eq!(names, ["d6", "NoDetection"], "the galaxies only: the star and the other 70 detections are not shown");
    // Every output has the same two marks
    let siril = csv_rows(&std::fs::read_to_string(d.join("g.siril.csv")).unwrap());
    assert_eq!(siril.len(), 2);
    assert_eq!(std::fs::read_to_string(d.join("g.reg")).unwrap().lines().filter(|l| l.contains("tag={")).count(), 2);
    let sv = svg(&d.join("g.svg"));
    assert_eq!((sv.marks.len(), sv.texts.len()), (2, 2));
    assert_eq!(
        sv.texts.values().cloned().collect::<std::collections::BTreeSet<_>>(),
        ["NoDetection", "d6 ~ Galaxy QA"].iter().map(|s| s.to_string()).collect()
    );
    let report: Value = serde_json::from_str(&std::fs::read_to_string(d.join("g.json")).unwrap()).unwrap();
    assert_eq!(report["objects"].as_array().unwrap().len(), 2);
    assert_eq!(report["counts"]["marks_not_shown_because_of_the_type_filter"], 71);
    assert_eq!(report["counts"]["detections_measured_in_the_whole_image"], 72);
    // Siril: the galaxy of the catalogue is what its row says, with the confidence of the pairing; the detection of d6 at its
    // own position; the diameter, the type and the magnitude are the catalogue's.
    let s6 = row(&siril, "d6 ~ Galaxy QA");
    assert_eq!(
        (num(s6, "diameter"), num(s6, "mag"), s6["type"].as_str()),
        (0.12, 18.0, "detection ~ galaxy (moderate)")
    );
    let sn = row(&siril, "NoDetection");
    assert_eq!((num(sn, "diameter"), num(sn, "mag"), sn["type"].as_str()), (0.35, 19.0, "catalogue galaxy"));
    // The ellipse of the PNG, SVG and DS9 is the published one, at the measured centre of d6: 0.12 arcmin of major axis,
    // axis ratio 0.7, at 0.262 arcseconds per pixel.
    let d6 = row(&rows, "d6");
    let scale = report["image"]["arcsec_per_pixel"].as_f64().unwrap();
    let a = 0.12 * 30.0 / scale;
    assert_eq!(d6["mark_shape"], "ellipse");
    assert!((num(d6, "mark_a_pixels") - a).abs() < 0.01 && (num(d6, "mark_b_pixels") - 0.7 * a).abs() < 0.01, "{d6:?}");
    let regions = ds9(&std::fs::read_to_string(d.join("g.reg")).unwrap());
    assert!((regions[0].args[2] - a).abs() < 0.01 && (regions[0].args[3] - 0.7 * a).abs() < 0.01);
    assert!(regions[0].props.contains("tag={galaxy}"));
    assert!((regions[0].args[0] - num(d6, "x")).abs() < 1e-3, "at the measured centre, not at the catalogue's");
    // A star is not a galaxy: the other way round shows the star on d1 and no galaxy
    let star = controls(&["--type", "star"]);
    assert_eq!(star.iter().map(|r| r["name"].as_str()).collect::<Vec<_>>(), ["d1"]);
    assert_eq!(star[0]["match_kind"], "star");
    // No kind with a mark: nothing is shown and nothing breaks
    let none = controls(&["--type", "transient"]);
    assert!(none.is_empty());
}

#[test]
fn a_type_keeps_an_ambiguity_with_candidates_of_another_type() {
    let d = scratch("type-ambiguity");
    // A star 0.4 arcseconds from d6, next to the galaxy that is on it
    let text =
        format!("{}150.1058092,2.1931705,StarNear,star,,,,,,,controls\n", std::fs::read_to_string(CONTROLS).unwrap());
    std::fs::write(d.join("c.csv"), text).unwrap();
    let c = d.join("c.csv").display().to_string();
    let with = |t: &[&str]| {
        let mut a = vec![SKY, "--catalogue", c.as_str(), "--format", "csv"];
        a.extend(t);
        csv_rows(&String::from_utf8(ok(&a).stdout).unwrap())
    };
    let all = with(&[]);
    let group: Vec<&str> = all.iter().filter(|r| r["class"] == "ambiguous").map(|r| r["name"].as_str()).collect();
    assert_eq!(group.len(), 3, "{group:?}");
    for t in ["galaxy", "star"] {
        let rows = with(&["--type", t]);
        let g: Vec<&str> = rows.iter().filter(|r| r["class"] == "ambiguous").map(|r| r["name"].as_str()).collect();
        assert_eq!(g.len(), 3, "--type {t} keeps the whole ambiguity, with the candidate of the other type: {g:?}");
        assert!(g.contains(&"StarNear") && g.contains(&"Galaxy QA") && g.contains(&"d6"));
        assert!(rows.iter().all(|r| r["match_name"].is_empty() || r["name"] == "d1"), "no pairing is chosen inside it");
    }
    assert!(
        with(&["--type", "transient"]).iter().all(|r| r["class"] != "ambiguous"),
        "a type that nobody in the group has hides it"
    );
}

#[test]
fn a_match_that_does_not_agree_keeps_its_measured_mark_and_says_so() {
    let d = scratch("low");
    // The galaxy is 2 arcseconds from d6 with a radius of 3 and an error of 0.2: 8 sigma
    std::fs::write(
        d.join("c.csv"),
        "name,ra,dec,kind,diameter,axis_ratio,angle,mag\nFar,150.1062537,2.1931705,galaxy,0.12,0.7,30,18\n",
    )
    .unwrap();
    let r = csv_rows(
        &String::from_utf8(
            ok(&[
                SKY,
                "--catalogue",
                &d.join("c.csv").display().to_string(),
                "--match-radius",
                "3",
                "--wcs-error",
                "0.2",
                "--type",
                "galaxy",
                "--format",
                "csv",
            ])
            .stdout,
        )
        .unwrap(),
    );
    let d6 = row(&r, "d6");
    assert_eq!(d6["match_confidence"], "low");
    assert!(num(d6, "match_sigma") > 3.0);
    assert!(d6["mark_basis"].contains("measured in the image"), "{}", d6["mark_basis"]);
    assert_ne!(d6["mark_shape"], "square");
    let siril = csv_rows(
        &String::from_utf8(
            ok(&[
                SKY,
                "--catalogue",
                &d.join("c.csv").display().to_string(),
                "--match-radius",
                "3",
                "--wcs-error",
                "0.2",
                "--type",
                "galaxy",
                "--format",
                "siril",
            ])
            .stdout,
        )
        .unwrap(),
    );
    assert!(siril[0]["type"].ends_with("(low)"), "{:?}", siril[0]);
}

// ---------------------------------------------------------------------------------------------------------------------
// Large catalogues and saved detections

fn detect_csv(dir: &Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_astrocrab")).args(["detect", SKY]).output().unwrap();
    assert!(out.status.success());
    let path = dir.join("det.csv").display().to_string();
    std::fs::write(&path, &out.stdout).unwrap();
    path
}

/// The columns that say what each mark is, and who it is paired with
fn identity(rows: &Rows) -> Vec<Vec<String>> {
    let cols = ["id", "class", "name", "match_name", "match_confidence", "group", "group_members", "flags"];
    rows.iter().map(|r| cols.iter().map(|c| r[*c].clone()).collect()).collect()
}

#[test]
fn saved_detections_give_the_same_marks_as_measuring_them_again() {
    let dir = scratch("saved");
    let det = detect_csv(&dir);
    let p = |n: &str| dir.join(n).display().to_string();
    for (name, extra) in [("a", vec![]), ("b", vec!["--show", "detection,ambiguous"])] {
        let mut now = vec![SKY, "--catalogue", CONTROLS, "--format", "csv"];
        now.extend(&extra);
        let mut saved = now.clone();
        saved.extend(["--detections", det.as_str()]);
        let (a, b) = (ok(&now), ok(&saved));
        let (a, b) = (csv_rows(&String::from_utf8(a.stdout).unwrap()), csv_rows(&String::from_utf8(b.stdout).unwrap()));
        assert_eq!(identity(&a), identity(&b), "{name}: the same marks, paired with the same objects");
        for (x, y) in a.iter().zip(&b) {
            // The table of `detect` keeps 3 decimals of a pixel and 7 of a degree
            for k in ["x", "y"] {
                assert!((num(x, k) - num(y, k)).abs() < 1e-3, "{k}: {} {}", x[k], y[k]);
            }
            assert!((num(x, "ra") - num(y, "ra")).abs() < 1e-6 && (num(x, "dec") - num(y, "dec")).abs() < 1e-6);
        }
    }
    let said =
        String::from_utf8_lossy(&ok(&[SKY, "--detections", &det, "--offline", "--format", "csv"]).stderr).to_string();
    assert!(said.contains("not measured now"), "{said}");
    // A table that is not the one of `detect` is refused with what it lacks, and a bad number with its line
    std::fs::write(dir.join("short.csv"), "ra,dec,name\n150.1,2.2,d1\n").unwrap();
    let e = err(&[SKY, "--detections", &p("short.csv"), "--offline"]);
    assert!(e.contains("columns") && e.contains("fwhm_pixels") && e.contains("short.csv"), "{e}");
    let text = std::fs::read_to_string(&det).unwrap().replacen(",5.24,", ",wide,", 1);
    std::fs::write(dir.join("bad.csv"), text).unwrap();
    let e = err(&[SKY, "--detections", &p("bad.csv"), "--offline"]);
    assert!(e.contains("line 2") && e.contains("fwhm_pixels is not a number"), "{e}");
}

/// The marks with a catalogue that is only read for what is near a detection, and with the whole catalogue made into
/// objects (a report asks for that), in a field with this WCS: they must be the same to the last column.
fn lean_equals_whole(tag: &str, wcs: Wcs) {
    let dir = scratch(tag);
    let stars: Vec<Star> = (0..6).map(|k| star(40.0 + 40.0 * k as f64, 100.0 + 5.0 * k as f64, 600.0)).collect();
    let image = fits(&dir, "l.fits", 300, &stars, &wcs.cards(), &[]);
    // Near each star, an object that agrees, one that is a second candidate, and fill that is far from everything; a
    // repeated row, a row that cannot be read, a row with no name, and objects off the image.
    let mut rows = String::from("name,ra,dec,kind,mag\n");
    for (k, s) in stars.iter().enumerate() {
        let (ra, dec) = wcs.to_sky(s.x + 0.3, s.y);
        rows += &format!("Near{k},{ra:.8},{dec:.8},star,1{k}\n");
        if k % 3 == 0 {
            let (ra, dec) = wcs.to_sky(s.x + 1.5, s.y + 1.0);
            rows += &format!("Twin{k},{ra:.8},{dec:.8},galaxy,\n");
        }
    }
    for k in 0..40 {
        let (ra, dec) = wcs.to_sky(15.0 + 6.1 * k as f64, 20.0 + 1.7 * k as f64);
        rows += &format!("Fill{k},{ra:.8},{dec:.8},star,\n");
    }
    let (ra, dec) = wcs.to_sky(80.0, 105.0);
    rows += &format!("Near1,{ra:.8},{dec:.8},star,11\n");
    rows += &format!("Near1,{ra:.8},{dec:.8},star,11\n");
    rows += "Broken,150.0,north,star,\n";
    rows += &format!(",{ra:.8},{:.8},,\n", dec - 0.0001);
    rows += "Far,10.0,50.0,star,\nFar2,150.0,50.0,star,\n";
    std::fs::write(dir.join("c.csv"), rows).unwrap();
    let p = |n: &str| dir.join(n).display().to_string();
    let lean = ok(&[
        &image,
        "--catalogue",
        &p("c.csv"),
        "--show",
        "detection,ambiguous",
        "--csv",
        &p("a.csv"),
        "--format",
        "csv",
    ]);
    // Asking for the report needs every object of the area, so it is made the long way
    let long = ok(&[
        &image,
        "--catalogue",
        &p("c.csv"),
        "--show",
        "detection,ambiguous",
        "--csv",
        &p("b.csv"),
        "--report",
        &p("r.json"),
        "--format",
        "csv",
    ]);
    let (a, b) =
        (std::fs::read_to_string(dir.join("a.csv")).unwrap(), std::fs::read_to_string(dir.join("b.csv")).unwrap());
    assert_eq!(a, b, "the same marks, to the last column");
    assert_eq!(lean.stdout, long.stdout);
    let rows = csv_rows(&a);
    assert!(rows.iter().filter(|r| has(r, "match_name")).count() >= 3, "the test pairs something");
    assert!(rows.iter().any(|r| r["class"] == "ambiguous"), "and leaves something ambiguous");
    assert!(
        rows.iter().any(|r| has(r, "match_chance")),
        "and the chance of a coincidence is known: the catalogue is dense enough"
    );
    // What was refused is told in both, and the objects read are the same
    let (la, lb) =
        (String::from_utf8_lossy(&lean.stderr).to_string(), String::from_utf8_lossy(&long.stderr).to_string());
    assert!(la.contains("1 rows") && la == lb, "{la}\n{lb}");
    let report: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("r.json")).unwrap()).unwrap();
    assert_eq!(report["catalogue"]["summary"]["rejected_count"], 1);
    assert!(report["catalogue"]["summary"]["objects_read"].as_u64().unwrap() > 50);
}

#[test]
fn a_large_catalogue_only_for_pairing_gives_what_the_whole_one_gives() {
    lean_equals_whole("lean", Wcs::new(300, 0.4, 0.0, false));
}

#[test]
fn the_same_where_right_ascension_wraps_and_at_the_poles() {
    // Across RA = 0, with the field turned; at a declination that makes the degrees of right ascension short; and over the pole
    let wcs = |ra: f64, dec: f64, turn: f64| Wcs { crval: (ra, dec), ..Wcs::new(300, 0.4, turn, false) };
    lean_equals_whole("lean-ra0", wcs(0.0, 2.0, 0.0));
    lean_equals_whole("lean-ra360", wcs(359.9999, -10.0, 33.0));
    lean_equals_whole("lean-high-dec", wcs(150.0, 89.99, 0.0));
    lean_equals_whole("lean-pole", wcs(10.0, 90.0, 71.0));
    lean_equals_whole("lean-south", wcs(200.0, -89.995, 0.0));
}

#[test]
fn counts_are_said_in_the_singular_when_there_is_one() {
    let one = String::from_utf8(ok(&[SKY, "--offline", "--crop", "105", "1", "120", "8"]).stdout).unwrap();
    assert!(one.contains("Marks      1 detection (0 with one"), "{one}");
    assert!(one.contains("0 ambiguous marks in 0 groups"), "{one}");
    let dir = scratch("singular");
    let wcs = Wcs::new(120, 0.4, 0.0, false);
    let image = fits(&dir, "s.fits", 120, &[star(50.0, 60.0, 700.0), star(55.0, 60.0, 700.0)], &wcs.cards(), &[]);
    let (ra, dec) = wcs.to_sky(52.5, 60.0);
    std::fs::write(dir.join("c.csv"), format!("name,ra,dec\nMid,{ra:.8},{dec:.8}\n")).unwrap();
    let out = String::from_utf8(
        ok(&[&image, "--catalogue", &dir.join("c.csv").display().to_string(), "--match-radius", "2"]).stdout,
    )
    .unwrap();
    assert!(out.contains("3 ambiguous marks in 1 group\n"), "{out}");
}

/// Regression of phase 3: every export of `annotate` could be pointed at the image that was read, and wrote over it. The
/// image, a link to it and any FITS file are now refused before anything is read, with the image untouched.
#[test]
fn no_export_can_overwrite_an_image() {
    let dir = scratch("overwrite");
    let image = dir.join("sky.fits");
    std::fs::copy(SKY, &image).unwrap();
    let before = std::fs::read(&image).unwrap();
    let image = image.to_str().unwrap().to_string();
    let link = dir.join("link.csv");
    alias(&image, &link);
    let hard = dir.join("hard.csv");
    std::fs::hard_link(&image, &hard).unwrap();
    let copy = dir.join("copy.reg");
    std::fs::copy(&image, &copy).unwrap();
    for option in ["--png", "--svg", "--csv", "--siril", "--ds9", "--report"] {
        for target in [image.as_str(), link.to_str().unwrap(), hard.to_str().unwrap(), copy.to_str().unwrap(), "x.fits"]
        {
            let e = err(&[&image, "--offline", option, target]);
            assert!(e.contains("never writes") || e.contains("never needs"), "{option} {target}: {e}");
            assert_eq!(std::fs::read(&image).unwrap(), before, "{option} {target} changed the image");
        }
    }
    // And with another name it still works
    let csv = dir.join("marks.csv");
    ok(&[&image, "--offline", "--csv", csv.to_str().unwrap()]);
    assert!(csv.is_file());
}

#[test]
fn offline_field_lists_keep_unique_and_ambiguous_evidence_on_replay() {
    use serde_json::json;
    let f = field("saved-multi", 21.0, false);
    let p = |name: &str| f.dir.join(name).display().to_string();
    let (a, b) = f.wcs.to_sky(60.3, 70.6);
    let (c, d) = f.wcs.to_sky(200.7, 80.2);
    let (e, g) = f.wcs.to_sky(100., 150.);
    let header = "name,ra,dec,source,kind,z,mag,band,error_arcsec\n";
    std::fs::write(
        p("a.csv"),
        format!("{header}Near,{a},{b},blue,galaxy,0.12,16,B,0.1\nTwin,{c},{d},blue,star,,14,B,0.2\n"),
    )
    .unwrap();
    std::fs::write(
        p("b.csv"),
        format!("{header}Twin,{c},{d},infrared,star,,13,J,0.1\nAlone,{e},{g},infrared,star,,12,J,0.2\n"),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args([
            "field",
            &f.image,
            "--offline",
            "--threads",
            "1",
            "--catalogue",
            &p("a.csv"),
            "--catalogue",
            &p("b.csv"),
            "--save-catalogue",
            &p("both.json"),
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let args = [
        &*f.image,
        "--offline",
        "--threads",
        "1",
        "--catalogue",
        &p("both.json"),
        "--report",
        &p("first.json"),
        "--csv",
        &p("marks.csv"),
    ];
    let table = String::from_utf8(ok(&args).stdout).unwrap();
    assert!(
        table.contains("Local catalogue only") && table.contains("1 measured detection and 2 catalogue rows"),
        "{table}"
    );
    for name in ["[blue] record 1", "[blue] record 2", "[infrared] record 3", "[infrared] record 4"] {
        assert!(table.contains(name), "{table}");
    }
    let report: Value = serde_json::from_slice(&std::fs::read(p("first.json")).unwrap()).unwrap();
    assert_eq!(report["catalogue"]["summary"]["saved"]["services"][1]["source"], "infrared");
    assert_ne!(report["catalogue"]["complete"], true);
    assert!(!report["notes"].to_string().contains("every mark is a detection"));
    let marks = report["objects"].as_array().unwrap();
    let near = marks.iter().find(|r| r["catalogue_match"]["name"] == "Near").unwrap();
    assert!(near["redshift"].is_null());
    let m = &near["catalogue_match"];
    assert_eq!(m["sources"], json!(["blue"]));
    assert_eq!(m["redshift_source"], "blue");
    assert_eq!(m["magnitude"]["service"], "blue");
    assert_eq!(m["field_origin"], json!({"service_id":1,"id":1,"row":1}));
    assert!((m["ra"].as_f64().unwrap() - a).abs() < 1e-10);
    let csv = csv_rows(&std::fs::read_to_string(p("marks.csv")).unwrap());
    let r = csv.iter().find(|r| r["match_name"] == "Near").unwrap();
    assert_eq!(r["match_sources"], "blue");
    assert_eq!(r["match_redshift_source"], "blue");
    assert_eq!(r["match_mag_source"], "blue");
    assert_eq!(r["match_error_arcsec"], "0.1");
    assert!(!has(r, "redshift") && !has(r, "catalogue_sources"));
    let group: Vec<_> = csv.iter().filter(|r| r["class"] == "ambiguous").collect();
    assert_eq!(group.len(), 3);
    assert!(group.iter().all(|r| r["group"] == "1" && !has(r, "match_name")));
    assert!(group.iter().all(|r| r["group_catalogue_rows"] == "2" && r["group_catalogue_positions"] == "1"));
    assert!(table.contains("2 rows at 1 position"));
    assert!(table.contains("Marks      6 detections") && table.contains("14.00 B") && table.contains("13.00 J"));
    assert_eq!(report["counts"]["displayed_detections"], 6);
    let blue = marks.iter().find(|r| r["field_origin"]["id"] == 2).unwrap();
    assert_eq!(blue["magnitude"]["band"], "B");
    assert_eq!(blue["magnitude"]["service"], "blue");
    assert!(group.iter().any(|r| r["catalogue_band"] == "J" && r["catalogue_mag_source"] == "infrared"));
    for (id, source) in [("2", "blue"), ("3", "infrared")] {
        assert!(
            group.iter().any(|r| r["name"] == "Twin" && r["field_record_id"] == id && r["catalogue_sources"] == source)
        );
    }
    let replay = ok(&[&f.image, "--catalogue", &p("first.json"), "--offline", "--format", "csv"]);
    assert_eq!(csv_rows(&String::from_utf8(replay.stdout).unwrap()), csv);
    assert!(!String::from_utf8_lossy(&replay.stderr).contains("every mark is a detection"));

    // A cut service may still return valid rows. Retain its status and do
    // not let omission of an undated moving row shift the other row IDs.
    let mut cut: Value = serde_json::from_slice(&std::fs::read(p("both.json")).unwrap()).unwrap();
    cut["catalogue"]["services"][0]["status"] = json!("truncated");
    cut["catalogue"]["services"][0]["reason"] = json!("row limit");
    cut["catalogue"]["objects"][0]["proper_motion"] =
        json!({"reference":{"ra":a,"dec":b},"ref_epoch":2000.0,"pmra":12.0,"pmdec":0.0});
    cut["catalogue"]["objects"][1]["reliable"] = json!(false);
    std::fs::write(p("cut.json"), cut.to_string()).unwrap();
    let result = run(&[&f.image, "--offline", "--catalogue", &p("cut.json"), "--format", "json"]);
    assert_eq!(result.status.code(), Some(3));
    let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(doc["catalogue"]["complete"], false);
    assert_eq!(doc["catalogue"]["summary"]["saved"]["services"][0]["reason"], "row limit");
    assert!(doc["notes"].to_string().contains("truncated"));
    let twin = doc["catalogue"]["objects"].as_array().unwrap().iter().find(|o| o["field_origin"]["id"] == 2).unwrap();
    assert_eq!(twin["name"], "Twin");
    assert_eq!(twin["reliable"], false);
    assert_eq!(doc["catalogue"]["summary"]["proper_motion"]["without_image_epoch"], 1);
    let partial = run(&[&f.image, "--offline", "--catalogue", &p("cut.json")]);
    assert_eq!(partial.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&partial.stdout).contains("Saved blue response truncated"));
    let shifted = f.wcs.to_sky(200.9, 80.4);
    cut["catalogue"]["objects"][2]["ra"] = json!(shifted.0);
    cut["catalogue"]["objects"][2]["dec"] = json!(shifted.1);
    std::fs::write(p("offset.json"), cut.to_string()).unwrap();
    let result = run(&[&f.image, "--offline", "--catalogue", &p("offset.json"), "--format", "json"]);
    let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
    let groups: Vec<_> = doc["objects"].as_array().unwrap().iter().filter(|o| o["class"] == "ambiguous").collect();
    assert_eq!(groups.len(), 3);
    assert!(groups.iter().all(|o| o["ambiguity"]["catalogue_rows"] == 2 && o["ambiguity"]["catalogue_positions"] == 2));
    let det = groups.iter().find(|o| o["position"]["basis"] == "measured").unwrap();
    assert!(det["catalogue_match"].is_null() && det["magnitude"].is_null());
}
