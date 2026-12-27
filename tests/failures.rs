//! Real answers, broken on purpose. Every fault must be an error: if any of them read as
//! "zero results", Astrocrab would be lying.
use astrocrab::check::judge;
use astrocrab::engine::{Ask, address, inside, interpret, share};
use astrocrab::geo::{Observatory, Position};
use astrocrab::model::{Error, Kind, Row};
use astrocrab::region::{Found, merge};
use astrocrab::resolve::{read_ned, read_sesame};
use astrocrab::sources::{Canary, CanaryKind, Protocol, Source, load};
use astrocrab::sweep::{cone_address, read_cone};
use astrocrab::{local, skybot, store, votable};
use chrono::{TimeDelta, Utc};
use std::io::{Cursor, Write};

fn sample(n: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/samples/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}
fn source(id: &str) -> Source {
    load().unwrap().into_iter().find(|f| f.id == id).unwrap()
}
const POINT: Position = Position { ra: 187.2779, dec: 2.0524 };

/// The same path an answer follows in production.
fn read(id: &str, body: &str, p: Position, radius: f64) -> Result<Vec<Row>, Error> {
    let f = source(id);
    let v = interpret(&f, &votable::read(body, f.protocol == Protocol::Tap)?)?;
    inside(&v, p, radius)?;
    Ok(v)
}
fn ned(body: &str) -> Result<Vec<Row>, Error> {
    read("ned", body, POINT, 11.0)
}
fn cone(body: &str) -> Result<Vec<Row>, Error> {
    read_cone(&votable::read(body, false)?)
}

#[test]
fn reads_the_real_answers() {
    let v = ned(&sample("ned.xml")).unwrap();
    let q = v.iter().find(|f| f.name == "3C 273").unwrap();
    assert_eq!((q.kind, q.reliable), (Kind::ActiveNucleus, true));
    assert!(q.error.unwrap() < 1.0 && v.iter().all(|f| f.class.as_deref() != Some("AbLS")));

    let v = read("simbad", &sample("simbad.xml"), POINT, 30.0).unwrap();
    let simbad = source("simbad");
    judge(simbad.canaries.iter().find(|c| c.kind == CanaryKind::Known).unwrap(), &v).unwrap();

    let g = read("gaia", &sample("gaia.xml"), Position { ra: 269.4481, dec: 4.7404 }, 300.0).unwrap();
    let b = g.iter().find(|f| f.name == "4472832822427129472").unwrap();
    assert!(b.pm.unwrap().1 > 10_000.0 && b.epoch == Some(2017.5) && b.error.unwrap() < 1e-4);
    assert_eq!((b.kind, b.reliable), (Kind::Star, true), "Barnard's star is nearby and moves");
    let far = g.iter().filter(|f| f.kind == Kind::Unknown).count();
    assert!(far > 0, "weak parallaxes prove nothing");
    assert!(source("gaia").knows(&[Kind::Star]) && !source("gaia").knows(&[Kind::Galaxy]));

    let v = read("gcvs", &sample("gcvs.xml"), Position { ra: 291.3663, dec: 42.7844 }, 5.0).unwrap();
    assert_eq!((v[0].name.as_str(), v[0].kind), ("RR Lyr", Kind::Variable));

    let v = read("pgc", &sample("pgc.xml"), Position { ra: 210.91067, dec: 54.31165 }, 7200.0).unwrap();
    let whole = v.iter().find(|r| r.name == "NGC5457").unwrap().shape.unwrap();
    assert!((whole.radius_arcsec / 60.0 - 10.9).abs() < 0.1, "radius of M101: {whole:?}");
}

#[test]
fn an_old_header_is_read_and_entities_are_refused() {
    let old = sample("dtd_cone.xml");
    assert!(!cone(&old).unwrap().is_empty());
    let (head, rest) = old.split_once("SYSTEM \"http://cdsweb.u-strasbg.fr/xml/VOTable.dtd\"").unwrap();
    assert!(cone(&format!("{head}[<!ENTITY a \"b\">]{rest}")).is_err());
}

#[test]
fn a_cut_answer_keeps_what_came_but_is_never_complete() {
    let cut = sample("dtd_cone.xml").replacen("value=\"OK\"", "value=\"OVERFLOW\"", 1);
    assert!(matches!(votable::read(&cut, false), Err(Error::Truncated(_))));
    let (t, was_cut) = votable::read_even_cut(&cut, false).unwrap();
    assert!(was_cut && !t.rows.is_empty());
}

