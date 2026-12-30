//! Saved point reports (`identify --report FILE.json`) joined to the page of the field they were made in. A report is
//! joined only after it is checked to be of this very image and of a detection or a pixel that is here. What is taken from it
//! is what it says service by service: the records that each service listed and whether each one answered. Its host, its
//! verdict, its groups of aliases and its own measurement are not taken: they belong to that one question and would claim
//! more here than the field supports.
use crate::geo::Position;
use crate::view::grid::Grid;
use serde_json::{Value, json};

/// What a report is checked against.
pub struct Field<'a> {
    pub sha256: &'a str,
    pub part: usize,
    pub plane: usize,
    pub width: f64,
    pub height: f64,
    pub grid: Option<&'a Grid>,
    pub detections: &'a [Det],
}

/// A detection of the page, as the report must have found it.
pub struct Det {
    pub mark: usize,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub position: Option<Position>,
}

#[derive(Debug, PartialEq)]
pub enum Target {
    /// The mark that the report is about
    Mark(usize),
    /// A pixel of the image where no source was measured
    Pixel(f64, f64),
}

/// A pixel of the report may differ from the one measured here by this much: both come from the same arithmetic and are printed
/// with three decimals.
const SAME_PIXEL: f64 = 0.01;
const SAME_SKY_ARCSEC: f64 = 0.05;

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn sky(v: &Value) -> Option<Position> {
    Some(Position { ra: number(&v["ra"])?, dec: number(&v["dec"])? })
}

fn short(s: &str, n: usize) -> String {
    let s = crate::model::clean(s);
    if s.chars().count() <= n { s } else { s.chars().take(n - 1).chain("…".chars()).collect() }
}

/// Reproduce the exact identify cutout from the plane being viewed. Its dN
/// ordinal, background and fitted centre can all differ from a full-frame fit.
pub(super) fn check_stamp(
    doc: &Value,
    file: &str,
    im: &crate::fits::Image,
    sha: &str,
    stamp: crate::identify::measure::Stamp,
) -> Result<(Option<Det>, Value), String> {
    let (x, y) = requested(doc)?;
    let position = im.at(x, y)?;
    let mut local = Vec::new();
    if doc["measurement"]["status"] == "single" {
        let scale = crate::identify::scale(im.sky(), x, y);
        let radius = doc["measurement"]["search_radius_pixels"].as_f64().unwrap_or(3.);
        if !(0.5..=50.).contains(&radius) {
            return Err("Invalid local measurement radius".into());
        }
        let m = stamp.measure(im, scale, radius, 1)?;
        let stated = &doc["measurement"]["window"];
        if !stated.is_null() && stated != &m.json["window"] {
            return Err("The reported measurement window differs from the requested cutout".into());
        }
        let s = m.source.ok_or("The reported source was not recovered in this window")?;
        let row = &m.json["source"];
        local.push(Det {
            mark: 0,
            name: row["name"].as_str().ok_or("Missing source name")?.into(),
            x: number(&row["x"]).ok_or("Missing source x")?,
            y: number(&row["y"]).ok_or("Missing source y")?,
            position: Some(s.position),
        });
    }
    let field = Field {
        sha256: sha,
        part: im.part,
        plane: im.plane,
        width: im.width,
        height: im.height,
        grid: None,
        detections: &local,
    };
    let (_, summary) = merge_at(doc, file, &field, Some(position))?;
    Ok((local.pop(), summary))
}

fn requested(doc: &Value) -> Result<(f64, f64), String> {
    let p = &doc["request"]["fits"];
    number(&p["x"]).zip(number(&p["y"])).ok_or_else(|| "Missing query position".into())
}

/// A window ordinal is never a full-frame identifier. Check the original
/// window first, then link it only to an unambiguous co-located detection.
/// Keep a verified position as a pin if this detector split or missed it.
pub(super) fn attach(
    doc: &Value,
    file: &str,
    f: &Field,
    im: &crate::fits::Image,
    pixels: &[f32],
) -> Result<(Target, Value), String> {
    let single = doc["measurement"]["status"] == "single";
    if !single {
        return merge_at(doc, file, f, None);
    }
    let (x, y) = check_target(doc, f)?;
    let stamp = crate::identify::measure::Stamp::from_pixels(im, x, y, pixels)?;
    let (local, mut summary) = check_stamp(doc, file, im, f.sha256, stamp)?;
    let d = local.ok_or("No verified point")?;
    let mut close = f.detections.iter().filter(|row| {
        let dist = (d.x - row.x).hypot(d.y - row.y);
        dist <= 0.1 && d.position.zip(row.position).is_some_and(|(a, b)| a.separation(&b) <= SAME_SKY_ARCSEC)
    });
    let target = match (close.next(), close.next()) {
        (Some(row), None) => Target::Mark(row.mark),
        _ => {
            summary["point_only"] = json!(true);
            Target::Pixel(x, y)
        }
    };
    Ok((target, summary))
}

