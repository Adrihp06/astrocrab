//! Positions against Astropy (`all_pix2world`), with the headers of real images.
use crabfits::open;

fn sample(name: &str) -> String {
    format!("{}/tests/samples/{name}_sky.fits", env!("CARGO_MANIFEST_DIR"))
}

/// In "cdelt", the first axis is the declination.
#[test]
fn pixels_land_where_astropy_says_and_come_back() {
    for (name, points) in [
        (
            "ztf",
            [
                (1.0, 1.0, 188.128775602, 2.714633540),
                (3072.0, 3080.0, 187.259445586, 1.853516444),
                (100.25, 777.5, 188.099659658, 2.496495337),
            ],
        ),
        (
            "ps1",
            [
                (1.0, 1.0, 187.616373158, 1.983219469),
                (6240.0, 6243.0, 187.182683354, 2.416483183),
                (100.25, 777.5, 187.609464146, 2.037140212),
            ],
        ),
        (
            "sdss",
            [
                (1.0, 1.0, 231.779754218, 48.505607736),
                (2048.0, 1489.0, 232.186410107, 48.576184789),
                (100.25, 777.5, 231.890024887, 48.460112956),
            ],
        ),
        (
            "sip",
            [
                (1.0, 1.0, 0.348135462, -72.379323637),
                (2000.0, 1500.0, 359.634983718, -72.208378672),
                (100.25, 777.5, 0.315503529, -72.293908486),
            ],
        ),
        // WISE: orthographic (SIN) with SIP; header of 02659r140-w2-int-1b.fits from IRSA, values from Astropy
        (
            "wise",
            [
                (1.0, 1.0, 63.251721417, 22.754276632),
                (1016.0, 1016.0, 64.230724467, 22.130749013),
                (100.25, 777.5, 63.447461512, 22.185673799),
            ],
        ),
        (
            "cdelt",
            [
                (1.0, 1.0, 10.0, 45.0),
                (2000.0, 1500.0, 9.787268158, 45.199701732),
                (100.25, 777.5, 9.890167426, 45.009872364),
            ],
        ),
    ] {
        let f = open(sample(name)).unwrap();
        let sky = (0..f.parts().len()).find_map(|i| f.sky(i).ok()).unwrap();
        for (x, y, ra, dec) in points {
            let dec: f64 = dec;
            let (a, d) = sky.to_sky(x, y);
            let off = ((a - ra) * dec.to_radians().cos()).hypot(d - dec) * 3600.0;
            assert!(off < 0.0001, "{name} {x},{y}: {off}\" away");
            let (bx, by) = sky.to_pixel(a, d).unwrap();
            assert!((bx - x).hypot(by - y) < 1e-5, "{name} {x},{y} comes back to {bx},{by}");
        }
        let (a, d) = sky.to_sky(1.0, 1.0);
        assert!(sky.to_pixel(a + 180.0, -d).is_none(), "the other side of the sky");
    }
}

#[test]
fn what_it_does_not_understand_is_refused() {
    let changed = |name: &str, from: &str, to: &str| {
        assert_eq!(from.len(), to.len());
        let text = String::from_utf8(std::fs::read(sample(name)).unwrap()).unwrap();
        assert!(text.contains(from), "{from}");
        let f = crabfits::Fits::new(text.replace(from, to).into_bytes()).unwrap();
        (0..f.parts().len()).all(|i| f.sky(i).is_err())
    };
    assert!(changed("ps1", "RA---TAN", "RA---ZPN"));
    assert!(changed("ps1", "RA---TAN", "RA---ARC"));
    assert!(changed("sip", "RA---TAN-SIP", "GLON-TAN-SIP"));
    assert!(changed("ztf", "'ICRS    '", "'FK4     '"));
}

/// A slanted orthographic projection (PV2_1, PV2_2) is another projection: it is refused, not read as SIN.
#[test]
fn a_slanted_sin_is_refused() {
    let text = String::from_utf8(std::fs::read(sample("wise")).unwrap()).unwrap();
    let at = text.find("END     ").unwrap();
    let card = format!("{:<80}", "PV2_1   =                  0.1");
    let end = &text[at..at + 80];
    let slanted = format!("{}{}{}{}", &text[..at], card, end, &text[at + 80 + 80..]);
    assert_eq!(slanted.len(), text.len());
    let f = crabfits::Fits::new(slanted.into_bytes()).unwrap();
    assert!(f.sky(0).is_err());
}
