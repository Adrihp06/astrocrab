//! Tables that other programs wrote from a public image of ZTF, and others broken on purpose.
use astrocrab::fits::{self, Image};
use astrocrab::table::{Given, List, PLACING, read};

fn path(n: &str) -> String {
    format!("{}/tests/samples/tables/{n}", env!("CARGO_MANIFEST_DIR"))
}
fn image() -> Image {
    fits::open(&format!("{}/crabfits/tests/samples/ztf_sky.fits", env!("CARGO_MANIFEST_DIR"))).unwrap()
}
fn file(n: &str, columns: &str) -> Result<List, String> {
    read(&path(n), None, &given(columns), None).map(|l| l.expect("a table"))
}
fn given(s: &str) -> Given {
    if s.is_empty() { Given::default() } else { s.parse().unwrap() }
}
fn text(t: &str, columns: &str) -> Result<List, String> {
    read("-", Some(t.as_bytes()), &given(columns), None).map(|l| l.expect("a table"))
}
/// The same table with an image, for the ones in pixels.
fn on_image(t: &str, columns: &str) -> Result<List, String> {
    read("-", Some(t.as_bytes()), &given(columns), Some(&image())).map(|l| l.expect("a table"))
}
fn told(l: &List, what: &str) -> bool {
    l.told.iter().any(|t| t.contains(what))
}

#[test]
fn sextractor_writes_the_same_in_three_formats() {
    let all = ["sextractor.cat", "sextractor.fits", "sextractor.ldac"].map(|n| file(n, "").unwrap());
    for l in &all {
        assert_eq!((l.detections.len(), l.unusable.len()), (56, 0));
        let d = &l.detections[1];
        assert_eq!((d.row, d.name.as_str()), (2, "2"));
        assert!((d.pos.ra - 50.8917642).abs() < 1e-6 && (d.pos.dec - 18.8437030).abs() < 1e-6, "{d:?}");
        // 3.35e-7 degrees are 0.0012".
        assert!((d.error - PLACING).abs() < 0.001, "{d:?}");
        assert!((d.x.unwrap() - 988.1993).abs() < 1e-3 && (d.y.unwrap() - 116.7988).abs() < 1e-3);
        assert_eq!((d.flags.len(), l.detections[0].flags.clone()), (0, vec!["saturated".to_string()]));
        assert_eq!(l.detections[54].flags, ["saturated", "aperture-incomplete"]);
        assert!(told(l, "ALPHAWIN_J2000") && told(l, "ERRAWIN_WORLD") && told(l, "degrees"));
    }
    assert!(file("sextractor_empty.cat", "").unwrap().detections.is_empty());
}

#[test]
fn gnuastro_in_its_formats() {
    for n in ["gnuastro.txt", "gnuastro_ascii.fits"] {
        let l = file(n, "").unwrap();
        let d = &l.detections[1];
        assert_eq!((d.row, d.name.as_str(), d.error), (2, "2", 1.0));
        assert!((d.pos.ra - 50.9554878).abs() < 1e-6 && (d.x.unwrap() - 772.682).abs() < 1e-3, "{d:?}");
        assert!(told(&l, "no position errors"));
    }
    // A text with spaces, and a position that is not there.
    let l = file("gnuastro_names.txt", "").unwrap();
    assert_eq!((l.detections.len(), l.detections[0].name.as_str(), l.detections[0].pos.dec), (1, "first one", 18.2));
    assert_eq!((l.unusable[0].row, l.unusable[0].name.as_str()), (2, "b"));
}

#[test]
fn a_file_with_two_good_tables_asks_which_one() {
    let e = file("gnuastro_two.fits", "").unwrap_err();
    assert!(e.contains("1 (") && e.contains("2 (") && e.contains("--columns table=1"), "{e}");
    assert_eq!(file("gnuastro_two.fits", "table=1").unwrap().detections[2].name, "3");
    let clumps = file("gnuastro_two.fits", "table=2").unwrap();
    assert!(clumps.detections[0].name.contains('/'), "a clump is numbered inside its object");
    assert!(file("gnuastro_two.fits", "table=7").unwrap_err().contains("must name one table"));
}

