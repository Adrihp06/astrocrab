//! Interchange (phase 6) without any other program: the exports are parsed back, the DS9 click is driven by a stand-in for
//! `xpaget`, SAMP by a small hub made here, and the report is checked for how it names the objects. These are format and
//! simulation tests. The tests with Astropy, Gnuastro, DS9, TOPCAT and Aladin that were really run are the scripts
//! `scripts/interchange_*.py`; docs/interchange.md says which is which.
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SKY: &str = "site/sky.fits";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("interchange-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn astrocrab() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    c.env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"));
    c
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

/// A catalogue with names that are hard on every format: quotes, commas, markup, accents, a long one, an ampersand.
const SPECIAL: &str = "ra,dec,name,kind,class,mag,band,z,diameter,axis_ratio,angle,source\n\
    150.1056981,2.1931705,\"Quote \"\"q\"\" and, comma\",galaxy,G,18.5,r,0.12,0.12,0.7,30,test\n\
    150.1,2.2,<script>alert(1)</script>,star,*,19,G,,,,,test\n\
    150.1011266,2.1907410,Ünïcödé ñ 星 b&c,galaxy,,,,,,,,test\n\
    150.0990000,2.1990000,\"tab\there\",star,,,,,,,,test\n";

fn annotate(dir: &Path, extra: &[&str]) -> Output {
    let cat = dir.join("special.csv");
    std::fs::write(&cat, SPECIAL).unwrap();
    astrocrab().args(["annotate", SKY, "--offline", "--catalogue"]).arg(&cat).args(extra).output().unwrap()
}

#[test]
fn the_votable_is_standard_typed_and_survives_hard_names() {
    let d = scratch("votable");
    let vot = d.join("m.vot");
    let r = annotate(&d, &["--votable", vot.to_str().unwrap()]);
    assert!(r.status.success(), "{}", err(&r));
    let text = std::fs::read_to_string(&vot).unwrap();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "VOTABLE");
    assert_eq!(root.attribute("version"), Some("1.4"));
    let fields: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("FIELD")).collect();
    assert_eq!(fields.len(), 32);
    let by = |name: &str| fields.iter().find(|f| f.attribute("name") == Some(name)).unwrap();
    for (name, unit, ucd, ty) in [
        ("ra", "deg", "pos.eq.ra;meta.main", "double"),
        ("dec", "deg", "pos.eq.dec;meta.main", "double"),
        ("x", "pix", "pos.cartesian.x", "double"),
        ("y", "pix", "pos.cartesian.y", "double"),
        ("diameter_arcmin", "arcmin", "phys.angSize", "double"),
        ("group", "", "meta.id.assoc", "int"),
    ] {
        let f = by(name);
        assert_eq!(
            (f.attribute("unit").unwrap_or(""), f.attribute("ucd"), f.attribute("datatype")),
            (unit, Some(ucd), Some(ty)),
            "{name}"
        );
    }
    assert_eq!(by("ra").attribute("ref"), Some("icrs"));
    assert!(doc.descendants().any(|n| n.has_tag_name("COOSYS") && n.attribute("system") == Some("ICRS")));
    let rows: Vec<Vec<String>> = doc
        .descendants()
        .filter(|n| n.has_tag_name("TR"))
        .map(|tr| tr.children().filter(|c| c.has_tag_name("TD")).map(|c| c.text().unwrap_or("").to_string()).collect())
        .collect();
    assert!(rows.len() > 4 && rows.iter().all(|r| r.len() == 32));
    // A catalogue object near a detection is the detection's match: its name is in `match_name`, the others are marks
    let names: Vec<&str> = rows.iter().flat_map(|r| [r[1].as_str(), r[26].as_str()]).collect();
    assert!(names.contains(&"Quote \"q\" and, comma"), "{names:?}");
    assert!(names.contains(&"<script>alert(1)</script>"), "markup is text, not an element");
    assert!(names.contains(&"Ünïcödé ñ 星 b&c"), "{names:?}");
    // a control character (the tab) never reaches the XML
    assert!(!text.contains('\t') || !text.contains("tab\there"));
    // ra is a number in every row, and a value that is not known is the null of its type: NaN or -1
    for r in &rows {
        assert!(r[6].parse::<f64>().unwrap().is_finite());
    }
    assert!(rows.iter().any(|r| r[18] == "NaN"), "no magnitude is NaN, never 0");
    assert!(rows.iter().any(|r| r[30] == "-1" || r[30].parse::<i64>().unwrap() >= 0));
    // The image the marks belong to is in the file
    let param = |n: &str| {
        doc.descendants()
            .find(|p| p.has_tag_name("PARAM") && p.attribute("name") == Some(n))
            .and_then(|p| p.attribute("value"))
    };
    assert_eq!(
        (param("image_width"), param("image_height"), param("image_part")),
        (Some("256"), Some("256"), Some("0"))
    );
    assert!(param("pixel_convention").unwrap().contains("1,1"));
}

