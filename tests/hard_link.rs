//! A hard link is the same file under another name, on every platform: no output is written over an input by one.
//! Only `std::fs::hard_link`, so this runs on Windows too (where the identity of a file is not its path).
use std::path::{Path, PathBuf};
use std::process::Command;

fn folder(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hard-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The command refuses and the input keeps its bytes.
fn refuses(input: &Path, args: &[&Path], first: &[&str]) {
    let before = std::fs::read(input).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(first)
        .args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stderr).to_string() + &String::from_utf8_lossy(&o.stdout);
    assert!(!o.status.success(), "{first:?} {args:?} went on: {text}");
    let said = ["never writes", "is an input", "same file", "is the image", "FITS image", "has to end in"];
    assert!(said.iter().any(|w| text.contains(w)), "{first:?} failed, but not for that: {text}");
    assert_eq!(std::fs::read(input).unwrap(), before, "{first:?} changed {}", input.display());
}

#[test]
fn a_hard_link_to_an_input_is_never_written_over() {
    let d = folder("inputs");
    let img = d.join("img.fits");
    std::fs::copy("tests/samples/legacy_cutout.fits", &img).unwrap();
    let link = |of: &Path, n: &str| {
        let p = d.join(n);
        std::fs::hard_link(of, &p).unwrap();
        p
    };
    let (i, r, c, h) = (img.as_path(), d.join("answer.json"), d.join("cat.json"), d.join("list.jsonl"));
    std::fs::write(&r, b"{}\n").unwrap();
    std::fs::write(&c, b"ra,dec\n150.1,2.2\n").unwrap();
    let row = r#"{"schema":"astrocrab.unknown","version":1,"type":"detection","row":1,"name":"a","group":"nobody_has_it","ra":150.1,"dec":2.2}"#;
    std::fs::write(&h, format!("{row}\n")).unwrap();
    let report = link(i, "report.json");
    // the image
    refuses(i, &[i, Path::new("--report"), &report], &["doctor"]);
    refuses(
        i,
        &[
            i,
            Path::new("--pixel"),
            Path::new("10"),
            Path::new("10"),
            Path::new("--offline"),
            Path::new("--report"),
            &report,
        ],
        &["identify"],
    );
    // a file to replay, a table that annotate reads, and the list of cutout
    let (as_report, as_csv, as_png) = (link(&r, "r2.json"), link(&c, "c2.csv"), link(&h, "1.png"));
    refuses(
        &r,
        &[
            i,
            Path::new("--pixel"),
            Path::new("10"),
            Path::new("10"),
            Path::new("--replay"),
            &r,
            Path::new("--report"),
            &as_report,
        ],
        &["identify"],
    );
    refuses(&c, &[i, Path::new("--offline"), Path::new("--catalogue"), &c, Path::new("--csv"), &as_csv], &["annotate"]);
    let pics = d.join("pics");
    std::fs::create_dir(&pics).unwrap();
    std::fs::hard_link(&h, pics.join("1.png")).unwrap();
    let _ = as_png;
    refuses(&h, &[i, Path::new("--no-survey"), Path::new("--list"), &h, Path::new("-o"), &pics], &["cutout"]);
    let (sci, reference) = (link(i, "sci.fits"), link(i, "ref.fits"));
    refuses(
        &c,
        &[
            &sci,
            &reference,
            Path::new("--catalogue"),
            &c,
            Path::new("--report"),
            &link(&c, "c3.json"),
            Path::new("--overwrite"),
        ],
        &["compare"],
    );
    let _ = std::fs::remove_dir_all(&d);
}
