//! No command that writes a report, a table or a picture writes over a file that it reads: not by its own name, not by a
//! link, not by a hard link, and not by a name with another extension. The copies live in the target folder of the tests.
#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REFUSED: [&str; 7] =
    ["has to end in", "never writes", "is an input", "same file", "is the image", "FITS image", "named like"];

struct Box_(PathBuf, std::cell::Cell<u32>);
impl Box_ {
    fn new(name: &str) -> Self {
        let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("overwrite-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d, std::cell::Cell::new(0))
    }
    fn path(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
    /// A synthetic copy of a sample, or of a text.
    fn file(&self, n: &str, bytes: &[u8]) -> PathBuf {
        std::fs::write(self.path(n), bytes).unwrap();
        self.path(n)
    }
    fn image(&self, n: &str) -> PathBuf {
        self.file(n, &std::fs::read("tests/samples/legacy_cutout.fits").unwrap())
    }
    /// The same file by other names: a link, a hard link and a link to a link.
    fn aliases(&self, of: &Path, ext: &str) -> Vec<PathBuf> {
        let n = self.1.replace(self.1.get() + 1);
        let (s, h, ss) =
            (self.path(&format!("s{n}.{ext}")), self.path(&format!("h{n}.{ext}")), self.path(&format!("ss{n}.{ext}")));
        std::os::unix::fs::symlink(of, &s).unwrap();
        std::fs::hard_link(of, &h).unwrap();
        std::os::unix::fs::symlink(&s, &ss).unwrap();
        vec![s, h, ss]
    }
}
impl Drop for Box_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_astrocrab"))
        .args(args)
        .env("ASTROCRAB_DATA", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap()
}

/// The command refuses, says why, and the input is as it was.
fn refuses(input: &Path, args: &[&std::ffi::OsStr]) {
    let before = std::fs::read(input).unwrap();
    let o = run(args);
    let err = String::from_utf8_lossy(&o.stderr).to_string() + &String::from_utf8_lossy(&o.stdout);
    assert!(!o.status.success(), "{args:?} went on: {err}");
    assert!(REFUSED.iter().any(|w| err.contains(w)), "{args:?} failed, but not for that: {err}");
    assert_eq!(std::fs::read(input).unwrap(), before, "{args:?} changed {}", input.display());
}

fn os(s: &str) -> &std::ffi::OsStr {
    s.as_ref()
}

#[test]
fn a_report_or_a_picture_never_replaces_the_image() {
    let b = Box_::new("image");
    let img = b.image("img.fits");
    let (i, jn) = (img.as_os_str(), "150.1");
    // by every name, whatever the extension says
    for (cmd, flag, ext) in [
        ("doctor", "--report", "json"),
        ("doctor", "--report", "html"),
        ("doctor", "--report", "md"),
        ("identify", "--report", "json"),
        ("identify", "--cutout", "png"),
        ("annotate", "--png", "png"),
        ("annotate", "--svg", "svg"),
        ("annotate", "--csv", "csv"),
        ("annotate", "--ds9", "reg"),
        ("annotate", "--votable", "xml"),
        ("annotate", "--ecsv", "ecsv"),
        ("annotate", "--gnuastro", "txt"),
        ("annotate", "--siril", "txt"),
        ("annotate", "--report", "json"),
        ("moving", "--report", "json"),
        ("moving", "--candidates", "csv"),
        ("moving", "--animation", "gif"),
        ("cutout", "-o", "png"),
    ] {
        let names = b.aliases(&img, ext);
        for out in &names {
            let mut a: Vec<&std::ffi::OsStr> = vec![os(cmd), i];
            match cmd {
                "identify" => a.extend([os("--pixel"), os("10"), os("10"), os("--offline")]),
                "annotate" => a.push(os("--offline")),
                "cutout" => a.extend([os(jn), os("2.2"), os("--no-survey")]),
                _ => {}
            }
            a.extend([os(flag), out.as_os_str()]);
            refuses(&img, &a);
        }
        names.iter().for_each(|n| drop(std::fs::remove_file(n)));
    }
    // a report named as the image, if it was typed twice
    refuses(&img, &[os("doctor"), i, os("--report"), i]);
    refuses(&img, &[os("cutout"), i, os(jn), os("2.2"), os("--no-survey"), os("-o"), i]);
}

#[test]
fn the_report_of_a_look_never_replaces_an_image() {
    let b = Box_::new("look");
    let img = b.image("img.fits");
    for out in b.aliases(&img, "json") {
        refuses(&img, &[os("look"), os("150.1"), os("2.2"), os("--report"), out.as_os_str()]);
    }
}

#[test]
fn an_answer_to_replay_is_never_written_over() {
    let b = Box_::new("replay");
    let img = b.image("img.fits");
    let replay = b.file("answer.json", b"{}\n");
    let mut names = b.aliases(&replay, "json");
    names.push(replay.clone());
    for out in names {
        refuses(
            &replay,
            &[
                os("identify"),
                img.as_os_str(),
                os("--pixel"),
                os("10"),
                os("10"),
                os("--replay"),
                replay.as_os_str(),
                os("--report"),
                out.as_os_str(),
            ],
        );
    }
    // the picture goes to a PNG, and a PNG can be the same file by a hard link or a link
    for out in b.aliases(&replay, "png") {
        refuses(
            &replay,
            &[
                os("identify"),
                img.as_os_str(),
                os("--pixel"),
                os("10"),
                os("10"),
                os("--replay"),
                replay.as_os_str(),
                os("--cutout"),
                out.as_os_str(),
            ],
        );
    }
}

#[test]
fn a_list_for_cutout_is_never_written_over_by_a_picture() {
    let b = Box_::new("list");
    let img = b.image("img.fits");
    let row = serde_json::json!({"schema":"astrocrab.unknown","version":1,"type":"detection","row":1,"name":"a",
        "group":"nobody_has_it","ra":150.1,"dec":2.2});
    let list = b.file("1.png", format!("{row}\n").as_bytes());
    // The folder of the pictures holds the list under the name of the first picture.
    refuses(
        &list,
        &[os("cutout"), img.as_os_str(), os("--no-survey"), os("--list"), list.as_os_str(), os("-o"), b.0.as_os_str()],
    );
    // A link named as the picture, to the list somewhere else.
    let other = b.file("list.jsonl", format!("{row}\n").as_bytes());
    let folder = b.path("pics");
    std::fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink(&other, folder.join("1.png")).unwrap();
    refuses(
        &other,
        &[
            os("cutout"),
            img.as_os_str(),
            os("--no-survey"),
            os("--list"),
            other.as_os_str(),
            os("-o"),
            folder.as_os_str(),
        ],
    );
}

#[test]
fn the_tables_that_annotate_reads_are_never_written_over() {
    let b = Box_::new("annotate");
    let img = b.image("img.fits");
    let table = b.file("t.csv", b"ra,dec\n150.1,2.2\n");
    for input in ["--detections", "--catalogue"] {
        for out in b.aliases(&table, "csv").into_iter().chain([table.clone()]) {
            for flag in ["--csv", "--report", "--ds9", "--ecsv"] {
                refuses(
                    &table,
                    &[
                        os("annotate"),
                        img.as_os_str(),
                        os("--offline"),
                        os(input),
                        table.as_os_str(),
                        os(flag),
                        out.as_os_str(),
                    ],
                );
            }
        }
    }
}

#[test]
fn the_inputs_of_compare_and_moving_are_never_written_over() {
    let b = Box_::new("others");
    let (sci, reference) = (b.image("sci.fits"), b.image("ref.fits"));
    let cat = b.file("cat.json", b"{}\n");
    for out in b.aliases(&reference, "json") {
        refuses(
            &reference,
            &[
                os("compare"),
                sci.as_os_str(),
                reference.as_os_str(),
                os("--report"),
                out.as_os_str(),
                os("--overwrite"),
            ],
        );
    }
    for out in b.aliases(&cat, "json") {
        refuses(
            &cat,
            &[
                os("compare"),
                sci.as_os_str(),
                reference.as_os_str(),
                os("--catalogue"),
                cat.as_os_str(),
                os("--report"),
                out.as_os_str(),
                os("--overwrite"),
            ],
        );
    }
    refuses(
        &cat,
        &[
            os("compare"),
            sci.as_os_str(),
            reference.as_os_str(),
            os("--catalogue"),
            cat.as_os_str(),
            os("--report"),
            cat.as_os_str(),
            os("--overwrite"),
        ],
    );
    // In a folder of results, the usual names can be links to an input.
    let dir = b.path("out");
    std::fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(&cat, dir.join("report.json")).unwrap();
    refuses(
        &cat,
        &[
            os("compare"),
            sci.as_os_str(),
            reference.as_os_str(),
            os("--catalogue"),
            cat.as_os_str(),
            os("-o"),
            dir.as_os_str(),
            os("--overwrite"),
        ],
    );
    let times = b.file("times.csv", b"file,utc\n");
    let eph = b.file("eph.txt", b"x\n");
    for (input, flag) in [(&times, "--candidates"), (&times, "--report"), (&eph, "--report"), (&eph, "--candidates")] {
        let mut a = vec![
            os("moving"),
            sci.as_os_str(),
            reference.as_os_str(),
            os("--times"),
            times.as_os_str(),
            os("--ephemeris"),
            eph.as_os_str(),
        ];
        a.extend([os(flag), input.as_os_str()]);
        refuses(input, &a);
    }
}

#[test]
fn what_is_legitimate_still_works() {
    let b = Box_::new("legit");
    let img = b.image("img.fits");
    let png = b.path("ok.png");
    let o = run(&[
        os("cutout"),
        img.as_os_str(),
        os("150.1"),
        os("2.2"),
        os("--no-survey"),
        os("--size"),
        os("5"),
        os("-o"),
        png.as_os_str(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    // overwriting an earlier picture or report is what a second run does
    let again = run(&[
        os("cutout"),
        img.as_os_str(),
        os("150.1"),
        os("2.2"),
        os("--no-survey"),
        os("--size"),
        os("5"),
        os("-o"),
        png.as_os_str(),
    ]);
    assert!(again.status.success());
    let report = b.path("r.json");
    for _ in 0..2 {
        let o = run(&[os("doctor"), img.as_os_str(), os("--report"), report.as_os_str()]);
        assert!(std::fs::read(&report).unwrap().starts_with(b"{"), "{}", String::from_utf8_lossy(&o.stderr));
    }
    // a link or a hard link to an earlier report, not to an input, is a report too
    let link = b.path("link.json");
    std::os::unix::fs::symlink(&report, &link).unwrap();
    run(&[os("doctor"), img.as_os_str(), os("--report"), link.as_os_str()]);
    assert!(std::fs::read(&report).unwrap().starts_with(b"{"));
}