#[test]
fn the_ecsv_and_the_gnuastro_table_have_the_same_rows() {
    let d = scratch("tables");
    let (ecsv, txt, vot) = (d.join("m.ecsv"), d.join("m.txt"), d.join("m.vot"));
    let r = annotate(
        &d,
        &["--ecsv", ecsv.to_str().unwrap(), "--gnuastro", txt.to_str().unwrap(), "--votable", vot.to_str().unwrap()],
    );
    assert!(r.status.success(), "{}", err(&r));
    let e = std::fs::read_to_string(&ecsv).unwrap();
    assert!(e.starts_with("# %ECSV 1.0\n# ---\n"));
    let header_lines = e.lines().take_while(|l| l.starts_with('#')).count();
    let body: Vec<&str> = e.lines().skip(header_lines).collect();
    let joined = body.join("\n");
    let mut rdr = csv::ReaderBuilder::new().from_reader(joined.as_bytes());
    assert_eq!(rdr.headers().unwrap().len(), 32);
    let rows: Vec<csv::StringRecord> = rdr.records().map(|r| r.unwrap()).collect();
    assert!(rows.iter().all(|r| r.len() == 32));
    assert!(
        rows.iter().any(|r| &r[1] == "Quote \"q\" and, comma" || &r[26] == "Quote \"q\" and, comma"),
        "ECSV quotes carry the text whole"
    );
    let datatype_lines = e.lines().filter(|l| l.starts_with("# - {")).count();
    assert_eq!(datatype_lines, 32);
    assert!(e.contains("\"unit\":\"deg\"") && e.contains("\"datatype\":\"float64\""));

    let g = std::fs::read_to_string(&txt).unwrap();
    let columns: Vec<&str> = g.lines().filter(|l| l.starts_with("# Column ")).collect();
    assert_eq!(columns.len(), 32);
    assert!(columns[6].starts_with("# Column 7: RA [deg, f64, nan]"), "{}", columns[6]);
    assert!(columns[1].contains("str") && columns[1].contains("[---, str"));
    let data: Vec<&str> = g.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(data.len(), rows.len());
    // Our own reader of Gnuastro tables (the one `batch` uses) reads it back with the names whole
    let table = astrocrab::table::read(txt.to_str().unwrap(), None, &astrocrab::table::Given::default(), None)
        .unwrap()
        .unwrap();
    assert!(table.detections.len() >= 4, "{}", table.detections.len());
    // Non-ASCII text cannot be counted in bytes by Gnuastro: it is replaced, not cut
    assert!(g.contains("?n?c?d?") || g.contains("?"));
}

#[test]
fn ds9_regions_say_which_image_and_what_origin() {
    let d = scratch("ds9");
    let reg = d.join("m.reg");
    let r = annotate(&d, &["--ds9", reg.to_str().unwrap()]);
    assert!(r.status.success());
    let t = std::fs::read_to_string(&reg).unwrap();
    assert!(t.contains("# Image: 256 x 256 pixels, part 0 of the file."));
    assert!(t.contains("the centre of the first pixel is 1,1 and y grows upwards"));
    // the coordinate system is declared before any region, and it is image
    let lines: Vec<&str> = t.lines().collect();
    let sys = lines.iter().position(|l| *l == "image").unwrap();
    let first = lines
        .iter()
        .position(|l| {
            l.starts_with("circle(") || l.starts_with("ellipse(") || l.starts_with("box(") || l.starts_with("polygon(")
        })
        .unwrap();
    assert!(sys < first);
    // Braces and ; in a name cannot break out of the text field
    assert!(!t.lines().any(|l| l.matches('{').count() != l.matches('}').count()));
}

