//! Exercise the real CLI with the network disabled.
use std::process::Command;

fn cutout() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_astrocrab"));
    c.args(["cutout", "tests/samples/legacy_cutout.fits", "--no-survey", "--size", "5"]);
    c
}

#[test]
fn outside_the_image_is_an_error() {
    let r = cutout().args(["160", "2.2"]).output().unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("outside the image"));
}

#[test]
fn only_unexplained_rows_up_to_the_limit() {
    let dir = std::env::temp_dir().join(format!("astrocrab-cutout-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let list = dir.join("unknown.jsonl");
    let rows = ["explained", "nobody_has_it", "could_not_be_known", "nobody_has_it"];
    let mut text = String::new();
    for (row, group) in rows.iter().enumerate() {
        let v = serde_json::json!({"schema":"astrocrab.unknown", "version":1, "type":"detection",
            "row":row+1, "name":"../../other", "group":group, "ra":150.1, "dec":2.2});
        text.push_str(&format!("{v}\n"));
    }
    std::fs::write(&list, text).unwrap();
    let r = cutout().arg("--list").arg(list).args(["--limit", "2", "-o"]).arg(&dir).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(String::from_utf8_lossy(&r.stderr).contains("no summary"));
    assert!(String::from_utf8_lossy(&r.stdout).contains("1 more"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
    for name in ["2.png", "3.png"] {
        assert!(std::fs::read(dir.join(name)).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
