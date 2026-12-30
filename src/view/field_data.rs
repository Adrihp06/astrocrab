//! Shared binding for the two viewers. Keep field detections separate from
//! individual catalogue entries, including rows that have no image counterpart.
use super::{Options, clean, fits};
use serde_json::{Value, json};
use std::io::Read;

pub(super) fn read(o: &mut Options) -> Result<Option<Value>, String> {
    let Some(path) = &o.field_report else { return Ok(None) };
    let err = |e| format!("--field-report: {}: {e}", path.display());
    let f = std::fs::File::open(path).map_err(err)?;
    let meta = f.metadata().map_err(err)?;
    const LIMIT: u64 = 128 << 20;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("--field-report expects a local JSON file up to 128 MiB".into());
    }
    let mut bytes = vec![];
    f.take(LIMIT + 1).read_to_end(&mut bytes).map_err(err)?;
    let r: Value = serde_json::from_slice(&bytes).map_err(|e| format!("--field-report: {e}"))?;
    if r["schema"] != "astrocrab.field" || r["version"] != 1 || !r["image"].is_object() {
        return Err("--field-report expects a field report for an image".into());
    }
    let s = &r["settings"];
    let sigma = crate::annotate::sigmas(&s["threshold"].to_string())?;
    let size =
        s["min_size"].as_u64().filter(|n| (1..=u64::from(u32::MAX)).contains(n)).ok_or("Invalid field min_size")?;
    o.threshold = Some(sigma.to_string());
    o.min_size = Some(size.to_string());
    o.wcs_error = Some(crate::annotate::error(&s["wcs_error_arcsec"].to_string())?.to_string());
    Ok(Some(r))
}

pub(super) fn join(r: Value, im: &fits::Image, digest: &str, marks: &mut Vec<Value>) -> Result<Value, String> {
    let r = crate::field::validate(r, im, digest, marks)?;
    for (m, d) in marks.iter_mut().zip(r["detections"].as_array().unwrap()) {
        m["field_id"] = d["id"].clone();
        m["field_status"] = d["status"].clone();
        m["field_count"] = d["source_count"].clone();
        match d["status"].as_str() {
            Some("ambiguous") => m["mark"]["shape"] = json!("diamond"),
            Some("unmatched") => m["mark"]["shape"] = json!("square"),
            _ => {}
        }
    }
    for o in r["catalogue"]["objects"].as_array().into_iter().flatten() {
        if o["in_frame"] != true || !o["detection_ids"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let name = clean(o["name"].as_str().unwrap_or("?"));
        marks.push(json!({
            "class":"catalogue","id":marks.len()+1,"name":name,"label":name,
            "field_record":o["id"],"kind":o["kind"],"catalogue_sources":o["sources"],
            "position":{"x":o["x"],"y":o["y"],"ra":o["match_ra"],"dec":o["match_dec"],"basis":"catalogue"},
            "mark":{"shape":"circle","a":4,"b":4,"angle":null}
        }));
    }
    Ok(r)
}

pub(super) fn attach(data: &mut Value, r: Value) {
    let cat = &r["catalogue"];
    let failed: Vec<_> = cat["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| matches!(s["status"].as_str(), Some("failed" | "partial" | "truncated")))
        .map(|s| json!({"source":s["source"],"why":s["reason"]}))
        .collect();
    data["catalogue"] = json!({"mode":"field","objects":r["counts"]["records"],
        "asked":r["counts"]["services"],"failed":failed,"complete":cat["complete"],
        "at":r["generated_utc"],"radius_arcsec":r["field"]["radius_arcsec"],
        "match_radius_arcsec":r["settings"]["match_radius_arcsec"],
        "threshold_sigma":r["settings"]["threshold"]});
    data["field"] = r;
}