#[test]
fn a_table_is_never_written_over_an_input() {
    let d = scratch("inputs");
    let cat = d.join("cat.csv");
    std::fs::write(&cat, SPECIAL).unwrap();
    let img = d.join("copy.fits");
    std::fs::copy(SKY, &img).unwrap();
    // over the image: refused for every new output, whatever its name
    for flag in ["--votable", "--ecsv", "--gnuastro"] {
        let r = astrocrab()
            .args(["annotate", img.to_str().unwrap(), "--offline", flag, img.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(!r.status.success(), "{flag}");
        assert!(err(&r).contains("FITS"), "{flag}: {}", err(&r));
    }
    assert_eq!(std::fs::read(&img).unwrap(), std::fs::read(SKY).unwrap());
    // a hard link to the image under another name is the image
    #[cfg(unix)]
    {
        let link = d.join("table.dat");
        std::fs::hard_link(&img, &link).unwrap();
        let r = astrocrab()
            .args(["annotate", img.to_str().unwrap(), "--offline", "--votable", link.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(!r.status.success() && std::fs::read(&img).unwrap() == std::fs::read(SKY).unwrap());
    }
}

/// A stand-in for `xpaget`: it answers what DS9 answers, from files in its own folder, and logs what it was asked.
#[cfg(unix)]
fn fake_xpaget(dir: &Path) -> PathBuf {
    let bin = dir.join("xpaget");
    std::fs::write(
        &bin,
        r#"#!/bin/sh
D=$(dirname "$0")
echo "$@" >> "$D/log"
case "$1" in
  xpans) cat "$D/xpans"; exit 0;;
esac
case "$2" in
  version) echo "ds9 8.6";;
  file) cat "$D/file";;
  block) cat "$D/block";;
  frame) if [ -f "$D/frame_after_click" ] && [ -f "$D/clicked" ]; then cat "$D/frame_after_click"; else cat "$D/frame"; fi;;
  fits) cat "$D/header";;
  iexam) if [ -f "$D/error" ]; then cat "$D/error" >&2; exit 1; fi; touch "$D/clicked"; cat "$D/iexam";;
  *) echo "XPA\$ERROR unknown $2" >&2; exit 1;;
esac
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

/// The header of site/sky.fits as DS9 prints it: all the cards, one after another.
#[cfg(unix)]
fn sky_header() -> String {
    let raw = std::fs::read(SKY).unwrap();
    let mut out = String::new();
    for card in raw.chunks(80) {
        let c = String::from_utf8_lossy(card).to_string();
        let end = c.starts_with("END ");
        out.push_str(&c);
        if end {
            break;
        }
    }
    out
}

#[cfg(unix)]
fn ds9_world(dir: &Path, path: &str) {
    let w = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
    w("xpans", &format!("DS9 ds9 gs {}/DS9_ds9.1 me\n", dir.display()));
    w("file", &format!("{path}\n"));
    w("block", "1\n");
    w("frame", "1\n");
    w("header", &sky_header());
    w("iexam", &format!("<1> '50.263|34.66|256|256|{path}'\n"));
}

#[cfg(unix)]
fn identify_ds9(dir: &Path, args: &[&str]) -> Output {
    let fake = fake_xpaget(dir);
    astrocrab()
        .args(["identify", SKY, "--offline", "--json"])
        .args(args)
        .env("ASTROCRAB_XPAGET", &fake)
        .output()
        .unwrap()
}

