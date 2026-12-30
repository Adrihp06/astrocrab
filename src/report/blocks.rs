//! The content of a report as plain blocks, so that HTML and Markdown say the same thing.
use super::{chance, num, plain};
use serde_json::Value;

pub enum Block {
    Heading(u8, String),
    Para(String),
    /// Label and value
    Facts(Vec<(String, String)>),
    Table(Vec<String>, Vec<Vec<String>>),
    List(Vec<String>),
    /// Label and a link made by this program
    Links(Vec<(String, String)>),
    /// A picture next to the report, by file name
    Picture(String, String),
    /// A statement that the reader must not miss
    Notice(String),
}

// Show the individual catalogue values without rounding away discrepancies.
fn host_part(p: &Value) -> String {
    let z = p["redshift"].as_f64().map_or_else(String::new, |z| format!(", z = {z}"));
    format!("{} {}{z}", s(&p["source"]), s(&p["name"]))
}

fn s(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(x) => plain(x),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn arcsec(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |x| format!("{x:.2}\""))
}

fn pixels(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |x| format!("{x:.2} px"))
}

pub fn build(doc: &Value) -> Vec<Block> {
    use Block::*;
    let a = &doc["analysis"];
    let mut b = vec![];
    let command = s(&doc["command"]);
    b.push(Heading(1, format!("Astrocrab {command} report")));
    let v = &a["verdict"];
    b.push(Facts(vec![
        ("Result".into(), super::title(v["value"].as_str().unwrap_or_default())),
        ("Why".into(), s(&v["reason"])),
        ("Meaning".into(), s(&v["meaning"])),
    ]));
    if v["adjusted"] == true {
        b.push(Notice(format!(
            "The sky service verdict was {}, and it was lowered to {} because of what was not asked.",
            s(&v["engine_value"]).replace('_', " "),
            s(&v["value"]).replace('_', " ")
        )));
    }
    for w in a["warnings"].as_array().into_iter().flatten() {
        b.push(Notice(s(w)));
    }
    image_blocks(doc, &mut b);
    let q = &doc["query"];
    if q.is_object() {
        b.push(Heading(2, "Position for the sky query".into()));
        b.push(Facts(vec![
            ("Sent to the services".into(), s(&q["sent"])),
            ("RA, Dec (deg)".into(), format!("{} {}", num(&q["position"]["ra"], 7), num(&q["position"]["dec"], 7))),
            ("Based on".into(), s(&q["basis_text"])),
            ("1 sigma error".into(), arcsec(&q["error_arcsec"])),
            (
                "Date used in the query".into(),
                if q["date"].is_null() {
                    "none".into()
                } else {
                    format!("{} ({})", s(&q["date"]), s(&q["date_source"]))
                },
            ),
            ("Observatory".into(), s(&q["observatory"])),
            ("Solar System services".into(), s(&q["solar_system"])),
        ]));
    }
    sky_blocks(doc, &mut b);
    if let Some(extra) = doc["sky"]["outcome"].get("sweep").filter(|v| v.is_object()) {
        b.push(Heading(2, "Extended position search".into()));
        b.push(Para(format!("VizieR and VO cone services. {} requested, {} with candidates, {} empty, {} failed. At most one nearby record per additional table. These associations need review.",
        s(&extra["asked"]),s(&extra["with_records"]),s(&extra["empty"]),s(&extra["failed"]))));
        for part in extra["missing_parts"].as_array().into_iter().flatten() {
            b.push(Notice(s(part)));
        }
        let rows: Vec<_> = extra["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                vec![
                    s(&r["source"]),
                    s(&r["name"]),
                    s(&r["class"]),
                    num(&r["position"]["ra"], 7),
                    num(&r["position"]["dec"], 7),
                    arcsec(&r["separation_arcsec"]),
                    s(&r["compatible"]),
                ]
            })
            .collect();
        if !rows.is_empty() {
            b.push(Table(
                ["Source", "Name", "Class", "RA (deg)", "Dec (deg)", "Offset", "Compatible"].map(String::from).to_vec(),
                rows,
            ));
        }
        let failures: Vec<_> = extra["failures"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| vec![s(&f["service"]), s(&f["reason"])])
            .collect();
        if !failures.is_empty() {
            b.push(Table(vec!["Unavailable".into(), "Reason".into()], failures));
        }
    }
    if doc["cutout"].is_object() {
        let c = &doc["cutout"];
        b.push(Heading(2, "Comparison with a survey".into()));
        match c["file"].as_str() {
            Some(f) => {
                b.push(Picture(f.into(), "Your image next to a public survey at the same place".into()));
                b.push(Para(format!("Right panel: {}.", s(&c["survey"]))));
            }
            None => b.push(Notice(format!("No picture was made: {}", s(&c["error"])))),
        }
        for n in c["notes"].as_array().into_iter().flatten() {
            b.push(Para(s(n)));
        }
    }
    let l: Vec<(String, String)> = a["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| Some((plain(l["label"].as_str()?), l["url"].as_str()?.to_string())))
        .collect();
    if !l.is_empty() {
        b.push(Heading(2, "Links".into()));
        b.push(Links(l));
    }
    b.push(Heading(2, "Limits".into()));
    b.push(List(a["limits"].as_array().into_iter().flatten().map(s).collect()));
    b.push(Heading(2, "Provenance".into()));
    let mut f = vec![
        ("Program".into(), format!("astrocrab {}", s(&doc["astrocrab_version"]))),
        ("Written (UTC)".into(), s(&doc["generated_utc"])),
        ("Report schema".into(), format!("{} version {}", s(&doc["schema"]), s(&doc["version"]))),
        (
            "Sky answer".into(),
            format!(
                "{}{}",
                s(&doc["sky"]["status"]),
                doc["sky"]["why"].as_str().map_or(String::new(), |w| format!(" ({})", plain(w)))
            ),
        ),
    ];
    if let Some(h) = doc["image"]["sha256"].as_str() {
        f.push(("Image SHA-256".into(), plain(h)));
    }
    b.push(Facts(f));
    b
}

