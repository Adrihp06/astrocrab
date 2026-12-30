//! Immutable reviews in the working directory. Re-scanning never follows
//! paths from a saved review or uses a review to alter the scientific result.
use super::{Survey, analysis::hash, number};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

pub(super) const CLASSES: [&str; 7] =
    ["Pending", "Follow up", "Known source", "Variable", "Mover", "Artefact", "Dismissed"];
pub(super) const NOTE_LIMIT: usize = 4096;
const MAX_RECORD: u64 = 1 << 20;
const FORMAT: &str = "astrocrab.view.review";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    pub class: usize,
    pub note: String,
}

impl Decision {
    pub fn label(&self) -> &'static str {
        CLASSES[self.class]
    }
}

#[derive(Default)]
pub(super) struct Ledger {
    pub saved: HashMap<usize, Decision>,
    pub drafts: HashMap<usize, Decision>,
    pub conflicts: HashSet<usize>,
    pub ignored: usize,
    generation: usize,
}

fn prefix(survey: &Survey) -> String {
    format!("astrocrab-{}-", &survey.key[..16])
}

fn identity(survey: &Survey, index: usize) -> Value {
    let row = &survey.rows()[index];
    json!({
        "scan_sha256": survey.key, "object": row["id"],
        "ra_deg":row["ra"].to_string(),"dec_deg":row["dec"].to_string(),
        "state":row["state"],"catalogue":row["catalogue"],
        "part":survey.slice.part,"plane":survey.slice.plane,
        "files_sha256":survey.files.iter().map(|f|&f.hash).collect::<Vec<_>>(),
        "catalogue_sha256":survey.catalogue.as_ref().map(|f|&f.hash),
    })
}

pub(super) fn record(survey: &Survey, index: usize, decision: &Decision, evidence: Value) -> Result<Vec<u8>, String> {
    let mut doc = json!({
        "schema":FORMAT, "version":1,"astrocrab":env!("CARGO_PKG_VERSION"),"utc":Utc::now(),
        "target":identity(survey,index),"decision":decision, "classification":decision.label(),
        "evidence":evidence,
    });
    doc["sha256"] = json!(hash(&doc));
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err("Review exceeds 1 MiB".into());
    }
    Ok(bytes)
}

fn parse(survey: &Survey, bytes: &[u8]) -> Option<(usize, Decision)> {
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    let checksum = doc.as_object_mut()?.remove("sha256")?;
    let index = number(&doc["target"]["object"]).checked_sub(1)?;
    let decision: Decision = serde_json::from_value(doc["decision"].clone()).ok()?;
    (doc["schema"] == FORMAT
        && doc["version"] == 1
        && index < survey.rows().len()
        && doc["target"] == identity(survey, index)
        && decision.class < CLASSES.len()
        && decision.label() == doc["classification"]
        && decision.note.chars().count() <= NOTE_LIMIT
        && DateTime::parse_from_rfc3339(doc["utc"].as_str()?).is_ok()
        && checksum == hash(&doc))
    .then_some((index, decision))
}