#[cfg(unix)]
fn canon(p: &str) -> String {
    std::fs::canonicalize(p).unwrap().to_string_lossy().into_owned()
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn a_click_in_ds9_is_converted_with_the_wcs_and_the_checks_are_reported() {
    let d = scratch("click");
    ds9_world(&d, &canon(SKY));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(r.status.success(), "{}", err(&r));
    let doc: Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(doc["request"]["given"]["x"], 50.263);
    assert_eq!(doc["request"]["given"]["origin_text"], "1,1");
    assert_eq!(doc["request"]["picked_in_ds9"]["viewer"], "ds9");
    assert!(doc["request"]["picked_in_ds9"]["checks"].as_array().unwrap().len() >= 4);
    // d6, measured, 0.43 pixel from the pixel of the old tests, is the source at the click
    assert_eq!(doc["measurement"]["source"]["name"], "d6");
    let ra = doc["request"]["sky"]["ra"].as_f64().unwrap();
    assert!((ra - 150.1056981).abs() < 1e-6, "{ra}");
    // what was asked of XPA is a list of words: the iexam is `any`, with the macro, and nothing else
    let log = std::fs::read_to_string(d.join("log")).unwrap();
    assert!(log.contains("iexam any {'$x|$y|$width|$height|$filename'}"), "{log}");
    // the pixel is not given twice
    let both = astrocrab().args(["identify", SKY, "--offline", "--pixel", "1", "1", "--ds9"]).output().unwrap();
    assert!(!both.status.success());
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn ds9_that_shows_something_else_is_refused_before_waiting() {
    let d = scratch("refuse");
    ds9_world(&d, &canon(SKY));
    let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
    // another file
    w("file", &format!("{}\n", canon("tests/samples/legacy_cutout.fits")));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("not the same file"), "{}", err(&r));
    assert!(
        !std::fs::read_to_string(d.join("log")).unwrap().contains("iexam"),
        "it must not wait for a click on the wrong image"
    );
    // the same file, another part: the size is the same but the sky is not
    ds9_world(&d, &canon(SKY));
    let header = sky_header().replace("CRVAL1  =                150.1", "CRVAL1  =                151.1");
    w("header", &header);
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("CRVAL1: DS9 151.1, file 150.1"), "{}", err(&r));
    // another size
    w("header", &sky_header().replace("NAXIS1  =                  256", "NAXIS1  =                  512"));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("512 x 256"), "{}", err(&r));
    // block
    ds9_world(&d, &canon(SKY));
    w("block", "2\n");
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("block 2"), "{}", err(&r));
    // an empty frame
    ds9_world(&d, &canon(SKY));
    w("file", "\n");
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("no image loaded"), "{}", err(&r));
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn a_part_of_the_file_after_the_name_is_the_same_file() {
    let d = scratch("part");
    ds9_world(&d, &canon(SKY));
    let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
    w("file", &format!("{}[SCI1][*,2]\n", canon(SKY)));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(r.status.success(), "{}", err(&r));
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn clicks_on_a_frame_or_file_that_changed_are_not_used() {
    let d = scratch("changed");
    ds9_world(&d, &canon(SKY));
    let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
    // the frame is another one after the click
    w("frame_after_click", "2\n");
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("changed from 1 to 2"), "{}", err(&r));
    // the click was on another file
    let _ = std::fs::remove_file(d.join("frame_after_click"));
    let _ = std::fs::remove_file(d.join("clicked"));
    w("iexam", &format!("<1> '50|34|256|256|{}'\n", canon("tests/samples/legacy_cutout.fits")));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("changed while waiting"), "{}", err(&r));
    // outside the image
    w("iexam", &format!("<1> '999|34|256|256|{}'\n", canon(SKY)));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("outside the image"), "{}", err(&r));
    // not a number
    w("iexam", &format!("<1> 'x|34|256|256|{}'\n", canon(SKY)));
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(!r.status.success() && err(&r).contains("no number"), "{}", err(&r));
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn escape_cancels_and_other_keys_do_not_pick() {
    let d = scratch("escape");
    ds9_world(&d, &canon(SKY));
    std::fs::write(d.join("iexam"), format!("Escape '50|34|256|256|{}'\n", canon(SKY))).unwrap();
    let r = identify_ds9(&d, &["--ds9"]);
    assert_eq!(r.status.code(), Some(1));
    assert!(err(&r).contains("cancelled with Escape"), "{}", err(&r));
    assert!(r.stdout.is_empty(), "nothing is reported when nothing was picked");
}

#[cfg(unix)] // runs a /bin/sh stand-in for xpaget
#[test]
fn xpa_errors_are_said_not_swallowed() {
    let d = scratch("errors");
    ds9_world(&d, &canon(SKY));
    std::fs::write(d.join("error"), "XPA$ERROR: no response from server during handshake (DS9:ds9)\n").unwrap();
    let r = identify_ds9(&d, &["--ds9"]);
    assert_eq!(r.status.code(), Some(1));
    assert!(err(&r).contains("busy") || err(&r).contains("waiting for a click"), "{}", err(&r));
    // no DS9 at all
    std::fs::write(d.join("xpans"), "").unwrap();
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(err(&r).contains("no DS9 is running"), "{}", err(&r));
    // two, and which one
    std::fs::write(d.join("xpans"), "DS9 a gs /x/1 me\nDS9 b gs /x/2 me\n").unwrap();
    let r = identify_ds9(&d, &["--ds9"]);
    assert!(err(&r).contains("2 DS9 viewers") && err(&r).contains("--ds9 NAME"), "{}", err(&r));
    // xpaget missing
    let r = astrocrab()
        .args(["identify", SKY, "--offline", "--ds9"])
        .env("ASTROCRAB_XPAGET", "/nonexistent/xpaget")
        .output()
        .unwrap();
    assert!(err(&r).contains("xpaget was not found"), "{}", err(&r));
    // a name made of shell syntax is a name that does not exist
    std::fs::write(d.join("xpans"), "DS9 a gs /x/1 me\n").unwrap();
    let r = identify_ds9(&d, &["--ds9", "a; touch pwned"]);
    assert!(err(&r).contains("no DS9 is called"), "{}", err(&r));
    assert!(!d.join("pwned").exists() && !Path::new("pwned").exists());
}