fn check_target(doc: &Value, f: &Field) -> Result<(f64, f64), String> {
    if doc["schema"] != "astrocrab.report" || doc["command"] != "identify" {
        return Err("it is not the JSON report of `astrocrab identify`".into());
    }
    match doc["image"]["sha256"].as_str() {
        Some(s) if s == f.sha256 => {}
        Some(_) => return Err("it was made for another image: the SHA-256 of the file differs".into()),
        None => return Err("it has no checksum of its image, so it cannot be tied to this one".into()),
    }
    let p = doc["image"]["part"].as_u64().ok_or("missing or invalid FITS part")?;
    if p != f.part as u64 {
        return Err(format!("it is about part {p} of the file and this page shows part {}", f.part));
    }
    // Reports made before explicit plane selection always used the first plane.
    let plane = match doc["image"].get("plane") {
        None => 1,
        Some(p) => p.as_u64().ok_or("invalid FITS plane")?,
    };
    if plane != f.plane as u64 {
        return Err(format!("the report is for plane {plane} and this view shows plane {}", f.plane));
    }
    let (rx, ry) = (number(&doc["request"]["fits"]["x"]), number(&doc["request"]["fits"]["y"]));
    let (Some(rx), Some(ry)) = (rx, ry) else { return Err("it does not say which pixel was asked".into()) };
    if !(0.5..=f.width + 0.5).contains(&rx) || !(0.5..=f.height + 0.5).contains(&ry) {
        return Err(format!("its pixel {rx}, {ry} is outside this image"));
    }
    Ok((rx, ry))
}