#[test]
fn a_file_through_the_standard_input() {
    let bytes = std::fs::read(path("sextractor.ldac")).unwrap();
    assert_eq!(read("-", Some(&bytes), &Given::default(), None).unwrap().unwrap().detections.len(), 56);
    assert!(read("-", Some(b"\xff\xfe\x00"), &Given::default(), None).unwrap_err().contains("neither"));
}

#[test]
fn a_list_without_a_header_is_left_as_it_was() {
    for t in [
        "10,20,a,0.5\n",
        "# 1 August\n10,20,a\n",
        "#   1 NUMBER   x\n10,20,a\n",
        "# RA,DEC\n10,20\n",
        "12:00:00,-1,x",
        "10,oops",
        "-5",
        "",
    ] {
        assert!(read("-", Some(t.as_bytes()), &Given::default(), None).unwrap().is_none(), "{t}");
    }
    assert!(read("-", Some(b"10,20\n"), &given("ra=A,dec=B"), None).unwrap_err().contains("no header"));
}

#[test]
fn csv_and_tsv_with_a_header() {
    let l =
        text("# made by hand\nRA,Dec,Name,Error,Date,Observatory\n10,20,\"a, b\",0.5,2026-01-02T03:04:05Z,I41\n", "");
    let l = l.unwrap();
    assert_eq!((l.detections[0].name.as_str(), l.detections[0].error), ("a, b", 0.5));
    assert!(l.when[0].0.is_some() && l.when[0].1.unwrap().code() == "I41");
    let l = text("id\tra\tdec\tflags\nq\t12:00:00\t-00:30:00\tedge saturated\n", "").unwrap();
    assert_eq!((l.detections[0].pos.ra, l.detections[0].pos.dec), (180.0, -0.5));
    assert_eq!(l.detections[0].flags, ["edge", "saturated"]);
    // The sky position wins, and the pixel is kept.
    let l = text("x,y,ra,dec,error,name,flags\n5,6,10,20,0.4,d1,\n", "").unwrap();
    let d = &l.detections[0];
    assert_eq!((d.x, d.y, d.error, d.name.as_str(), d.flags.len()), (Some(5.0), Some(6.0), 0.4, "d1", 0));
    assert!(text("ra,dec\n", "").unwrap().detections.is_empty());
    assert!(text("ra,dec\n10\n", "").is_err(), "a row cut short");
}

/// `detect.csv` is what `astrocrab detect` wrote.
#[test]
fn what_detect_writes() {
    let bytes = std::fs::read(path("detect.csv")).unwrap();
    let all = std::str::from_utf8(&bytes).unwrap();
    let l = text(all, "").unwrap();
    assert_eq!((l.detections.len(), l.unusable.len()), (6, 0));
    let d = &l.detections[0];
    assert_eq!((d.row, d.name.as_str(), d.x, d.y), (1, "d1", Some(566.619), Some(1.764)));
    assert_eq!((d.pos.ra, d.pos.dec, d.flags.clone()), (187.968793, 2.712538, vec!["edge".to_string()]));
    assert!((d.error - 0.0306f64.hypot(PLACING)).abs() < 1e-6, "{d:?}");
    assert!(told(&l, "error_arcsec (in arcseconds), plus 0.3\"") && !told(&l, "error_pixels"));
    assert!(l.detections.iter().any(|d| d.flags.len() > 1) && l.detections.iter().any(|d| d.flags.is_empty()));
    // The same, whether the column is named by hand or the table comes with its image.
    assert_eq!(text(all, "error=error_arcsec").unwrap().detections, l.detections);
    assert_eq!(on_image(all, "").unwrap().detections, l.detections);
    // Of an image that does not say where it looks at.
    let nowhere = std::fs::read_to_string(path("detect_nowhere.csv")).unwrap();
    assert!(text(&nowhere, "").unwrap_err().contains("it has no position"));
    let l = text(&format!("{all}{}", nowhere.split_once('\n').unwrap().1), "").unwrap();
    assert_eq!((l.detections.len(), l.unusable.len(), l.unusable[0].row), (6, 2, 7));
    assert!(text("{\"ra\":10.0,\"dec\":20.0}\n", "").unwrap_err().contains("without --json"));
}