impl Ledger {
    pub fn read(survey: &Survey, folder: &Path) -> Self {
        let mut ledger = Self::default();
        let prefix = prefix(survey);
        let Ok(entries) = folder.read_dir() else {
            ledger.ignored += 1;
            return ledger;
        };
        let mut matching = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(serial) = name
                .to_str()
                .and_then(|n| n.strip_prefix(&prefix))
                .and_then(|n| n.strip_suffix(".review.json"))
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n > 0 && *n <= 99999999)
                && name.to_string_lossy() == format!("{prefix}{serial:08}.review.json")
            {
                matching.push((serial, entry.path()));
            }
        }
        matching.sort();
        for (serial, path) in matching {
            ledger.generation = serial;
            let load = || {
                if !path.symlink_metadata().ok()?.is_file() {
                    return None;
                }
                let mut bytes = Vec::new();
                File::open(&path).ok()?.take(MAX_RECORD + 1).read_to_end(&mut bytes).ok()?;
                if bytes.len() as u64 > MAX_RECORD {
                    return None;
                }
                parse(survey, &bytes)
            };
            if let Some((index, decision)) = load() {
                ledger.saved.insert(index, decision);
            } else {
                ledger.ignored += 1;
            }
        }
        ledger
    }

    pub fn decision(&self, index: usize) -> Decision {
        self.drafts.get(&index).or_else(|| self.saved.get(&index)).cloned().unwrap_or_default()
    }

    /// Reapply edits to a fresh read of the same scan. Keep both versions
    /// available if another window revised an object we are editing.
    pub fn restore_drafts(&mut self, old: &Self, previous: &Survey, survey: &Survey) -> Result<(), String> {
        if old.drafts.is_empty() {
            return Ok(());
        }
        if previous.key != survey.key
            || old.drafts.keys().any(|&i| i >= survey.rows().len() || identity(previous, i) != identity(survey, i))
        {
            return Err("Different scan. Go back and save or undo your drafts first.".into());
        }
        for (&i, edit) in &old.drafts {
            if self.saved.get(&i) == Some(edit) {
                continue;
            }
            if old.conflicts.contains(&i) || self.saved.get(&i) != old.saved.get(&i) {
                self.conflicts.insert(i);
            }
            self.drafts.insert(i, edit.clone());
        }
        Ok(())
    }

    pub fn save(&mut self, survey: &Survey, index: usize, bytes: &[u8], folder: &Path) -> Result<String, String> {
        let (id, decision) = parse(survey, bytes).ok_or("Invalid review")?;
        if id != index || decision != self.decision(index) {
            return Err("Review changed. Save it again.".into());
        }
        for _ in 0..64 {
            let serial = self.generation + 1;
            if serial > 99999999 {
                return Err("Too many reviews".into());
            }
            let name = format!("{}{serial:08}.review.json", prefix(survey));
            match write_new(&folder.join(&name), bytes) {
                Ok(()) => {
                    self.generation = serial;
                    self.saved.insert(index, decision);
                    self.drafts.remove(&index);
                    self.conflicts.remove(&index);
                    return Ok(name);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    self.drafts.insert(index, decision.clone());
                    let mut latest = Self::read(survey, folder);
                    if latest.generation < serial {
                        return Err("Cannot refresh the review folder. Check access and save again.".into());
                    }
                    let changed = latest.saved.get(&index) != self.saved.get(&index)
                        && latest.saved.get(&index) != Some(&decision);
                    latest.restore_drafts(self, survey, survey)?;
                    *self = latest;
                    if changed {
                        return Err("Another window saved this object. Review both decisions before saving.".into());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Review folder is busy. Save again.".into())
    }
}

/// A hard link publishes a fully written file without replacing anything.
/// Staging in the same folder also keeps interrupted writes out of the scan.
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, bytes, |temp| fs::hard_link(temp, path))
}

fn stage(path: &Path, bytes: &[u8], publish: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if path.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let (temp, mut file) = loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_file_name(format!(".astrocrab-{}-{id}.part", std::process::id()));
        match File::create_new(&temp) {
            Ok(f) => break (temp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| {
        publish(&temp).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                e
            } else {
                io::Error::new(
                    e.kind(),
                    format!("Start Astrocrab in a writable local folder with hard link support. {e}"),
                )
            }
        })
    });
    let _ = fs::remove_file(temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_write_fails_closed_without_links_or_when_another_window_wins() {
        let folder = std::env::temp_dir().join(format!("astrocrab-stage-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("review.json");
        let error = stage(&path, b"complete", |temp| {
            assert_eq!(fs::read(temp).unwrap(), b"complete");
            assert!(!path.exists());
            Err(io::ErrorKind::Unsupported.into())
        })
        .unwrap_err();
        assert!(error.to_string().contains("local folder"));
        assert_eq!(folder.read_dir().unwrap().count(), 0);
        let error = stage(&path, b"other", |temp| {
            write_new(&path, b"first").unwrap();
            fs::hard_link(temp, &path)
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(folder.read_dir().unwrap().count(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"first");
        fs::remove_dir_all(&folder).unwrap();
    }
}
