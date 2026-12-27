//! Separate saved catalogue evidence from evidence in the present images.
use super::{Field, Target};
use crate::compare::assoc;
use crate::geo::Position;
use crate::observations::field_pos;
use crate::unknown;
use chrono::DateTime;
use serde_json::{Value, json};
use std::io::BufRead;
use std::path::Path;

pub(super) fn saved(path: &Path, field: &Field) -> Result<Vec<Target>, String> {
    let reader = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let mut result = Vec::new();
    let mut date = None;
    let mut total = 0;
    let mut summary = false;
    let mut row_count = 0_u64;
    let mut names = std::collections::HashSet::new();
    for (n, line) in reader.lines().enumerate() {
        let v: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?)
            .map_err(|e| format!("{} line {}: {e}", path.display(), n + 1))?;
        if v["schema"] != unknown::SCHEMA || v["version"] != unknown::VERSION || summary {
            return Err(format!("invalid unknown record on line {}", n + 1));
        }
        match v["type"].as_str() {
            Some("header") if n == 0 => {
                date = Some(
                    DateTime::parse_from_rfc3339(v["date"].as_str().ok_or("missing date")?)
                        .map_err(|e| format!("lookup date: {e}"))?
                        .to_utc(),
                );
                total = v["detections"].as_u64().ok_or("missing detection count")?;
            }
            Some("detection") if date.is_some() => {
                row_count += 1;
                if !names.insert(v["row"].as_u64().ok_or("missing detection row")?) {
                    return Err("duplicate detection row in unknown file".into());
                }
                let group = v["group"].as_str().ok_or("missing group")?;
                if matches!(group, "explained" | "only_listed") {
                    continue;
                }
                if !matches!(group, "could_not_be_known" | "nobody_has_it" | "doubtful") {
                    return Err("unrecognised unknown group".into());
                }
                let pos = field_pos(&v)?;
                let linked = field.input.frames.iter().find(|f| {
                    let Some(t) = &f.time else { return false };
                    if !date.is_some_and(|d| (t.utc - d).num_milliseconds().unsigned_abs() <= 1000) {
                        return false;
                    }
                    let (Some(x), Some(y)) = (v["x"].as_f64(), v["y"].as_f64()) else { return false };
                    f.image.at(x, y).is_ok_and(|p| p.separation(&pos) < 0.25 * f.scale)
                        && field.near(f.index, pos, 0.75 * f.scale).len() == 1
                });
                let a = &v["outcome"];
                let reports = a["sources"].as_array();
                let all_answered = linked.is_some()
                    && group == "nobody_has_it"
                    && v["verdict"] == "not_found"
                    && a["verdict"] == "not_found"
                    && a["complete"] == true
                    && a["pending"] == json!([])
                    && a["essential_unanswered"] == json!([])
                    && v["unheard"] == json!([])
                    && a["warning"].is_null()
                    && a["filter"] == json!([])
                    && a["matches"] == json!([])
                    && field_pos(&a["position"]).is_ok_and(|p| p.separation(&pos) < 0.001)
                    && a["date"].as_str().and_then(|d| DateTime::parse_from_rfc3339(d).ok()).map(|d| d.to_utc())
                        == date
                    && reports.is_some_and(|r| {
                        !r.is_empty()
                            && r.iter().all(|s| s["status"] == "empty" && s["coverage_known"] == true)
                            && r.iter().any(|s| s["essential"].is_string())
                    });
                let status = if linked.is_none() {
                    "unverified_lookup_position_or_time"
                } else if group == "doubtful" {
                    "ambiguous_catalogues"
                } else if all_answered {
                    "no_entry_in_saved_answers"
                } else {
                    "incomplete_catalogues"
                };
                let sources = reports.map(|rows| {
                    rows.iter()
                        .map(|s| {
                            json!({
                                "source":s["source"],"status":s["status"],"coverage_known":s["coverage_known"],
                                "essential":s["essential"]
                            })
                        })
                        .collect::<Vec<_>>()
                });
                let lookup = json!({"name":v["name"],"row":v["row"],"group":group,"status":status,
                    "frame":linked.map(|f|f.index+1),"position_time_check_only":true,"date":date,
                    "unheard":v["unheard"],"essential_unanswered":a["essential_unanswered"],"sources":sources});
                result.push(Target { pos, saved: Some(lookup), seed: None });
            }
            Some("summary") if date.is_some() => {
                if v["detections"] != row_count || row_count != total {
                    return Err("inconsistent detection counts in unknown file".into());
                }
                summary = true
            }
            _ => return Err(format!("expected unknown header, detections and summary, line {}", n + 1)),
        }
    }
    if !summary {
        return Err("incomplete unknown file. Its last line must be the summary".into());
    }
    Ok(result)
}