#[test]
fn a_busy_server_is_an_outage() {
    let ok = sample("ned.xml");
    let says = |m: &str| {
        let i = format!("<INFO name=\"QUERY_STATUS\" value=\"ERROR\">{m}</INFO><TABLE");
        votable::read(&ok.replacen("<TABLE", &i, 1), false)
    };
    assert!(matches!(says("Server overloaded: job rejected"), Err(Error::Outage(_))));
    assert!(matches!(
        votable::read(&ok.replacen("<TABLE", "<INFO name=\"Error\" value=\"\"/><TABLE", 1), false),
        Err(Error::Outage(_))
    ));
    assert!(matches!(says("The database is not currently reachable."), Err(Error::Outage(_))));
    assert!(matches!(says("unknown column ra"), Err(Error::Contract(_))));
}

#[test]
fn one_answer_for_several_catalogues() {
    let body = sample("vizier_bundle.xml");
    let of = |id: &str, body: &str| share(&source(id), &votable::read_all(body).ok()?, POINT, 15.0, 10.0);
    assert_eq!(of("vsx", &body).unwrap()[0].kind, Kind::ActiveNucleus);
    assert_eq!(of("milliquas", &body).unwrap()[0].name, "3C 273");
    assert!(of("gcvs", &body).unwrap().is_empty(), "asked, and it has nothing");
    // Anything odd sends the source to be asked on its own; it never becomes an empty answer.
    assert!(of("allwise", &body).is_none(), "not in the answer");
    assert!(of("gcvs", &body.replace("name=\"VarType\"", "name=\"Other\"")).is_none());
    assert!(of("gcvs", &body.replace("name=\"B/gcvs/gcvs_cat\"", "name=\"B/vsx/vsx\"")).is_none());
    assert!(of("vsx", &body.replace("185255</TD><TD>187.27792", "185255</TD><TD>18.27792")).is_none());
    assert!(of("vsx", &body[..body.len() / 2]).is_none());
    assert!(votable::read(&body, false).is_err(), "one table was expected");
}

#[test]
fn a_real_empty_is_empty() {
    assert!(read("gcvs", &sample("gcvs_empty.xml"), POINT, 2.0).unwrap().is_empty());
}

#[test]
fn every_fault_is_an_error() {
    let real = sample("ned.xml");
    ned(&real).unwrap();
    let blank_ra = {
        let i = real.find("<TD>187.").unwrap() + 4;
        let j = i + real[i..].find('<').unwrap();
        format!("{}{}", &real[..i], &real[j..])
    };
    assert!(ned(&blank_ra).is_err(), "blank position");
    for (what, a, b) in [
        ("renamed column", "name=\"prefname\"", "name=\"objname\""),
        ("renamed class column", "name=\"prefphytype\"", "name=\"type\""),
        ("renamed error column", "name=\"uncmaja\"", "name=\"sigma\""),
        ("RA declared in hours", "unit=\"deg\"", "unit=\"h\""),
        ("error in another unit", "unit=\"arcsec\"", "unit=\"arcmin\""),
        ("error status", "value=\"OK\"", "value=\"ERROR\""),
        ("truncated answer", "value=\"OK\"", "value=\"OVERFLOW\""),
        ("no status", "name=\"QUERY_STATUS\"", "name=\"OTHER\""),
        ("RA in hours without notice", "<TD>187.277", "<TD>12.4851"),
        ("lost declination sign", "<TD>2.052", "<TD>-2.052"),
        ("NaN position", "<TD>187.27", "<TD>NaN"),
        ("another serialisation", "TABLEDATA", "FITS"),
        ("lost cell", "<TD>AbLS</TD>", ""),
    ] {
        let broken = real.replace(a, b);
        assert_ne!(broken, real, "«{what}» changed nothing");
        assert!(ned(&broken).is_err(), "«{what}» was accepted");
    }
}

#[test]
fn cut_at_any_byte_is_an_error() {
    for (name, f) in [("ned.xml", ned as fn(&str) -> _), ("scs_gavo.xml", cone), ("scs_heasarc.xml", cone)] {
        let real = sample(name);
        f(&real).unwrap_or_else(|e| panic!("{name}: {e}"));
        let end = real.trim_end().len();
        for i in (0..end).step_by(97).chain([end - 1]).filter(|i| real.is_char_boundary(*i)) {
            assert!(f(&real[..i]).is_err(), "{name} cut at {i} was accepted");
        }
    }
}