#[test]
fn rows_without_a_position_are_told_and_the_rest_keep_their_number() {
    let l = text("ra,dec,id\n,,a\nnan,20,b\n0,0,c\n10,20,d\n10,20,d\n", "").unwrap();
    let left: Vec<_> = l.detections.iter().map(|d| (d.row, d.name.as_str())).collect();
    assert_eq!(left, [(4, "d"), (5, "d")], "repeated identifiers are told apart by the row");
    assert_eq!(l.unusable.iter().map(|u| u.row).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(text("ra,dec\nnan,nan\n", "").unwrap_err().contains("none of its 1 rows"));
    // Out of the sky is not missing: it is another column.
    assert!(text("ra,dec\n10,20\n400,20\n", "").unwrap_err().contains("row 2"));
    assert!(text("ra,dec\n10,20\nabc,20\n", "").unwrap_err().contains("row 2"));
}

#[test]
fn an_error_is_never_read_in_the_wrong_unit() {
    let error = |t: &str, c: &str| text(t, c).map(|l| l.detections[0].error);
    for (name, value, arcsec) in
        [("error_arcsec", "0.5", 0.5), ("pos_err_deg", "0.001", 3.6), ("err_mas", "50", 0.05), ("error", "0.5", 0.5)]
    {
        let e = error(&format!("ra,dec,{name}\n10,20,{value}\n"), "").unwrap();
        assert!((e - arcsec).abs() < 1e-9, "{name}: {e}");
    }
    let bare = "ra,dec,pos_err\n10,20,0.001\n";
    assert!(error(bare, "").unwrap_err().contains("nobody says the unit"));
    assert_eq!(error(bare, "error=pos_err:deg"), Ok(3.6));
    assert_eq!(error(bare, "error=none"), Ok(1.0));
    assert!(error("ra,dec,error\n10,20,3e-6\n", "").unwrap_err().contains("must be in degrees"));
    assert!(error("ra,dec,ra_err,dec_err\n10,20,1,2\n", "").is_err());
    assert_eq!(error("ra,dec,ra_err_arcsec,dec_err_arcsec\n10,20,1,2\n", ""), Ok(2.0));
    // The same error in pixels too: the angle counts. Two angles are two things, and so are two in pixels.
    let e = error("ra,dec,pos_err_deg,error_pixels\n10,20,0.001,9\n", "").unwrap();
    assert!((e - 3.6f64.hypot(PLACING)).abs() < 1e-6, "{e}");
    for two in ["error_arcsec,pos_err_deg", "error_arcsec,pos_err_deg,error_pixels", "error_pixels,pos_err_pixels"] {
        let t = format!("ra,dec,{two}\n10,20{}\n", ",1".repeat(two.split(',').count()));
        assert!(error(&t, "").unwrap_err().contains("several columns could be the position error"), "{two}");
    }
    assert!(error("ra,dec,pos_err,error_pixels\n10,20,1,1\n", "").unwrap_err().contains("nobody says the unit"));
    let gnu = |unit: &str| {
        format!("# Column 1: RA [deg,f64,]\n# Column 2: DEC [deg,f64,]\n# Column 3: ERR [{unit},f32,]\n10 20 0.002\n")
    };
    assert_eq!(error(&gnu("deg"), ""), Ok(7.2));
    assert!(error(&gnu("arcmin"), "").unwrap_err().contains("arcmin"));
    // Without an image nobody knows how big a pixel is, and it is said.
    let l = text(&gnu("pixel"), "").unwrap();
    assert!(l.detections[0].error == 1.0 && told(&l, "without --image"));
    // Missing in one row, or so large that it says nothing.
    let l = text("ra,dec,error\n10,20,\n10,20,90\n10,20,1\n", "").unwrap();
    assert!(l.detections[0].error == 1.0 && told(&l, "1 rows have no position error"));
    assert_eq!((l.unusable.len(), l.unusable[0].row), (1, 2));
}

#[test]
fn the_variances_of_sextractor_are_squared() {
    let head = "#   1 ALPHA_J2000 a [deg]\n#   2 DELTA_J2000 b [deg]\n#   3 ERRX2_WORLD c [deg**2]\n#   4 ERRY2_WORLD d \
                [deg**2]\n";
    let l = text(&format!("{head} 10 20 1e-6 4e-6\n"), "").unwrap();
    assert!((l.detections[0].error - 7.2f64.hypot(PLACING)).abs() < 1e-5, "{}", l.detections[0].error);
    assert!(text(&head.replace("[deg**2]", "[arcsec**2]"), "").unwrap_err().contains("nobody says the unit"));
}

#[test]
fn sextractor_columns_with_several_values_do_not_move_the_rest() {
    let l = text(
        "#   1 FLUX_APER  Flux vector [count]\n#   4 ALPHA_J2000 a [deg]\n#   5 DELTA_J2000 b [deg]\n 1 2 3 10 20\n",
        "",
    );
    assert_eq!(l.unwrap().detections[0].pos.ra, 10.0);
}

#[test]
fn what_is_not_clear_is_asked() {
    let two = "ra,dec,raj2000,dej2000\n10,20,11,21\n";
    let e = text(two, "").unwrap_err();
    assert!(e.contains("ra, dec; raj2000, dej2000") && e.contains("--columns"), "{e}");
    assert_eq!(text(two, "ra=raj2000,dec=dej2000").unwrap().detections[0].pos.ra, 11.0);
    let e = text("ra_1,dec_1,ra_2,dec_2,mag\n10,20,11,21,3\n", "").unwrap_err();
    assert!(e.contains("ra_1, dec_1, ra_2, dec_2, mag"), "{e}");
    assert!(text("ra,dec,RA\n10,20,11\n", "").unwrap_err().contains("two columns are called"));
    assert!(text("ra,dec\n10,20\n", "ra=x,dec=dec").unwrap_err().contains("no column \"x\""));
    let hours = "# Column 1: RA [hour,f64,]\n# Column 2: DEC [deg,f64,]\n10 20\n";
    assert!(text(hours, "").unwrap_err().contains("must be in degrees"));
    for bad in ["ra=a", "ra", "foo=a", "ra=a,dec=b,ra=c", "error=e:parsec", "x=a,dec=b"] {
        assert!(bad.parse::<Given>().is_err(), "{bad}");
    }
}

#[test]
fn pixels_need_their_image() {
    let t = "x,y,x_err,y_err,id\n100.25,777.5,0.5,0.2,a\n5000,1,1,1,b\n";
    assert!(text(t, "").unwrap_err().contains("--image"));
    let l = on_image(t, "").unwrap();
    let d = &l.detections[0];
    assert!((d.pos.ra - 188.099659658).abs() < 1e-6 && (d.pos.dec - 2.496495337).abs() < 1e-6, "{d:?}");
    assert!((d.error - (0.5f64 * 1.013).hypot(PLACING)).abs() < 0.002 && d.x == Some(100.25), "{d:?}");
    assert!(l.unusable[0].reason.contains("outside the image"));
    assert!(on_image("x,y\n5000,1\n", "").unwrap_err().contains("outside the image"), "it is another image");
}

#[test]
fn thousands_of_rows() {
    let mut t = String::from("ra,dec,id\n");
    for i in 0..50_000 {
        t += &format!("{},20,{i}\n", 10.0 + i as f64 / 1e4);
    }
    let l = text(&t, "").unwrap();
    assert_eq!((l.detections.len(), l.detections[49_999].name.as_str()), (50_000, "49999"));
}
