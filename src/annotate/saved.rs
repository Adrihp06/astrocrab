//! Evidence attached to a saved file, separate from any services asked now.
//! Keep row identifiers, not a second copy of the input tables.
use crate::model::clean;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Origin {
    pub record: Option<u64>,
    pub service: Option<u64>,
    pub row: Option<u64>,
    pub reliable: Option<bool>,
}

impl Origin {
    pub fn attach(self, v: &mut Value) {
        if let Some(id) = self.record {
            v["field_origin"] = json!({"id":id,"service_id":self.service,"row":self.row});
        }
        if let Some(reliable) = self.reliable {
            v["reliable"] = json!(reliable);
        }
    }
}

#[derive(Default)]
pub(super) struct Saved {
    pub summary: Value,
    pub incomplete: bool,
    pub rows: Vec<Origin>,
    pub sha256: Option<String>,
}

impl Saved {
    pub fn read(&mut self, v: &Value, format: &str) {
        let c = &v["catalogue"];
        match format {
            "field JSON" | "field stars JSON" => {
                let services = &c["services"];
                self.incomplete = services.as_array().into_iter().flatten().any(gap);
                self.summary = json!({"field":v["field"],"complete":c["complete"],"mode":c["mode"],
                    "services":services,"selection":c["selection"],"generated_utc":v["generated_utc"]});
            }
            "annotate JSON" => {
                let s = &c["summary"];
                self.incomplete = c["complete"] == false || s["services"]["complete"] == false;
                self.summary = if s["saved"].is_object() {
                    s["saved"].clone()
                } else {
                    json!({"complete":c["complete"],"mode":s["mode"]})
                };
                if s["services"].is_object() {
                    self.summary["annotation_services"] = s["services"].clone();
                }
            }
            "region JSON" => {
                self.incomplete = v["failed"].as_array().is_some_and(|a| !a.is_empty());
                self.summary = json!({"position":v["position"],"radius_arcsec":v["radius_arcsec"],
                    "asked":v["asked"],"failed":v["failed"],"replaced":v["replaced"]});
            }
            _ => {}
        }
    }

    pub fn push(&mut self, v: &Value, format: &str) {
        let p = if matches!(format, "field JSON" | "field stars JSON") { v } else { &v["field_origin"] };
        self.rows.push(Origin {
            record: p["id"].as_u64(),
            service: p["service_id"].as_u64(),
            row: p["row"].as_u64(),
            reliable: v["reliable"].as_bool(),
        });
    }

    pub fn origin(&self, index: usize) -> Origin {
        self.rows.get(index).copied().unwrap_or_default()
    }

    pub fn notes(&self, notes: &mut Vec<String>) {
        if self.summary["selection"].is_object() {
            notes.push("This file is a selected reference sample. Other catalogue rows may be absent.".into());
        }
        if let Some(services) = self.summary["services"].as_array() {
            notes.push(format!(
                "Saved field with {} service or file entries. Coverage describes the original search. \
                 Several rows near one detection may describe the same object.",
                services.len()
            ));
            notes.extend(gap_notes(&self.summary));
        }
        if self.incomplete {
            notes.push("The saved catalogue is incomplete. Missing matches may reflect gaps in the input.".into());
        }
    }
}

fn gap(service: &Value) -> bool {
    matches!(service["status"].as_str(), Some("truncated" | "partial" | "failed"))
        || matches!(service["coverage"].as_str(), Some("partial" | "outside"))
}

pub(super) fn gap_notes(saved: &Value) -> impl Iterator<Item = String> {
    saved["services"].as_array().into_iter().flatten().filter(|s| gap(s)).map(|s| {
        let text = |key: &str| clean(s[key].as_str().unwrap_or("unknown"));
        format!("Saved {} response {} with {} cone coverage.", text("source"), text("status"), text("coverage"))
    })
}