#[test]
fn server_pages_and_errors() {
    for (id, m) in [
        ("ned", "cds_404.html"),
        ("ned", "ned_err.xml"),
        ("gcvs", "vizier_error.xml"),
        ("gcvs", "vizier_other_table.xml"),
    ] {
        assert!(read(id, &sample(m), POINT, 60.0).is_err(), "{m}");
    }
    assert!(matches!(read("vsx", &sample("vsx_truncated.xml"), POINT, 60.0), Err(Error::Truncated(_))));
    assert!(ned("").is_err());
    assert!(ned("<!DOCTYPE v [<!ENTITY a \"b\">]><VOTABLE/>").is_err());
    let mut f = source("ned");
    f.max_rows = 3;
    let t = votable::read(&sample("ned.xml"), true).unwrap();
    assert!(matches!(interpret(&f, &t), Err(Error::Truncated(_))));
}

#[test]
fn registry_services() {
    assert!(!cone(&sample("scs_lamost.xml")).unwrap().is_empty());
    assert!(!cone(&sample("scs_heasarc.xml")).unwrap().is_empty());
    assert!(cone(&sample("scs_error.xml")).is_err());
    let lamost = sample("scs_lamost.xml");
    let blind = lamost.replace("pos.eq.ra", "x").replace("POS_EQ_RA", "x");
    assert!(blind != lamost && cone(&blind).is_err(), "no RA column");

    let u = cone_address("https://a.org/cone?table=a1&showoffsets&", POINT, 3.6).unwrap();
    assert_eq!(u.query(), Some("table=a1&showoffsets=&RA=187.2779000&DEC=2.0524000&SR=0.0010000"));
    assert!(cone_address("https://a.org/scs.xml", POINT, 3.6).unwrap().as_str().contains("scs.xml?RA="));
}

