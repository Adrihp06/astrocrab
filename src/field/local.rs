//! Saved data is never permission to contact a service. Reproject original
//! positions, and keep the query that actually supplied each row.
use super::{
    Cone,
    catalogue::{Catalogue, Input, Record, Service, Status},
};
use crate::{
    annotate::catalogue::{Columns, from_annotate, from_region},
    geo::Position,
    model::clean,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

pub(super) fn sha256(bytes: &[u8]) -> String {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn append(c: &mut Catalogue, path: &Path, field: Cone, epoch: Option<f64>) -> Result<(), String> {
    let place = |msg: String| format!("{}: {msg}", path.display());
    let mut bytes = vec![];
    const MAX: u64 = 400 << 20;
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| place(e.to_string()))?;
    if bytes.len() as u64 > MAX {
        return Err(place("catalogue exceeds 400 MiB".into()));
    }
    let mut input = Input {
        file: clean(&path.file_name().unwrap_or_default().to_string_lossy()),
        format: "CSV".into(),
        sha256: sha256(&bytes),
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| place("expected UTF-8".into()))?.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('{') {
        let v: Value = serde_json::from_str(text).map_err(|e| place(e.to_string()))?;
        match v["schema"].as_str() {
            Some("astrocrab.field" | "astrocrab.field.catalogue") if v["version"] == 1 => {
                input.format = "field JSON".into();
                replay(c, &input, &v["catalogue"]).map_err(place)
            }
            Some("astrocrab.annotate") if v["version"] == 1 => {
                input.format = "annotate JSON".into();
                legacy(c, &input, &v, true).map_err(place)
            }
            None if v["radius_arcsec"].is_number() && v["objects"].is_array() => {
                input.format = "region JSON".into();
                legacy(c, &input, &v, false).map_err(place)
            }
            _ => Err(place("expected field, annotate or region JSON of a supported version".into())),
        }
    } else {
        csv(c, &input, text, field, epoch).map_err(place)
    }
}

fn csv(c: &mut Catalogue, input: &Input, text: &str, field: Cone, epoch: Option<f64>) -> Result<(), String> {
    // A clipped CSV ordinarily carries no coverage. Only a declared
    // original query, never the bounds of the rows, supplies a cone.
    let mut declared = None;
    for line in text.lines().take_while(|line| line.starts_with('#') || line.trim().is_empty()) {
        if let Some(spec) = line.strip_prefix("# astrocrab-cone ") {
            let bad = "Expected one '# astrocrab-cone RA DEC RADIUS_ARCSEC' before the CSV header";
            let v: Vec<_> = spec.split_whitespace().collect();
            if v.len() != 3 || declared.is_some() {
                return Err(bad.into());
            }
            declared = Some(
                Cone {
                    ra: v[0].parse().map_err(|_| bad)?,
                    dec: v[1].parse().map_err(|_| bad)?,
                    radius_arcsec: v[2].parse().map_err(|_| bad)?,
                }
                .validate()?,
            );
        }
    }
    let mut reader = csv::ReaderBuilder::new().comment(Some(b'#')).flexible(true).from_reader(text.as_bytes());
    let header = reader.headers().map_err(|e| e.to_string())?;
    let head: Vec<_> = header.iter().map(|s| s.trim().to_lowercase()).collect();
    let cols = Columns::of(&head)?;
    let names: Vec<_> = header.iter().map(|h| json!({"name":h,"unit":null,"ucd":null})).collect();
    let source_col = head.iter().position(|v| v == "source" || v == "sources");
    let title_col = head.iter().position(|v| v == "title" || v == "source_title");
    let mut streams = BTreeMap::new();
    let first = c.services.len();
    let mut service = |c: &mut Catalogue, row: Option<&csv::StringRecord>| {
        let get = |i: Option<usize>| row.and_then(|r| r.get(i?)).map(clean).filter(|v| !v.is_empty());
        let code = get(source_col).unwrap_or_else(|| format!("file {}", input.file));
        *streams.entry(code.clone()).or_insert_with(|| {
            let title = get(title_col).unwrap_or_else(|| code.clone());
            let mut s = Service::new(code, title, Some(declared.unwrap_or(field)));
            s.columns = names.clone();
            s.inputs.push(input.clone());
            s.clipped = declared.is_none();
            s.limitations.push(
                if declared.is_some() {
                    "User-declared CSV query cone. Survey depth and completeness unknown."
                } else {
                    "Local rows selected within this cone. Original search area and completeness unknown."
                }
                .into(),
            );
            c.add_service(s)
        })
    };
    for (n, result) in reader.records().enumerate() {
        let row = result.map_err(|e| e.to_string())?;
        let i = service(c, Some(&row));
        c.services[i].received += 1;
        let cat = match cols.object(|j| row.get(j), n + 1) {
            Ok(cat) => cat,
            Err(e) => {
                c.reject(i, n + 1, &e);
                continue;
            }
        };
        // Include both catalogue and propagated positions at the boundary.
        // This only limits the supplied CSV, never a reused service cone.
        let moved = cat.motion.zip(epoch).map(|(m, t)| m.at(t));
        let cone = declared.unwrap_or(field);
        if !cone.contains(cat.pos, 0.) && !moved.is_some_and(|p| cone.contains(p, 0.)) {
            if declared.is_some() {
                return Err(format!("Row {} lies outside the declared catalogue cone", n + 1));
            }
            c.services[i].outside += 1;
            continue;
        }
        let record = Record::new(cat, n + 1, row.iter().map(str::to_string).collect());
        c.add_record(i, record);
    }
    if c.services.len() == first {
        service(c, None);
    }
    Ok(())
}

pub(super) fn replay(c: &mut Catalogue, input: &Input, cat: &Value) -> Result<(), String> {
    let list = cat["services"].as_array().ok_or("missing field services")?;
    let records = cat["objects"].as_array().ok_or("missing field objects")?;
    let start = c.services.len();
    let mut expected = vec![];
    for (n, v) in list.iter().enumerate() {
        let mut service: Service =
            serde_json::from_value(v.clone()).map_err(|e| format!("invalid saved service: {e}"))?;
        if service.id != n + 1 || clean(&service.source).is_empty() || service.records > 0 && !service.answered() {
            return Err("invalid field service identity or status".into());
        }
        // A service may have supplied more rows than we kept (filters,
        // truncation or a star sample), but never fewer. Validate this
        // before add_service resets the record count for replay.
        let accounted = service.records.checked_add(service.rejected).and_then(|n| n.checked_add(service.outside));
        if accounted.is_none_or(|n| n > service.received)
            || (service.status == Status::Empty && service.received > 0)
            || (matches!(service.status, Status::Ok | Status::Empty)
                && (service.rejected > 0 || service.row_limit.is_some_and(|limit| service.received > limit)))
            || service.error_floor_arcsec.is_some_and(|e| e < 0.)
        {
            return Err(format!("invalid counts, status or positional uncertainty for field service {}", service.id));
        }
        service.query.map(Cone::validate).transpose()?;
        service.inputs.push(input.clone());
        service.source = clean(&service.source);
        service.title = clean(&service.title);
        service.reason = service.reason.as_deref().map(clean);
        if !cat["selection"].is_null() {
            service.clipped = true;
            service.limitations.push("Selected reference sample. Other records were not supplied.".into());
        }
        expected.push(service.records);
        c.add_service(service);
    }
    for (n, v) in records.iter().enumerate() {
        let id = v["service_id"].as_u64().ok_or("missing service_id")? as usize;
        if !(1..=list.len()).contains(&id) || v["id"].as_u64() != Some(n as u64 + 1) {
            return Err("invalid field record or service_id".into());
        }
        let i = start + id - 1;
        if v["source"] != c.services[i].source {
            return Err(format!("record {} refers to another source", n + 1));
        }
        let cat = from_annotate(v)?;
        let data = serde_json::from_value(v["data"].clone()).map_err(|e| format!("invalid record data: {e}"))?;
        let mut r = Record::new(cat, v["row"].as_u64().ok_or("missing row")? as usize, data);
        r.reliable = v["reliable"].as_bool();
        r.date = v["date"].as_str().map(clean);
        r.selected_from = v["selected_from"].as_u64().map(|i| i as usize);
        r.flags = v["flags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| {
                matches!(*s, "declared_star" | "classified_star" | "gaia_position_only" | "local_position_only")
            })
            .map(String::from)
            .collect();
        c.add_record(i, r);
    }
    if c.services[start..].iter().map(|s| s.records).ne(expected) {
        return Err("field record counts disagree with saved services".into());
    }
    for bad in cat["rejected"].as_array().into_iter().flatten().take(100usize.saturating_sub(c.rejected.len())) {
        if let Some(id) = bad["service_id"].as_u64().filter(|i| *i > 0 && *i <= list.len() as u64) {
            c.rejected.push(json!({"service_id":start+id as usize,"row":bad["row"],"reason":bad["reason"]}));
        }
    }
    Ok(())
}

