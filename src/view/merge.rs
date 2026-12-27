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

pub fn merge(doc: &Value, file: &str, f: &Field) -> Result<(Target, Value), String> {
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
    // The records are of the position that the services were asked about, and that is the one of the report's own question.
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
            let (Some(grid), Some(said)) = (f.grid, sky(&doc["request"]["sky"])) else {
                return Err(
                    "it is about a pixel with no source and this page cannot check the position in the sky of a pixel"
                        .into(),
                );
            };
            let (ra, dec) = grid.at(rx, ry);
            let apart = Position { ra, dec }.separation(&said);
            if apart > SAME_SKY_ARCSEC + grid.error_arcsec {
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
            "rows": rows, "svc": svc,
            "coverage": doc["analysis"]["coverage"],
            "unanswered": outcome["essential_unanswered"].as_array().map(|a| a.iter().filter_map(|s| s.as_str()).map(|s| short(s, 30)).collect::<Vec<_>>()),
        }),
    ))
}