pub(super) fn merge_at(doc: &Value, file: &str, f: &Field, exact: Option<Position>) -> Result<(Target, Value), String> {
    let (rx, ry) = check_target(doc, f)?;
    // The records are of the position that the services were asked about, and that is the one of the report's own question.
    if let Some(pixel) = exact
        && let Some(said) = sky(&doc["request"]["sky"])
        && pixel.separation(&said) > SAME_SKY_ARCSEC
    {
        return Err("the requested pixel is in a different place in the sky".into());
    }
    let asked = sky(&doc["query"]["position"]);
    if let (Some(a), Some(answered)) = (asked, sky(&doc["sky"]["outcome"]["position"]))
        && a.separation(&answered) > SAME_SKY_ARCSEC
    {
        return Err("the answers it holds are for another position than the one it says it asked about".into());
    }
    let target = match (doc["measurement"]["status"].as_str(), &doc["measurement"]["source"]) {
        (Some("single"), s) if s.is_object() => {
            let (name, x, y) = (s["name"].as_str().unwrap_or(""), number(&s["x"]), number(&s["y"]));
            let (Some(x), Some(y)) = (x, y) else { return Err("its measured source has no pixel position".into()) };
            let found = f.detections.iter().find(|d| {
                d.name == name
                    && (d.x - x).abs() <= SAME_PIXEL
                    && (d.y - y).abs() <= SAME_PIXEL
                    && match (d.position, sky(s)) {
                        (Some(a), Some(b)) => a.separation(&b) <= SAME_SKY_ARCSEC,
                        _ => true,
                    }
            });
            // What was asked is the source, or the pixel that the report was made for: nothing else.
            let consistent = |d: &Det| {
                let on_source = |p: Position| d.position.is_none_or(|q| q.separation(&p) <= SAME_SKY_ARCSEC);
                let on_pixel =
                    |p: Position| sky(&doc["request"]["sky"]).is_some_and(|q| q.separation(&p) <= SAME_SKY_ARCSEC);
                asked.is_none_or(|p| on_source(p) || on_pixel(p))
            };
            match found {
                Some(d) if !consistent(d) => {
                    return Err("it asked the services about another position than that of its source".into());
                }
                Some(d) => Target::Mark(d.mark),
                None => {
                    return Err(format!(
                        "its source {} at pixel {x:.3}, {y:.3} is not among the detections measured here: the report was made \
                         with other detection settings, or for another image",
                        short(name, 30)
                    ));
                }
            }
        }
        _ => {
            // Nothing was measured at the pixel: the report is about the pixel, so its position in the sky must be this one's.
            let position = exact.map(|p| (p, 0.)).or_else(|| {
                let grid = f.grid?;
                let (ra, dec) = grid.at(rx, ry);
                Some((Position { ra, dec }, grid.error_arcsec))
            });
            let (Some((actual, error)), Some(said)) = (position, sky(&doc["request"]["sky"])) else {
                return Err(
                    "it is about a pixel with no source and this page cannot check the position in the sky of a pixel"
                        .into(),
                );
            };
            let apart = actual.separation(&said);
            if apart > SAME_SKY_ARCSEC + error {
                return Err(format!(
                    "its pixel {rx}, {ry} is at a different place in the sky here: they are {apart:.2} arcseconds apart"
                ));
            }
            if asked.is_some_and(|p| p.separation(&said) > SAME_SKY_ARCSEC) {
                return Err("it asked the services about another position than that of its pixel".into());
            }
            Target::Pixel(rx, ry)
        }
    };
    let outcome = &doc["sky"]["outcome"];
    crate::sweep::validate_saved(outcome)?;
    let services: &[Value] =
        doc["analysis"]["services"].as_array().or_else(|| outcome["sources"].as_array()).map_or(&[], |v| v.as_slice());
    let title = |source: &str| {
        services
            .iter()
            .find(|s| s["source"] == source)
            .and_then(|s| s["title"].as_str())
            .map_or_else(|| source.to_string(), |t| short(t, 40))
    };
    let rows: Vec<Value> = outcome["matches"]
        .as_array()
        .map_or(&[][..], |v| v.as_slice())
        .iter()
        .map(|m| {
            let source = m["source"].as_str().unwrap_or("");
            let link = crate::report::links(None, std::slice::from_ref(m)).into_iter().next();
            json!({
                "src": short(source, 40), "title": title(source), "name": short(m["name"].as_str().unwrap_or(""), 80),
                "kind": m["kind"].as_str().map(|k| short(k, 24)), "class": m["class"].as_str().map(|k| short(k, 24)),
                "sep": number(&m["separation_arcsec"]), "sigma": number(&m["separation_sigma"]),
                "details": crate::report::values::details(m),
                "err": number(&m["error_arcsec"]), "compatible": m["compatible"].as_bool(), "ra": number(&m["position"]["ra"]), "dec": number(&m["position"]["dec"]),
                "link": link.map(|l| json!({"kind": l["kind"], "url": l["url"]})),
            })
        })
        .collect();
    let svc: Vec<Value> = services
        .iter()
        .map(|s| {
            json!({
                "src": short(s["source"].as_str().unwrap_or(""), 40), "title": short(s["title"].as_str().unwrap_or(""), 40),
                "class": s["class"].as_str().map(|c| short(c, 30)), "status": s["status"].as_str().map(|c| short(c, 30)),
                "reading": s["reading"].as_str().map(|c| short(c, 120)),
                "why": s["failure"]["explanation"].as_str().map(|c| short(c, 120)),
            })
        })
        .collect();
    Ok((
        target,
        json!({
            "file": file,
            "when": doc["sky"]["answer_date"].as_str().or(doc["generated_utc"].as_str()),
            "replayed": doc["sky"]["asked_now"] == false,
            "status": doc["sky"]["status"].as_str().map(|s| short(s, 30)),
            "pixel": {"x": rx, "y": ry},
            "basis":doc["query"]["basis"].as_str().map(|s| short(s,30)),
            "query_ra":asked.map(|p|p.ra),"query_dec":asked.map(|p|p.dec),
            "wcs_error_arcsec":number(&doc["query"]["wcs_error_arcsec"]),
            "error_arcsec":number(&doc["query"]["error_arcsec"]),
            "rows": rows, "svc": svc,
            "extended": extended(&outcome["sweep"]),
            "coverage": doc["analysis"]["coverage"],
            // Only service states. Never transfer an identity from a saved report.
            "galaxy_coverage": outcome["sources"].as_array().filter(|s| !s.is_empty())
                .map(|_| crate::host::evidence::Evidence::saved(outcome).summary()),
            "unanswered": outcome["essential_unanswered"].as_array().map(|a| a.iter().filter_map(|s| s.as_str()).map(|s| short(s, 30)).collect::<Vec<_>>()),
        }),
    ))
}

/// A sweep is a separate layer of positional candidates. Only data fields
/// are kept, never a service URL or a conclusion from a saved document.
fn extended(s: &Value) -> Option<Value> {
    if !s.is_object() {
        return None;
    }
    let text = |v: &Value| short(v.as_str().unwrap_or(""), 160);
    let records: Vec<_> = s["records"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            json!({"src":text(&r["source"]),"name":text(&r["name"]),"class":text(&r["class"]),
            "sep":number(&r["separation_arcsec"]),"ra":number(&r["position"]["ra"]),
            "dec":number(&r["position"]["dec"]),"compatible":r["compatible"].as_bool()})
        })
        .collect();
    let failures: Vec<_> = s["failures"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| json!({"service":text(&r["service"]),"reason":text(&r["reason"])}))
        .collect();
    let missing: Vec<_> = s["missing_parts"].as_array().into_iter().flatten().map(text).collect();
    Some(json!({"asked":s["asked"].as_u64(),"empty":s["empty"].as_u64(),"failed":s["failed"].as_u64(),
        "records":records,"failures":failures,"missing":missing}))
}