fn image_blocks(doc: &Value, b: &mut Vec<Block>) {
    use Block::*;
    let i = &doc["image"];
    if !i.is_object() {
        return;
    }
    b.push(Heading(2, "Image".into()));
    let d = &i["date"];
    let date = match d["utc"].as_str() {
        Some(u) => format!("{} ({}, from {})", plain(u), s(&d["meaning"]), s(&d["source"])),
        None => "MISSING: the header has no date with a time".into(),
    };
    let supplied = d["supplied"]["utc"].as_str().map(|u| format!("{} ({})", plain(u), s(&d["supplied"]["meaning"])));
    b.push(Facts(vec![
        ("File".into(), s(&i["file"])),
        ("Part".into(), s(&i["part"])),
        (
            "Size".into(),
            format!("{} x {} pixels, {}\" per pixel", s(&i["width"]), s(&i["height"]), num(&i["arcsec_per_pixel"], 4)),
        ),
        ("Date in the header".into(), date),
        ("Date supplied with --date".into(), supplied.clone().unwrap_or_else(|| "none".into())),
        ("Exposure (s)".into(), s(&i["exposure_s"])),
        ("Filter".into(), s(&i["filter"])),
        ("Telescope".into(), s(&i["telescope"])),
        ("Instrument".into(), s(&i["instrument"])),
        ("Observatory (header)".into(), s(&i["observatory_header"])),
        (
            "WCS".into(),
            format!(
                "{}; pixel to sky and back differs by {} pixel",
                s(&i["wcs"]["projection"]),
                i["wcs"]["roundtrip_pixels"].as_f64().map_or("-".into(), |x| format!("{x:.1e}"))
            ),
        ),
    ]));
    match (d["utc"].is_string(), supplied.is_some()) {
        (false, false) => b.push(Notice("The image says no date. The Solar System services were not asked, and no date enters the query.".into())),
        (false, true) => b.push(Notice("The file has no date: the date used is the one supplied with --date, not one read from the image. Solar System results are valid only if it is right.".into())),
        (true, true) => b.push(Notice("The date supplied with --date replaces the date of the header in the query.".into())),
        _ => {}
    }
    let r = &doc["request"];
    if r.is_object() {
        b.push(Heading(2, "Pixel".into()));
        b.push(Facts(vec![
            (
                "Given".into(),
                format!(
                    "{} {} (first pixel is {})",
                    s(&r["given"]["x"]),
                    s(&r["given"]["y"]),
                    s(&r["given"]["origin_text"])
                ),
            ),
            ("FITS pixel".into(), format!("{} {}", num(&r["fits"]["x"], 3), num(&r["fits"]["y"], 3))),
            ("RA, Dec (deg)".into(), format!("{} {}", num(&r["sky"]["ra"], 7), num(&r["sky"]["dec"], 7))),
        ]));
        for w in r["warnings"].as_array().into_iter().flatten() {
            b.push(Notice(s(w)));
        }
    }
    let m = &doc["measurement"];
    if m.is_object() {
        b.push(Heading(2, "Measurement in the image (this program, not a catalogue)".into()));
        b.push(Para(s(&m["summary"])));
        if let Some(src) = m["source"].as_object().map(|_| &m["source"]) {
            b.push(Facts(vec![
                ("Name".into(), s(&src["name"])),
                (
                    "Centre (FITS pixel)".into(),
                    format!("{} {} (1 sigma {})", num(&src["x"], 3), num(&src["y"], 3), pixels(&src["error_pixels"])),
                ),
                (
                    "RA, Dec (deg)".into(),
                    format!(
                        "{} {} (1 sigma {})",
                        num(&src["ra"], 7),
                        num(&src["dec"], 7),
                        arcsec(&src["error_arcsec"])
                    ),
                ),
                (
                    "Offset from the pixel".into(),
                    format!("{} = {}", pixels(&src["offset_pixels"]), arcsec(&src["offset_arcsec"])),
                ),
                ("Flux".into(), format!("{} +- {}", s(&src["flux"]), s(&src["flux_error"]))),
                (
                    "Magnitude".into(),
                    if src["mag"].is_null() {
                        "no zero point in the header".into()
                    } else {
                        format!("{} +- {}", num(&src["mag"], 3), num(&src["mag_error"], 3))
                    },
                ),
                ("S/N".into(), s(&src["snr"])),
                ("Width (FWHM)".into(), pixels(&src["fwhm_pixels"])),
                (
                    "Flags".into(),
                    if src["flags"].as_array().is_some_and(|f| f.is_empty()) {
                        "none".into()
                    } else {
                        src["flags"].as_array().into_iter().flatten().map(s).collect::<Vec<_>>().join(", ")
                    },
                ),
            ]));
        }
        let rows = |key: &str| -> Vec<Vec<String>> {
            m[key]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    vec![
                        s(&c["name"]),
                        format!("{} {}", num(&c["x"], 2), num(&c["y"], 2)),
                        pixels(&c["distance_pixels"]),
                        arcsec(&c["distance_arcsec"]),
                        s(&c["snr"]),
                        s(&c["flags"]),
                    ]
                })
                .collect()
        };
        let head = ["Name", "Pixel", "From the pixel", "From the pixel", "S/N", "Flags"].map(String::from).to_vec();
        if m["status"] == "multiple" {
            b.push(Para("Candidates within the search radius. None was chosen.".into()));
            b.push(Table(head.clone(), rows("candidates")));
        }
        if m["neighbours"].as_array().is_some_and(|n| !n.is_empty()) {
            b.push(Para("Other detections nearby in the image:".into()));
            b.push(Table(head, rows("neighbours")));
        }
        for n in m["notes"].as_array().into_iter().flatten() {
            b.push(Para(s(n)));
        }
    }
}