/// One row with a name, a position, a missing value and a flag, as BINARY2 stores it.
#[test]
fn binary2() {
    let mut b = vec![0b0001_0000u8];
    b.extend(3u32.to_be_bytes());
    b.extend(b"abc");
    b.extend(187.2779f64.to_be_bytes());
    b.extend(2.0524f64.to_be_bytes());
    b.extend(7i16.to_be_bytes());
    let code = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text: String = b
        .chunks(3)
        .map(|c| {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            (0..4)
                .map(|i| if i <= c.len() { code[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' })
                .collect::<String>()
        })
        .collect();
    let xml = |s: &str| {
        format!(
            "<VOTABLE><RESOURCE><TABLE><FIELD name='n' datatype='char' arraysize='*' ucd='meta.id;meta.main'/>\
             <FIELD name='a' datatype='double' unit='deg' ucd='pos.eq.ra;meta.main'/>\
             <FIELD name='d' datatype='double' unit='deg' ucd='pos.eq.dec;meta.main'/><FIELD name='s' datatype='short'/>\
             <DATA><BINARY2><STREAM encoding='base64'>{s}</STREAM></BINARY2></DATA></TABLE></RESOURCE></VOTABLE>"
        )
    };
    let t = votable::read(&xml(&text), false).unwrap();
    assert_eq!(t.rows, [["abc", "187.2779", "2.0524", ""]]);
    assert_eq!(cone(&xml(&text)).unwrap()[0].name, "abc");
    assert!(votable::read(&xml(&text[..text.len() - 4]), false).is_err());
}

#[test]
fn skybot_real_and_broken() {
    let real = sample("skybot.txt");
    let v = skybot::read(&real).unwrap();
    assert_eq!((v[0].name.as_str(), v[0].kind), ("2017 SU190", Kind::SolarSystem));
    assert!(POINT.separation(&v[0].pos) < 60.0);
    for (a, b) in [
        ("# Flag: 1", "# Flag: -1"),
        ("# Flag: 1", "<html>"),
        ("RA(h)", "RA(deg)"),
        ("Err(arcsec)", "Err(mas)"),
        (" | MB>Middle", ""),
        ("12 29", "12 99"),
    ] {
        let broken = real.replacen(a, b, 1);
        assert_ne!(broken, real, "{a}");
        assert!(skybot::read(&broken).is_err(), "{a} -> {b}");
    }
    let theirs = "# Flag: -1\n# Ticket: 1\ncomputeEphemeris: Connection closed";
    assert!(matches!(skybot::read(theirs), Err(Error::Outage(_))));
    let ours = "# Flag: -1\n# Ticket: 1\nBad request: epoch cannot be empty";
    assert!(matches!(skybot::read(ours), Err(Error::Contract(_))));
    let head: String = real.lines().take(3).map(|l| format!("{l}\n")).collect();
    assert!(skybot::read(&head).is_err() && skybot::read("").is_err());
}

fn zip(name: &str, csv: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(csv.as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}
fn database() -> rusqlite::Connection {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    store::prepare(&db).unwrap();
    db
}

#[test]
fn tns_daily_and_hourly() {
    let mut db = database();
    let daily = |csv: &str| zip("tns_public_objects.csv", csv);
    let real = sample("tns.csv");
    assert_eq!(local::import_tns(&mut db, daily(&real), 1).unwrap(), 4);
    let p = Position { ra: 210.9107, dec: 54.31165 };
    let v = local::search(&db, "tns", p, 5.0).unwrap();
    assert_eq!((v[0].name.as_str(), v[0].class.as_deref(), v[0].kind), ("SN 2023ixf", Some("SN II"), Kind::Supernova));
    assert_eq!(local::by_name(&db, "2023IXF").unwrap().name, "SN 2023ixf");

    // A short or changed file cannot erase the good copy.
    assert!(local::import_tns(&mut db, daily(&real), local::MIN_TNS).is_err());
    assert!(local::import_tns(&mut db, daily(&real.replace("declination", "dec")), 1).is_err());
    assert!(local::import_tns(&mut db, b"PK broken".to_vec(), 1).is_err());
    assert_eq!(local::search(&db, "tns", p, 5.0).unwrap().len(), 1);

    let until = store::meta_time(&db, "tns_until").unwrap();
    assert_eq!(until.to_rfc3339(), "2026-12-22T00:00:00+00:00", "the file ends when its day starts");
    let hour = |start: &str| zip("x.csv", &sample("tns_01.csv").replacen("2026-12-23 00:00:00 -", start, 1));
    let real_start = until + TimeDelta::days(1);
    assert!(!local::update_tns(&mut db, hour("2026-12-23 05:00:00 -"), real_start).unwrap(), "another hour");
    // With yesterday missing, today's rows are added but the copy does not claim to be complete.
    assert!(local::update_tns(&mut db, hour("2026-12-23 00:00:00 -"), real_start).unwrap());
    assert!(local::by_name(&db, "AT 2026apou").is_some());
    assert_eq!(store::meta_time(&db, "tns_until"), Some(until));
    assert!(local::describe(&db, "tns").unwrap().contains("plus 2026-12-23 up to 01:00"));
    // A real hour without reports: only its date.
    let quiet = zip("x.csv", "2026-12-23 01:00:00 - 02:00:00\n");
    assert!(local::update_tns(&mut db, quiet, real_start + TimeDelta::hours(1)).unwrap());
    let broken = zip("x.csv", "2026-12-23 02:00:00 - 03:00:00\n<html>");
    assert!(local::update_tns(&mut db, broken, real_start + TimeDelta::hours(2)).is_err());
    // Without a gap, it moves forward.
    assert!(local::update_tns(&mut db, hour("2026-12-22 00:00:00 -"), until).unwrap());
    assert_eq!(store::meta_time(&db, "tns_until"), Some(until + TimeDelta::hours(1)));

    let limit = TimeDelta::hours(36);
    assert!(local::is_current(&db, "tns", until + TimeDelta::hours(30), limit).is_ok());
    assert!(local::is_current(&db, "tns", until + TimeDelta::hours(40), limit).is_err());
}

#[test]
fn exoplanets() {
    let mut db = database();
    let csv = "pl_name,ra,dec,discoverymethod,disc_year\n\"51 Peg b\",344.3667,20.7689,\"Radial Velocity\",1995\n";
    local::import_exoplanets(&mut db, csv.as_bytes(), 1).unwrap();
    assert_eq!(local::by_name(&db, "51 peg b").unwrap().kind, Kind::Exoplanet);
    assert!(local::import_exoplanets(&mut db, csv.as_bytes(), local::MIN_EXOPLANETS).is_err());
    assert!(local::import_exoplanets(&mut db, b"<html>blocked</html>", 1).is_err());
    assert!(local::by_name(&db, "51 Peg b").is_some());
}

#[test]
fn names() {
    let real = sample("sesame.txt");
    let r = read_sesame(&real).unwrap().unwrap();
    assert!(r.pos.separation(&Position { ra: 210.910675, dec: 54.31165 }) < 0.1);
    assert_eq!(read_sesame(&sample("sesame_unknown.txt")).unwrap(), None);
    assert!(read_sesame(&real[..real.len() / 2]).is_err() && read_sesame("<html>").is_err());
    let r = read_ned(&sample("ned_lookup.json")).unwrap().unwrap();
    assert_eq!(r.name, "3C 273");
    assert_eq!(read_ned(&sample("ned_lookup_unknown.json")).unwrap(), None);
    assert!(read_ned("{}").is_err() && read_ned("<html>").is_err());
}

#[test]
fn canaries_notice_changes() {
    let v = ned(&sample("ned.xml")).unwrap();
    let good = Canary {
        kind: CanaryKind::Known,
        ra: 187.2779154,
        dec: 2.0523883,
        radius: None,
        date: None,
        name: Some("3C 273".into()),
        class: Some("QSO".into()),
        tolerance: 1.0,
    };
    assert!(judge(&good, &v).is_ok());
    assert!(judge(&Canary { ra: 187.279, ..good.clone() }, &v).is_err());
    assert!(judge(&Canary { class: Some("G".into()), ..good.clone() }, &v).is_err());
    assert!(judge(&good, &[]).is_err());
    assert!(judge(&Canary { kind: CanaryKind::Empty, ..good }, &v).is_err());
}

#[test]
fn only_position_radius_and_date_go_out() {
    for f in load().unwrap() {
        for b in &f.urls {
            let u = address(
                &f,
                b,
                Ask { pos: POINT, radius: 5.0, date: Utc::now(), observatory: Observatory::EARTH_CENTRE, kinds: &[] },
            )
            .unwrap();
            let u = u.to_string().to_lowercase();
            assert!(u.starts_with("https://"));
            assert!(["mail", "user", "@"].iter().all(|x| !u.contains(x)), "{u}");
        }
    }
}

#[test]
fn jpl_real_and_broken() {
    let read = skybot::jpl::read;
    let body = sample("jpl_known.json");
    let known = source("jpl");
    judge(known.canaries.iter().find(|c| c.kind == CanaryKind::Known).unwrap(), &read(&body).unwrap()).unwrap();
    assert!(read(&sample("jpl_empty.json")).unwrap().is_empty());
    for (from, to) in [
        ("\"n_second_pass\"", "\"other\""),
        ("Astrometric RA", "Apparent RA"),
        ("12:29:04.75", "12:79:04.75"),
        ("NASA/JPL Small", "Another small"),
    ] {
        assert!(body.contains(from) && read(&body.replacen(from, to, 1)).is_err(), "{from}");
    }
    assert!(read(&sample("jpl_empty.json").replace("no matching records", "too busy")).is_err());
    assert!(read(&body[..body.len() / 2]).is_err() && read("<html>").is_err());

    let at = |ra, dec| {
        let date = "2023-02-25T00:00:00Z".parse().unwrap();
        let a =
            Ask { pos: Position { ra, dec }, radius: 59.0, date, observatory: Observatory::EARTH_CENTRE, kinds: &[] };
        address(&source("jpl"), "https://ssd-api.jpl.nasa.gov/sb_ident.api", a).unwrap().to_string()
    };
    let u = at(187.2697225, -2.0463);
    assert!(u.contains("fov-ra-center=12-29-04.73&fov-dec-center=M02-02-46.68"), "{u}");
    assert!(u.contains("obs-time=2023-02-25_00%3A00%3A00") && u.contains("fov-dec-hwidth=0.016667"), "{u}");
    assert!(
        at(359.9999999, 60.0).contains("fov-ra-center=00-00-00.00") && at(1.0, 60.0).contains("fov-ra-hwidth=0.03335")
    );
    assert!(at(1.0, 89.999).contains("fov-ra-hwidth=180"));
}

#[test]
fn a_type_filter_reaches_the_query() {
    let f = source("simbad");
    let u = address(
        &f,
        &f.urls[0],
        Ask {
            pos: POINT,
            radius: 60.0,
            date: Utc::now(),
            observatory: Observatory::EARTH_CENTRE,
            kinds: &[Kind::Supernova],
        },
    );
    let q = u.unwrap().query_pairs().find(|(k, _)| k == "QUERY").unwrap().1.into_owned();
    assert!(q.ends_with("AND otype IN ('SN*')"), "{q}");
}

#[test]
fn one_object_in_several_catalogues_is_one_entry() {
    let f = |sep: f64, dec: f64, kind| Found {
        proper_motion: None,
        name: "x".into(),
        class: None,
        kind,
        position: Position { ra: 10.0, dec },
        date: None,
        separation_arcsec: sep,
        sources: vec![],
        redshift: None,
        outline: None,
        magnitude: None,
    };
    let v = merge(vec![
        ("a".into(), f(10.0, 10.0 / 3600.0, Kind::Supernova)),
        ("b".into(), f(10.5, 10.5 / 3600.0, Kind::Transient)),
        ("a".into(), f(10.2, 10.2 / 3600.0, Kind::Supernova)),
        ("b".into(), f(10.1, -10.1 / 3600.0, Kind::Supernova)),
    ]);
    assert_eq!(v.len(), 3);
    // "b" at 10.5 joins the closest of the two from "a".
    let joined = v.iter().find(|x| x.sources.len() == 2).unwrap();
    assert_eq!((joined.separation_arcsec, joined.sources.join("+")), (10.2, "a+b".into()));
}

/// The real answer of Gaia, with the column of the brightness added (derived from the recorded one: what the server sends
/// when `phot_g_mean_mag` is asked for). Row k has 12.5 + k, and the first one has none.
fn gaia_with_magnitude(unit: &str) -> String {
    let field = format!(
        "<FIELD datatype=\"float\" name=\"phot_g_mean_mag\" ucd=\"phot.mag;em.opt\" unit=\"{unit}\">\n</FIELD>\n<DATA>"
    );
    let mut out = String::new();
    for (k, part) in sample("gaia.xml").replacen("<DATA>", &field, 1).split_inclusive("</TR>").enumerate() {
        let cell = match k {
            0 => "    <TD></TD>\n".to_string(),
            n => format!("    <TD>{}</TD>\n", 12.5 + n as f64),
        };
        match part.rfind("  </TR>") {
            Some(i) => {
                out += &part[..i];
                out += &cell;
                out += &part[i..];
            }
            None => out += part,
        }
    }
    out
}

#[test]
fn a_magnitude_is_read_with_its_band_and_never_made_up() {
    let here = Position { ra: 269.4481, dec: 4.7404 };
    let v = read("gaia", &gaia_with_magnitude("mag"), here, 300.0).unwrap();
    let mags: Vec<_> = v.iter().map(|r| r.magnitude.clone()).collect();
    assert!(mags[0].is_none(), "an empty cell is no magnitude: {:?}", mags[0]);
    let m = mags[1].as_ref().expect("the second row has one");
    assert_eq!((m.value, m.band.as_str()), (13.5, "G"));
    assert!(mags.iter().filter(|m| m.is_some()).count() == v.len() - 1);
    // Not in a magnitude unit: the answer is read all the same, with no brightness, and not refused
    let v = read("gaia", &gaia_with_magnitude("mas"), here, 300.0).unwrap();
    assert!(v.iter().all(|r| r.magnitude.is_none()));
    // An answer from before the column was asked for has none either
    let v = read("gaia", &sample("gaia.xml"), here, 300.0).unwrap();
    assert!(v.iter().all(|r| r.magnitude.is_none()));
    // A service that gives no magnitude column in its configuration never has one
    assert!(
        source("simbad").columns.unwrap().magnitude.is_none() && source("gaia").columns.unwrap().magnitude.is_some()
    );
}

#[test]
fn two_services_never_mix_their_magnitudes_and_the_first_to_give_one_keeps_it() {
    use astrocrab::model::Magnitude;
    use astrocrab::region::Cited;
    let f = |mag: Option<(&str, f64, &str)>, sep: f64| Found {
        proper_motion: None,
        name: "x".into(),
        class: None,
        kind: Kind::Star,
        position: Position { ra: 10.0, dec: 10.0 },
        date: None,
        separation_arcsec: sep,
        sources: vec![],
        redshift: None,
        outline: None,
        magnitude: mag.map(|(s, v, b)| Cited { value: Magnitude { value: v, band: b.into() }, source: s.into() }),
    };
    let v = merge(vec![("a".into(), f(None, 1.0)), ("b".into(), f(Some(("b", 12.0, "G")), 1.5))]);
    assert_eq!(v.len(), 1);
    let m = v[0].magnitude.as_ref().unwrap();
    assert_eq!((m.source.as_str(), m.value.band.as_str(), m.value.value), ("b", "G", 12.0));
    let v = merge(vec![("a".into(), f(Some(("a", 11.0, "r")), 1.0)), ("b".into(), f(Some(("b", 12.0, "G")), 1.5))]);
    assert_eq!(v[0].magnitude.as_ref().unwrap().value.band, "r", "the second one is not mixed in");
}