pub(super) struct Local {
    pub c: assoc::Catalogue,
    max_extent: f64,
    epochs: Vec<f64>,
}

impl Local {
    pub fn new(mut c: assoc::Catalogue, field: &Field) -> Self {
        let epochs: Vec<_> = field
            .input
            .dated()
            .into_iter()
            .filter_map(|i| crate::observations::epoch(&field.input.frames[i].image.header))
            .collect();
        if let Some(stats) = crate::annotate::at_epoch(&mut c.objects, epochs.first().copied())
            && stats["year"].is_null()
        {
            c.notes.push("No reliable epoch for catalogue motion".into())
        }
        let span = epochs.last().zip(epochs.first()).map_or(0., |(b, a)| (b - a).abs());
        let drift =
            c.objects.iter().filter_map(|o| o.motion.map(|m| m.pmra.hypot(m.pmdec) * span / 1000.)).fold(0., f64::max);
        c.objects.sort_by(|a, b| a.pos.dec.total_cmp(&b.pos.dec));
        let max_extent = c.objects.iter().filter_map(|o| o.diameter_arcmin).fold(0., f64::max) * 30.;
        Self { c, max_extent: max_extent + drift, epochs }
    }

    pub fn at(&self, p: Position, r: f64, lookup: Option<&Value>) -> (&'static str, Vec<Value>) {
        let dec_range = (r + self.max_extent) / 3600. + 1e-10;
        let objects = &self.c.objects;
        let lo = objects.partition_point(|o| o.pos.dec < p.dec - dec_range);
        let hi = objects.partition_point(|o| o.pos.dec <= p.dec + dec_range);
        let mut found: Vec<_> = objects[lo..hi]
            .iter()
            .filter_map(|o| {
                let best = o.motion.and_then(|m| {
                    self.epochs
                        .iter()
                        .map(|&y| (m.at(y), y))
                        .min_by(|a, b| a.0.separation(&p).total_cmp(&b.0.separation(&p)))
                });
                let at = best.map_or(o.pos, |q| q.0);
                let sep = at.separation(&p);
                let inside = o.diameter_arcmin.is_some_and(|d| sep <= d * 30.);
                (sep <= r || inside).then(|| {
                    let mut row = assoc::json_found(&assoc::Found { cat: o, separation: sep, inside_extent: inside });
                    if let Some((at, y)) = best {
                        row["ra"] = json!(at.ra);
                        row["dec"] = json!(at.dec);
                        row["julian_epoch"] = json!(y);
                    }
                    (sep, row)
                })
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let status = if found.len() > 1 {
            "ambiguous_catalogues"
        } else if !found.is_empty() {
            "near_catalogue_entry"
        } else if !self.c.notes.is_empty() {
            "incomplete_catalogues"
        } else if let Some(s) = lookup {
            match s["status"].as_str() {
                Some("no_entry_in_saved_answers") => "no_entry_in_saved_answers",
                Some("ambiguous_catalogues") => "ambiguous_catalogues",
                Some("unverified_lookup_position_or_time") => "unverified_lookup_position_or_time",
                _ => "incomplete_catalogues",
            }
        } else if self.c.asked() {
            "no_entry_in_local_files"
        } else {
            "not_asked"
        };
        (status, found.into_iter().map(|(_, v)| v).collect())
    }
}
