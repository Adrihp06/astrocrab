//! Same file name and pixels, first plain then in two gzip members. Every CLI
//! check is offline. The members meet in the middle of a FITS record.
use flate2::{Compression, write::GzEncoder};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;

fn input(dir: &Path, path: &str, gzip: bool) -> Vec<u8> {
    let mut bytes = fs::read(path).unwrap();
    if gzip {
        let mut packed = vec![];
        for part in bytes.chunks(bytes.len() / 2 + 17) {
            let mut z = GzEncoder::new(&mut packed, Compression::fast());
            z.write_all(part).unwrap();
            z.finish().unwrap();
        }
        bytes = packed;
    }
    fs::write(dir.join(Path::new(path).file_name().unwrap()), &bytes).unwrap();
    bytes
}

fn run(dir: &Path, args: &[&str]) -> Value {
    let r = Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .current_dir(dir)
        .env("ASTROCRAB_DATA", dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        r.status.code(),
        Some(if args[0] == "doctor" { 4 } else { 0 }),
        "{args:?} {}",
        String::from_utf8_lossy(&r.stderr)
    );
    if args[0] == "view" { Value::Null } else { serde_json::from_slice(&r.stdout).unwrap() }
}

#[test]
fn the_same_pixels_reach_the_catalogue_cutout_diagnostics_and_page() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("compressed-view-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let observe = |gzip| {
        let original = input(&dir, "site/sky.fits", gzip);
        let id = run(
            &dir,
            &[
                "identify",
                "sky.fits",
                "--pixel",
                "50",
                "35",
                "--origin",
                "1",
                "--offline",
                "--json",
                "--cutout",
                "d6.png",
            ],
        );
        assert_eq!(id["measurement"]["status"], "single");
        let png = fs::read(dir.join("d6.png")).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        fs::remove_file(dir.join("d6.png")).unwrap();
        let check = run(&dir, &["doctor", "sky.fits", "--json", "--threads", "1"]);
        let ann = run(&dir, &["annotate", "sky.fits", "--offline", "--format", "json", "--threads", "1"]);
        assert_eq!(ann["objects"].as_array().unwrap().len(), 72);
        run(&dir, &["view", "sky.fits", "--no-open", "-o", "view.html", "--threads", "1"]);
        let html = fs::read(dir.join("view.html")).unwrap();
        fs::remove_file(dir.join("view.html")).unwrap();
        assert!(fs::read(dir.join("sky.fits")).unwrap() == original);
        (id["measurement"].clone(), png, check["checks"].clone(), ann["objects"].clone(), html)
    };
    let a = observe(false);
    let b = observe(true);
    assert_eq!(a.0, b.0);
    assert!(a.1 == b.1, "cutout PNG changed");
    assert_eq!(a.2, b.2);
    assert!(a.3 == b.3, "annotations changed");
    assert!(a.4 == b.4, "viewer HTML changed");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_same_pixels_reach_differences_and_tracks() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("compressed-series-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let analyse = |gzip| {
        for name in ["science", "reference"] {
            input(&dir, &format!("site/examples/compare/{name}.fits"), gzip);
        }
        let diff = run(&dir, &["compare", "science.fits", "reference.fits", "--threads", "1", "--json"]);
        assert!(diff["residuals"]["candidates"].as_array().is_some_and(|v| !v.is_empty()));
        for i in 1..=4 {
            input(&dir, &format!("site/examples/moving/clean_{i}.fits"), gzip);
        }
        let tracks = run(
            &dir,
            &["moving", "clean_1.fits", "clean_2.fits", "clean_3.fits", "clean_4.fits", "--threads", "1", "--json"],
        );
        assert_eq!(tracks["candidates"].as_array().unwrap().len(), 1);
        (diff["residuals"].clone(), tracks["candidates"].clone())
    };
    assert_eq!(analyse(false), analyse(true));
    fs::remove_dir_all(dir).unwrap();
}