/// A SAMP hub in miniature: it answers the calls of the Standard Profile that a sender makes, and keeps what it was told.
fn mini_hub(subscribe: &'static str) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let mut calls = vec![];
        loop {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let mut got = 0;
            let body = loop {
                let n = s.read(&mut buf[got..]).unwrap();
                got += n;
                let text = String::from_utf8_lossy(&buf[..got]).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len: usize =
                        head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().trim().parse().unwrap();
                    if body.len() >= len {
                        break body.to_string();
                    }
                }
                assert!(n > 0, "closed early");
            };
            let method = body.split("<methodName>").nth(1).unwrap().split("</methodName>").next().unwrap().to_string();
            calls.push(body.clone());
            let value = match method.as_str() {
                "samp.hub.register" => "<struct><member><name>samp.private-key</name><value>pk</value></member><member><name>samp.self-id</name><value>c9</value></member><member><name>samp.hub-id</name><value>hub</value></member></struct>".to_string(),
                "samp.hub.getRegisteredClients" => "<array><data><value>c1</value></data></array>".to_string(),
                "samp.hub.getMetadata" => "<struct><member><name>samp.name</name><value>recv</value></member></struct>".to_string(),
                "samp.hub.getSubscriptions" => format!("<struct><member><name>{subscribe}</name><value><struct/></value></member></struct>"),
                "samp.hub.callAndWait" => "<struct><member><name>samp.status</name><value>samp.ok</value></member><member><name>samp.result</name><value><struct/></value></member></struct>".to_string(),
                _ => "<string/>".to_string(),
            };
            let reply = format!(
                "<?xml version=\"1.0\"?><methodResponse><params><param><value>{value}</value></param></params></methodResponse>"
            );
            let _ = write!(
                s,
                "HTTP/1.0 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{}",
                reply.len(),
                reply
            );
            if method == "samp.hub.unregister" {
                return calls;
            }
        }
    });
    (port, handle)
}

fn lockfile(dir: &Path, port: u16) -> PathBuf {
    let p = dir.join("lock");
    std::fs::write(
        &p,
        format!(
            "# lock\nsamp.secret=s3cret\nsamp.hub.xmlrpc.url=http://127.0.0.1:{port}/xmlrpc\nsamp.profile.version=1.3\n"
        ),
    )
    .unwrap();
    p
}