fn sky_blocks(doc: &Value, b: &mut Vec<Block>) {
    use Block::*;
    let a = &doc["analysis"];
    b.push(Heading(2, "Position coincidences and published classes".into()));
    if a["groups"].as_array().is_none_or(Vec::is_empty) {
        b.push(Para(match doc["sky"]["status"].as_str() {
            Some("not_asked") => "No service was asked.".into(),
            _ => "No catalogue object lies within 5 sigma of the position. See the services below to know what that covers.".into(),
        }));
    }
    if a["groups"].as_array().is_some_and(|g| !g.is_empty()) {
        b.push(Para("A coincidence is a position that agrees with the one asked, within its error. It is not an identification. Members of a group lie within 1.5\" of the first one. That does not make them one object: a service that lists two entries lists two objects, and only a catalogue's own cross-identification can say that names of different services are the same object.".into()));
    }
    let mut published: Vec<Vec<String>> = vec![];
    let mut measurements = vec![];
    for (n, g) in a["groups"].as_array().into_iter().flatten().enumerate() {
        let aliases: Vec<String> = g["aliases"].as_array().into_iter().flatten().map(s).collect();
        b.push(Heading(3, format!("Coincidence group {}: {}", n + 1, aliases.join("; "))));
        b.push(Para(format!("Members lie within {} of each other.", arcsec(&g["max_member_separation_arcsec"]))));
        if g["same_service_distinct"].as_array().is_some_and(|v| !v.is_empty()) {
            b.push(Notice(plain(&s(&g["reading"]))));
        }
        if let Some(d) = g["disagreement"].as_str() {
            b.push(Notice(plain(d)));
        }
        let mut rows = vec![];
        for m in g["members"].as_array().into_iter().flatten() {
            rows.push(vec![
                s(&m["source"]),
                s(&m["name"]),
                arcsec(&m["separation_query_arcsec"]),
                arcsec(&m["separation_clicked_arcsec"]),
                arcsec(&m["separation_measured_arcsec"]),
                s(&m["separation_sigma"]),
                if m["compatible"] == true { "yes".into() } else { "no (nearby)".into() },
                chance(&m["chance"]),
                s(&m["date"]),
            ]);
            let values = super::values::measurements(m);
            if !values.is_empty() {
                let fields = values.into_iter().map(|(name, v)| format!("{name} {v}")).collect::<Vec<_>>().join(" · ");
                measurements.push(vec![(n + 1).to_string(), s(&m["source"]), s(&m["name"]), fields]);
            }
            published.push(vec![
                format!("{}", n + 1),
                s(&m["source"]),
                s(&m["name"]),
                s(&m["class"]),
                s(&m["kind"]),
                if m["reliable"] == true { "yes".into() } else { "no".into() },
            ]);
        }
        b.push(Table(
            [
                "Service",
                "Name",
                "From query position",
                "From the pixel",
                "From measured centre",
                "Sigma",
                "Compatible",
                "Chance",
                "Date",
            ]
            .map(String::from)
            .to_vec(),
            rows,
        ));
    }
    if !published.is_empty() {
        b.push(Heading(3, "Classifications published by the services".into()));
        b.push(Para("Astrocrab does not classify objects. The class is the word of each service; the kind is how the service definition files that word, and \"reliable\" says whether the word names a real type rather than a shape in an image.".into()));
        b.push(Table(
            ["Group", "Service", "Name", "Class as published", "Kind", "Class reliable"].map(String::from).to_vec(),
            published,
        ));
    }
    if !measurements.is_empty() {
        b.push(Heading(3, "Catalogue measurements".into()));
        b.push(Para("Values belong to the named catalogue entry. Magnitudes are in the stated bands. The exposure supplies an independent pixel measurement.".into()));
        b.push(Table(["Group", "Service", "Name", "Reported values"].map(String::from).to_vec(), measurements));
    }
    if let Some(h) = a["host"].as_object().map(|_| &a["host"]) {
        b.push(Heading(3, "Host galaxy".into()));
        if let Some(coverage) = a["host_coverage"].as_str() {
            b.push(Notice(plain(coverage)));
        }
        let saved = h["saved_answer_unverified"] == true;
        b.push(Para(format!(
            "{} at {} ({} radii){}. {}",
            s(&h["name"]),
            arcsec(&h["separation_arcsec"]),
            num(&h["radii"], 2),
            h["redshift"].as_f64().map_or(String::new(), |z| format!(", z = {z:.4}")),
            if saved {
                "Saved association, not verified in this version.".to_string()
            } else {
                "Preferred by geometry (the least distance in galaxy radii among the galaxies listed): this is a position coincidence, not a physical identification.".to_string()
            }
        )));
        match h["doubt"].as_str() {
            Some(d) => b.push(Notice(format!("Not sure: {}", plain(d)))),
            None if h["sure"] == true => {
                b.push(Para("No other listed galaxy holds the position inside its extent.".into()))
            }
            None => {}
        }
        if let Some(parts) = h["merged_from"].as_array().filter(|p| !p.is_empty()) {
            let list: Vec<String> = parts
                .iter()
                .map(|p| {
                    format!("{} ({} from the merged position)", host_part(p), arcsec(&p["from_merged_position_arcsec"]))
                })
                .collect();
            b.push(Para(format!(
                "Grouped by position. {}. The group uses the largest ellipse. Catalogue redshifts can be estimates. Verify the identities and spectra separately.",
                list.join(" · ")
            )));
        }
    }
    if let Some(list) = a["possible_hosts"].as_array().filter(|l| !l.is_empty()) {
        b.push(Heading(3, "Galaxies that could hold the position".into()));
        b.push(Para("Candidates, nearest in galaxy radii first, each with its own separation from the position asked. Below 1 radius the position is inside the galaxy's extent; where nobody measured the size, 4\" is assumed.".into()));
        let rows = list
            .iter()
            .take(8)
            .map(|c| {
                let mut notes: Vec<String> = vec![];
                if c["shape"].is_null() {
                    notes.push("size not measured".into());
                }
                if c["pairing_unverified"] == true {
                    notes.push("pairing from the saved query, not verified in this version".into());
                }
                if let Some(m) = c["merged_from"].as_array().filter(|m| !m.is_empty()) {
                    notes.push(format!(
                        "read as one by position from: {}",
                        m.iter().map(host_part).collect::<Vec<_>>().join(", ")
                    ));
                }
                vec![
                    s(&c["name"]),
                    c["sources"].as_array().into_iter().flatten().map(s).collect::<Vec<_>>().join(", "),
                    arcsec(&c["separation_arcsec"]),
                    num(&c["radii"], 2),
                    c["redshift"].as_f64().map_or("-".into(), |z| format!("{z:.4}")),
                    notes.join("; "),
                ]
            })
            .collect();
        b.push(Table(
            ["Galaxy", "Listed by", "From the position", "Radii", "z", "Note"].map(String::from).to_vec(),
            rows,
        ));
    }
    if a["disagreements"].as_array().is_some_and(|d| !d.is_empty()) {
        b.push(Heading(3, "Disagreements".into()));
        b.push(List(a["disagreements"].as_array().into_iter().flatten().map(|d| s(&d["what"])).collect()));
    }
    b.push(Heading(2, "Services".into()));
    let c = &a["coverage"];
    if c.is_object() {
        b.push(Para(format!(
            "{} with objects, {} covering and listing nothing, {} listing nothing without saying what they cover, {} not covering this place, {} with no answer, {} still pending.",
            s(&c["match"]), s(&c["no_match"]), s(&c["no_match_coverage_unknown"]), s(&c["not_covered"]), s(&c["no_answer"]), s(&c["pending"])
        )));
        if c["other_date"].as_u64().is_some_and(|n| n > 0) {
            b.push(Notice(format!("{} Solar System service(s) answered for another date than that of this image; their results are not used.", s(&c["other_date"]))));
        }
    }
    let rows = a["services"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let said = r["failure"]["explanation"]
                .as_str()
                .map(plain)
                .or_else(|| r["detail"].as_str().map(plain))
                .unwrap_or_default();
            vec![s(&r["source"]), s(&r["title"]), s(&r["class"]).replace('_', " "), s(&r["reading"]), said]
        })
        .collect();
    if a["services"].as_array().is_some_and(|v| !v.is_empty()) {
        b.push(Table(["Service", "Title", "Result", "Meaning", "Detail"].map(String::from).to_vec(), rows));
    }
}