fn legacy(c: &mut Catalogue, input: &Input, v: &Value, annotate: bool) -> Result<(), String> {
    let (objects, services, query) = if annotate {
        let s = &v["catalogue"]["summary"]["services"];
        let q = &s["query"];
        let cone = if q.is_null() {
            None
        } else {
            Some(serde_json::from_value::<Cone>(q.clone()).map_err(|e| e.to_string())?.validate()?)
        };
        (&v["catalogue"]["objects"], s, cone)
    } else {
        let centre = &v["position"];
        let q = if centre.is_null() {
            None
        } else {
            let pos = Position::new(
                centre["ra"].as_f64().ok_or("missing region RA")?,
                centre["dec"].as_f64().ok_or("missing region Dec")?,
            )?;
            Some(Cone::new(pos, v["radius_arcsec"].as_f64().ok_or("missing radius")?).validate()?)
        };
        (&v["objects"], v, q)
    };
    let objects = objects.as_array().ok_or("missing catalogue objects")?;
    let mut ids = BTreeMap::new();
    let first = c.services.len();
    let mut service = |c: &mut Catalogue, source: &str| {
        let code = clean(source);
        *ids.entry(code.clone()).or_insert_with(|| {
            let mut s = Service::new(code.clone(), code, query);
            s.inputs.push(input.clone());
            s.clipped = annotate;
            s.summary_only = true;
            s.limitations
                .push("This report may already combine catalogues. Only the saved records can be recovered.".into());
            if annotate {
                s.limitations.push("The annotation saved only rows in the annotated area.".into());
            }
            c.add_service(s)
        })
    };
    for code in services["asked"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        service(c, code);
    }
    let replaced = if annotate { &services["replaced_by_backup"] } else { &services["replaced"] };
    let replacements: Vec<_> = if let Some(map) = replaced.as_object() {
        map.iter().filter_map(|(old, new)| Some((old.as_str(), new.as_str()?))).collect()
    } else {
        replaced
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair[0].as_str()?, pair[1].as_str()?)))
            .collect()
    };
    for (old, new) in replacements {
        let index = service(c, old);
        c.services[index].status = Status::Failed;
        c.services[index].reason = Some(format!("Replaced by {}", clean(new)));
        let replacement = service(c, new);
        c.services[replacement].backup_of = Some(clean(old));
    }
    for f in services["failed"].as_array().into_iter().flatten() {
        let code = f["source"].as_str().or(f[0].as_str()).ok_or("invalid service failure")?;
        let reason = f["why"].as_str().or(f[1].as_str()).map(clean).unwrap_or_else(|| "service did not answer".into());
        let index = service(c, code);
        let s = &mut c.services[index];
        s.status = if reason.to_lowercase().contains("truncat") { Status::Truncated } else { Status::Failed };
        s.reason = Some(reason);
    }
    let fallback = format!("file {}", input.file);
    for (n, o) in objects.iter().enumerate() {
        let sources = o["sources"].as_array().map(Vec::as_slice).unwrap_or_default();
        for other in sources.iter().skip(1).filter_map(Value::as_str) {
            service(c, other);
        }
        let source = sources.first().and_then(Value::as_str).unwrap_or(&fallback);
        let index = service(c, source);
        c.services[index].received += 1;
        match if annotate { from_annotate(o) } else { from_region(o) } {
            Ok(mut cat) => {
                if let Some(m) = cat.motion {
                    cat.pos = m.reference;
                }
                let mut r = Record::new(cat, n + 1, vec![]);
                r.reliable = o["reliable"].as_bool();
                r.date = o["date"].as_str().map(clean);
                if c.services[index].status == Status::Failed {
                    c.services[index].status = Status::Partial;
                }
                c.add_record(index, r);
            }
            Err(e) => c.reject(index, n + 1, &e),
        }
    }
    let incomplete = annotate && (v["catalogue"]["complete"] == false || services["complete"] == false);
    if incomplete && !c.services[first..].iter().any(Service::gap) {
        let s = service(c, &fallback);
        c.services[s].status = Status::Partial;
        c.services[s].reason = Some("The saved annotation states that it was incomplete.".into());
    }
    Ok(())
}