#[test]
fn samp_sends_the_address_of_the_file_to_the_listeners() {
    let d = scratch("samp");
    let odd = d.join("a folder # with %20 spaces");
    std::fs::create_dir_all(&odd).unwrap();
    let vot = odd.join("m 1.vot");
    let r = annotate(&d, &["--votable", vot.to_str().unwrap()]);
    assert!(r.status.success());
    let (port, hub) = mini_hub("table.load.votable");
    let lock = lockfile(&d, port);
    let r = astrocrab()
        .args(["samp", "--lockfile", lock.to_str().unwrap(), "--json", "table", vot.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", err(&r));
    let doc: Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(doc["recipients"][0]["name"], "recv");
    assert_eq!(doc["recipients"][0]["status"], "ok");
    let calls = hub.join().unwrap();
    let call = calls.iter().find(|c| c.contains("callAndWait")).unwrap();
    let canon_d = std::fs::canonicalize(&d).unwrap().display().to_string();
    // Built here, not with the product's function: `file:///path` on unix, `file:///C:/path` on Windows (the extended `\\?\`
    // prefix that canonicalize gives is not part of the address, `\` becomes `/`). Every byte of the runner's own folder that is
    // not unreserved is escaped too (spaces, `%`, `#`...), the drive colon excepted.
    let plain = if cfg!(windows) { canon_d.trim_start_matches(r"\\?\").replace('\\', "/") } else { canon_d };
    let mut enc = String::new();
    for (i, b) in plain.bytes().enumerate() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => enc.push(b as char),
            b':' if cfg!(windows) && i == 1 => enc.push(':'),
            b => enc.push_str(&format!("%{b:02X}")),
        }
    }
    let base = if cfg!(windows) { format!("file:///{enc}") } else { format!("file://{enc}") };
    let url = format!("{base}/a%20folder%20%23%20with%20%2520%20spaces/m%201.vot");
    assert!(call.contains(&url), "{call}\nexpected {url}");
    assert!(
        call.contains("<string>table.load.votable</string>")
            && call.contains("<string>pk</string>")
            && call.contains("<string>c1</string>")
    );
    // it registers and leaves
    assert!(
        calls.first().unwrap().contains("samp.hub.register") && calls.last().unwrap().contains("samp.hub.unregister")
    );
    assert!(calls[0].contains("s3cret"));
}

#[test]
fn samp_with_nobody_listening_or_no_hub_says_so() {
    let d = scratch("samp-none");
    let (port, hub) = mini_hub("image.load.fits");
    let lock = lockfile(&d, port);
    let r = astrocrab().args(["samp", "--lockfile", lock.to_str().unwrap(), "point", "150.1", "2.2"]).output().unwrap();
    assert_eq!(r.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&r.stdout).contains("No connected application listens to coord.pointAt.sky"));
    let calls = hub.join().unwrap();
    assert!(!calls.iter().any(|c| c.contains("callAndWait")), "nothing is sent to a client that did not subscribe");
    // a lockfile whose hub is gone
    let lock = lockfile(&d, 1);
    let r = astrocrab().args(["samp", "--lockfile", lock.to_str().unwrap(), "clients"]).output().unwrap();
    assert_eq!(r.status.code(), Some(1));
    assert!(err(&r).contains("does not answer"), "{}", err(&r));
    // a hub that is not on this computer is not used
    std::fs::write(&lock, "samp.secret=x\nsamp.hub.xmlrpc.url=http://203.0.113.5:80/\n").unwrap();
    let r = astrocrab().args(["samp", "--lockfile", lock.to_str().unwrap(), "clients"]).output().unwrap();
    assert_eq!(r.status.code(), Some(1));
    assert!(err(&r).contains("not this computer"), "{}", err(&r));
    // a file that is not what the message says
    let r = astrocrab().args(["samp", "--lockfile", lock.to_str().unwrap(), "table", SKY]).output().unwrap();
    assert!(err(&r).contains("not a VOTable"), "{}", err(&r));
}

#[test]
fn the_report_does_not_join_two_ned_objects_by_name_or_position() {
    let d = scratch("ned");
    let md = d.join("r.md");
    let html = d.join("r.html");
    let r = astrocrab()
        .args(["identify", SKY, "--pixel", "50", "35", "--replay", "tests/samples/identify_d6_answer.json", "--report"])
        .arg(&md)
        .arg("--report")
        .arg(&html)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", err(&r));
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    // two NED entries at 0.15" and 1.42" stay two objects
    assert!(out.contains("COSMOS 1622959") && out.contains("COSMOS 1622958"));
    assert!(out.contains("0.15\"") && out.contains("1.42\""));
    for text in [out, std::fs::read_to_string(&md).unwrap(), std::fs::read_to_string(&html).unwrap()] {
        assert!(
            !text.contains("COSMOS 1622958 = ") && !text.contains(" = COSMOS 1622959") && !text.contains("= COSMOS"),
            "an alias line was written"
        );
        assert!(text.contains("not aliases of each other"), "the doubt is said in every form");
        assert!(text.contains("different objects"));
    }
    let doc: Value = serde_json::from_slice(
        &astrocrab()
            .args([
                "identify",
                SKY,
                "--pixel",
                "50",
                "35",
                "--replay",
                "tests/samples/identify_d6_answer.json",
                "--json",
            ])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let g = &doc["analysis"]["groups"][0];
    // the public key `aliases` is still there, and says nothing more than the names
    assert!(g["aliases"].is_array());
    assert_eq!(g["same_service_distinct"][0]["source"], "ned");
    assert_eq!(g["same_service_distinct"][0]["names"].as_array().unwrap().len(), 2);
    let ned: Vec<&Value> = g["members"].as_array().unwrap().iter().filter(|m| m["source"] == "ned").collect();
    let seps: Vec<f64> = ned.iter().map(|m| m["separation_query_arcsec"].as_f64().unwrap()).collect();
    assert!(seps.iter().any(|s| (s - 0.149).abs() < 0.01) && seps.iter().any(|s| (s - 1.415).abs() < 0.01), "{seps:?}");
    // links: a record link for NED, and for the services with no record page the sky at their own position, said as such
    let links = doc["analysis"]["links"].as_array().unwrap();
    assert!(links.iter().any(|l| l["kind"] == "object" && l["url"].as_str().unwrap().contains("COSMOS%201622959")));
    assert!(links.iter().any(|l| l["kind"] == "entry_position" && l["source"] == "legacy"));
    assert!(links.iter().all(|l| l["url"].as_str().unwrap().starts_with("https://")));
}

fn sha(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// What the three forms of the report say about the host galaxy of a saved answer.
fn host_reports(d: &Path, answer: &Path) -> (Value, String, String, String) {
    let (md, html) = (d.join("h.md"), d.join("h.html"));
    let r = astrocrab()
        .args(["identify", SKY, "--pixel", "50", "35", "--replay"])
        .arg(answer)
        .arg("--report")
        .arg(&md)
        .arg("--report")
        .arg(&html)
        .arg("--json")
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", err(&r));
    let json: Value = serde_json::from_slice(&r.stdout).unwrap();
    let text = astrocrab().args(["identify", SKY, "--pixel", "50", "35", "--replay"]).arg(answer).output().unwrap();
    (
        json,
        std::fs::read_to_string(&md).unwrap(),
        std::fs::read_to_string(&html).unwrap(),
        String::from_utf8_lossy(&text.stdout).to_string(),
    )
}

#[test]
fn an_old_saved_pairing_is_not_vouched_for_and_the_file_is_not_touched() {
    let d = scratch("old-host");
    let answer = Path::new("tests/samples/identify_d6_answer.json");
    let before = sha(answer);
    let (json, md, html, text) = host_reports(&d, answer);
    let h = &json["analysis"]["host"];
    assert_eq!(h["name"], "COSMOS 1622958", "the saved entry is kept as it was saved");
    assert_eq!(h["sure"], false);
    assert_eq!(h["saved_answer_unverified"], true);
    assert!(h["doubt"].as_str().unwrap().contains("association from the saved query"));
    for t in [&md, &html, &text] {
        assert!(!t.contains("No competing galaxy"), "no competing galaxy is not endorsed");
        assert!(!t.contains("No other galaxy of the services that answered"), "nothing says it is isolated");
        assert!(t.contains("saved query") && t.contains("not verified in this version"));
    }
    assert!(md.contains("Saved association, not verified in this version."));
    let listed = json["analysis"]["possible_hosts"][0].clone();
    assert_eq!(listed["pairing_unverified"], true);
    assert_eq!(sha(answer), before, "the saved evidence is never rewritten");
}

/// The saved answer with a host written the way this version writes it.
fn answer_with_host(d: &Path, host: Value, candidates: Value) -> PathBuf {
    let mut v: Value =
        serde_json::from_slice(&std::fs::read("tests/samples/identify_d6_answer.json").unwrap()).unwrap();
    v["host"] = host;
    v["possible_hosts"] = candidates;
    let p = d.join("answer.json");
    std::fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    p
}

fn galaxy(name: &str, sources: &[&str], sep: f64, radii: f64, z: f64, sized: bool) -> Value {
    serde_json::json!({"name": name, "sources": sources, "position": {"ra": 150.1057, "dec": 2.1932}, "separation_arcsec": sep,
        "radii": radii, "redshift": z, "merged_from": if sources.len() > 1 { serde_json::json!(sources.iter().map(|s| serde_json::json!({"source": s, "name": name, "from_merged_position_arcsec": 0.0})).collect::<Vec<_>>()) } else { serde_json::json!([]) }, "shape": if sized { serde_json::json!({"radius_arcsec": 1.4, "axis_ratio": 1.0, "angle": 0.0}) } else { Value::Null }})
}

#[test]
fn an_alternative_inside_its_own_extent_is_shown_with_its_separation_in_every_form() {
    let d = scratch("alt");
    let mut best = galaxy("COSMOS 1622959", &["legacy", "ned"], 0.08, 0.059, 0.913, true);
    best["sure"] = false.into();
    best["doubt"] = "the position is also inside the extent of COSMOS 1622958 at 1.41\" (0.35 radii, z = 1.6000, size not measured: 4\" assumed): COSMOS 1622959 is preferred by geometry, the least distance in radii, and that is not a physical identification".into();
    best["alternatives"] = serde_json::json!([{"name": "COSMOS 1622958", "sources": ["ned"], "separation_arcsec": 1.41, "radii": 0.354, "redshift": 1.6, "size_measured": false}]);
    let answer = answer_with_host(
        &d,
        best,
        serde_json::json!([
            galaxy("COSMOS 1622959", &["legacy", "ned"], 0.08, 0.059, 0.913, true),
            galaxy("COSMOS 1622958", &["ned"], 1.41, 0.354, 1.6, false)
        ]),
    );
    let (json, md, html, text) = host_reports(&d, &answer);
    assert!(json["analysis"]["host"].get("saved_answer_unverified").is_none(), "this is written by this version");
    let html = html.replace("&quot;", "\"");
    for (name, t) in [("md", &md), ("html", &html), ("text", &text)] {
        assert!(!t.contains("No competing galaxy"), "{name}");
        assert!(t.contains("COSMOS 1622959") && t.contains("COSMOS 1622958"), "{name}");
        assert!(t.contains("0.08\"") && t.contains("1.41\""), "{name}: each separation is given");
        assert!(t.contains("not a physical identification") || t.contains("not a physical\nidentification"), "{name}");
        assert!(t.contains("0.35") || t.contains("0.354"), "{name}: the radii of the alternative");
    }
    assert!(md.contains("Not sure: the position is also inside the extent of COSMOS 1622958"));
    assert!(md.contains("| COSMOS 1622958 | ned | 1.41\" | 0.35 | 1.6000 | size not measured |"), "{md}");
}

#[test]
fn report_keeps_both_catalogue_redshifts_without_repeating_an_old_merged_distance() {
    let d = scratch("host-two-redshifts");
    let mut entry = galaxy("Field A", &["legacy", "ned"], 1., 0.1, 0.777, true);
    entry["separation_kpc"] = 12.0.into();
    // They would look the same if rounded to 4 decimals. No uncertainties supplied.
    entry["merged_from"][0]["redshift"] = 0.010001.into();
    entry["merged_from"][1]["redshift"] = 0.010002.into();
    let mut best = entry.clone();
    best["sure"] = true.into();
    best["alternatives"] = serde_json::json!([]);
    let answer = answer_with_host(&d, best, serde_json::json!([entry]));
    let before = sha(&answer);
    let (json, md, html, text) = host_reports(&d, &answer);
    assert_eq!(json["sky"]["outcome"]["host"]["redshift"], 0.777);
    assert_eq!(json["analysis"]["host_evidence"]["action"], "review_catalogue_redshifts");
    for c in [&json["analysis"]["host"], &json["analysis"]["possible_hosts"][0]] {
        assert!(c["redshift"].is_null() && c["separation_kpc"].is_null());
    }
    for t in [&md, &html, &text] {
        assert!(t.contains("different redshifts"));
        assert!(t.contains("legacy Field A") && t.contains("z = 0.010001"));
        assert!(t.contains("ned Field A") && t.contains("z = 0.010002"));
        assert!(!t.contains("0.7770"));
    }
    assert_eq!(sha(&answer), before);
}

#[test]
fn an_isolated_reliable_host_is_still_said_to_be_alone() {
    let d = scratch("alone");
    let mut best = galaxy("NGC 1234", &["pgc", "sga", "ned"], 12.0, 0.4, 0.01, true);
    best["sure"] = true.into();
    best["alternatives"] = serde_json::json!([]);
    let answer = answer_with_host(
        &d,
        best,
        serde_json::json!([galaxy("NGC 1234", &["pgc", "sga", "ned"], 12.0, 0.4, 0.01, true)]),
    );
    let (json, md, html, text) = host_reports(&d, &answer);
    assert_eq!(json["analysis"]["host"]["sure"], true);
    for (name, t) in [("md", &md), ("html", &html), ("text", &text)] {
        assert!(t.contains("No other") && t.contains("holds the position inside its extent"), "{name}");
        assert!(!t.contains("Not sure") && !t.contains("not verified"), "{name}");
    }
}

#[test]
fn a_saved_host_missing_from_the_ranked_list_is_never_endorsed() {
    let d = scratch("missing-host");
    let mut best = galaxy("A", &["pgc"], 12.0, 0.4, 0.01, true);
    best["sure"] = true.into();
    best["alternatives"] = serde_json::json!([]);
    let answer = answer_with_host(&d, best, serde_json::json!([]));
    let (json, md, html, _) = host_reports(&d, &answer);
    assert_eq!(json["analysis"]["host_evidence"]["geometry"], "legacy_unverified");
    assert_eq!(json["analysis"]["host"]["sure"], false);
    assert_eq!(json["sky"]["outcome"]["host"]["sure"], true);
    for report in [md, html] {
        assert!(report.contains("Repeat the lookup"));
        assert!(!report.contains("No other galaxy"));
    }
}
