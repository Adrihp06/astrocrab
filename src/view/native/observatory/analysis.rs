//! All identifiers are scoped to a verified scan. The CLI numbers readable
//! exposures from one, omitting skipped files. Never use that as a folder index.
use super::{basename, list, task::Control};
use crate::{fits, geo::Position, identify, model, observations};
use aws_lc_rs::digest;
use serde_json::{Value, json};
use std::io::{Read, Seek};
use std::path::Path;

pub(super) const MAX_PIXELS: usize = 32_000_000;

#[derive(Clone, Debug)]
pub(super) struct Input {
    pub path: String,
    pub hash: String,
}

impl Input {
    pub fn read(path: String) -> Result<Self, String> {
        if !Path::new(&path).is_file() {
            return Err(format!("Choose a local file. {} is unavailable.", model::clean(&path)));
        }
        let hash = identify::sha256(&path)?;
        // A later file or a dropped reference can be an external gzip
        // stream even when the first exposure was an ordinary FITS.
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        if expanded(&mut file, 128 << 20).map_err(|e| format!("{} · {e}", basename(&path)))? {
            return Err(format!(
                "{} exceeds 128 MiB after gzip expansion. Decompress the input first.",
                basename(&path)
            ));
        }
        Ok(Self { path, hash })
    }

    pub fn check(&self) -> Result<(), String> {
        if !Path::new(&self.path).is_file() || identify::sha256(&self.path)? != self.hash {
            return Err(format!("{} changed. Reopen the data and scan again.", basename(&self.path)));
        }
        Ok(())
    }

    pub fn describe(&self) -> Value {
        json!({"file":basename(&self.path),"sha256":self.hash})
    }
}

fn expanded(file: &mut (impl Read + Seek), limit: u64) -> std::io::Result<bool> {
    let mut magic = [0; 2];
    if file.read(&mut magic)? != 2 || magic != [0x1f, 0x8b] {
        return Ok(false);
    }
    file.rewind()?;
    let mut decoded = flate2::read::MultiGzDecoder::new(file).take(limit + 1);
    Ok(std::io::copy(&mut decoded, &mut std::io::sink())? > limit)
}

fn table(path: String) -> Result<Option<Input>, String> {
    if path.is_empty() { Ok(None) } else { Input::read(path).map(Some) }
}

pub(super) fn check_size(path: &str, part: Option<usize>, plane: usize) -> Result<(), String> {
    // Invalid WCS, HDUs or planes are handled in the CLI's skipped list.
    if let Ok((container, image)) = fits::open_at(path, part, plane)
        && let Ok(array) = container.image(image.part)
        && let [w, h, ..] = array.shape()
        && w.saturating_mul(*h) >= MAX_PIXELS
    {
        return Err(format!("{} has at least 32 million pixels. Select a smaller field.", basename(path)));
    }
    Ok(())
}

pub(super) fn hash(value: &Value) -> String {
    digest::digest(&digest::SHA256, value.to_string().as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy)]
pub(super) struct Slice {
    pub part: usize,
    pub plane: usize,
    pub threads: usize,
}

impl Slice {
    fn args(&self) -> Vec<String> {
        vec!["--part".into(), self.part.to_string(), "--plane".into(), self.plane.to_string()]
    }
}

pub(super) struct Scan {
    pub files: Vec<String>,
    pub current: usize,
    pub checksum: String,
    pub slice: Slice,
    pub catalogue: String,
    pub threshold: f32,
    pub radius: Option<f64>,
}

pub(super) struct Survey {
    pub doc: Value,
    pub files: Vec<Input>,
    pub catalogue: Option<Input>,
    pub slice: Slice,
    pub key: String,
    /// Folder index of each readable exposure, in CLI frame order.
    pub indices: Vec<usize>,
}

impl Scan {
    pub fn run(self, worker: &Control) -> Result<Survey, String> {
        let slice = self.slice;
        let mut files = Vec::new();
        for path in self.files {
            worker.check()?;
            let file = Input::read(path)?;
            check_size(&file.path, Some(slice.part), slice.plane)?;
            files.push(file);
        }
        if files.get(self.current).is_none_or(|f| f.hash != self.checksum) {
            return Err("The open image has changed on disk. Reopen it before scanning.".into());
        }
        let catalogue = table(self.catalogue)?;
        let mut options = slice.args();
        options.extend(["--threshold".into(), self.threshold.to_string()]);
        if let Some(r) = self.radius {
            options.push(format!("--radius={r}"));
        }
        if let Some(c) = &catalogue {
            options.push(format!("--catalogue={}", c.path));
        }
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        let doc = worker.run("investigate", slice.threads, &options, &paths)?;
        if doc["catalogues"]["network"] != false {
            return Err("Expected local analysis".into());
        }
        let indices = frame_indices(&doc, &files, slice)?;
        let key = hash(&json!({
            "files":files.iter().map(Input::describe).collect::<Vec<_>>(),
            "part":slice.part, "plane":slice.plane, "controls":doc["controls"],
            "catalogue":catalogue.as_ref().map(Input::describe),
            "exposures":list(&doc["frames"]).iter().map(|f|
                json!([f["sha256"], f["utc"], f["provenance"]])).collect::<Vec<_>>()
        }));
        let survey = Survey { doc, files, catalogue, slice, key, indices };
        survey.check(worker)?;
        Ok(survey)
    }
}

fn frame_indices(doc: &Value, files: &[Input], slice: Slice) -> Result<Vec<usize>, String> {
    let mut next = 0;
    let frames = list(&doc["frames"]);
    if frames.is_empty() || frames.len() + list(&doc["skipped"]).len() != files.len() {
        return Err("Inconsistent exposure count".into());
    }
    let mut result = Vec::new();
    for (i, frame) in frames.iter().enumerate() {
        let Some(offset) = files[next..].iter().position(|f| frame["file"] == model::clean(&f.path)) else {
            return Err("Exposure order changed".into());
        };
        let index = next + offset;
        if frame["frame"] != i + 1
            || frame["sha256"] != files[index].hash
            || frame["part"] != slice.part
            || frame["plane"] != slice.plane
        {
            return Err("Image hash, HDU or plane changed. Scan again.".into());
        }
        result.push(index);
        next = index + 1;
    }
    Ok(result)
}

impl Survey {
    pub fn check(&self, worker: &Control) -> Result<(), String> {
        for file in self.files.iter().chain(&self.catalogue) {
            worker.check()?;
            file.check()?;
        }
        Ok(())
    }

    pub fn rows(&self) -> &[Value] {
        list(&self.doc["positions"])
    }

    pub fn track_ids(row: &Value) -> Vec<u64> {
        let mut ids: Vec<_> = list(&row["records"])
            .iter()
            .flat_map(|r| list(&r["detections"]))
            .filter_map(|d| d["track"].as_u64())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The search radius also contains neighbours. Link only an unambiguous
    /// motion row whose seed detection belongs to the single indicated track.
    pub fn track(&self, row: &Value) -> Option<&Value> {
        if row["state"] != "motion" {
            return None;
        }
        let [id] = Self::track_ids(row)[..] else {
            return None;
        };
        let mut related = list(&self.doc["tracks"]).iter().filter(|t| t["id"] == id);
        let track = related.next()?;
        if related.next().is_some() || track["ambiguous"] != false {
            return None;
        }
        let mut members = std::collections::HashMap::new();
        for d in list(&track["detections"]) {
            let frame = d["frame"].as_u64()?;
            if members.insert(frame, d).is_some() {
                return None;
            }
        }
        let mut seed = false;
        for record in list(&row["records"]) {
            let hits = list(&record["detections"]);
            if hits.is_empty() || record["state"] == "excluded_exposure" {
                continue;
            }
            let [hit] = hits else {
                return None;
            };
            let member = members.get(&record["frame"].as_u64()?)?;
            if record["state"] != "motion"
                || hit["track"] != id
                || member["detection"] != hit["id"].as_u64()?
                || member["ra"] != hit["ra"]
                || member["dec"] != hit["dec"]
            {
                return None;
            }
            seed |= hit["ra"] == row["ra"] && hit["dec"] == row["dec"];
        }
        seed.then_some(track)
    }

    pub fn target(&self, index: usize) -> Result<Position, String> {
        observations::field_pos(&self.rows()[index])
    }

    pub fn frame(&self, n: usize) -> &Value {
        &self.doc["frames"][n.saturating_sub(1)]
    }

    pub fn name(&self, n: usize) -> String {
        basename(self.frame(n)["file"].as_str().unwrap_or("-"))
    }

    pub fn measure(&self, worker: &Control, index: usize, radius: f64, refs: String) -> Result<Curve, String> {
        self.check(worker)?;
        let target = self.target(index)?;
        let mut options = self.slice.args();
        options.extend(["--sky".into(), target.ra.to_string(), target.dec.to_string(), format!("--radius={radius}")]);
        let stars = table(refs)?;
        if let Some(file) = &stars {
            options.push(format!("--references={}", file.path));
        }
        let files: Vec<_> = self.files.iter().map(|f| f.path.as_str()).collect();
        let doc = worker.run("photometry", self.slice.threads, &options, &files)?;
        self.check(worker)?;
        if let Some(file) = &stars {
            file.check()?;
        }
        if frame_indices(&doc, &self.files, self.slice)? != self.indices
            || list(&doc["frames"]).iter().enumerate().any(|(i, f)| {
                let scan = self.frame(i + 1);
                f["provenance"] != scan["provenance"] || f["utc"] != scan["utc"]
            })
            || observations::field_pos(&doc["target"]["position"])?.separation(&target) > 0.0001
            || list(&doc["points"]).len() != self.indices.len()
        {
            return Err("The exposures or target changed between analyses. Scan again.".into());
        }
        Ok(Curve { doc, stars })
    }
}

pub(super) struct Curve {
    pub doc: Value,
    pub stars: Option<Input>,
}

pub(super) fn flags(point: &Value) -> String {
    [&point["warnings"], &point["target"]["flags"], &point["target"]["aperture"]["flags"]]
        .into_iter()
        .flat_map(list)
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
        .replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expansion_is_bounded_across_gzip_members_regardless_of_extension() {
        use std::io::{Cursor, Write};
        let mut stream = Vec::new();
        for _ in 0..2 {
            let mut gzip = flate2::write::GzEncoder::new(&mut stream, flate2::Compression::fast());
            gzip.write_all(&[0; 2048]).unwrap();
            gzip.finish().unwrap();
        }
        assert!(expanded(&mut Cursor::new(&stream), 4095).unwrap());
        assert!(!expanded(&mut Cursor::new(&stream), 4096).unwrap());
        assert!(!expanded(&mut Cursor::new(b"SIMPLE  ="), 5).unwrap());
    }

    #[test]
    fn skipped_frames_do_not_move_a_detection_to_the_wrong_file() {
        let slice = Slice { part: 2, plane: 3, threads: 1 };
        let files = ["a", "b", "c"].map(|p| Input { path: p.into(), hash: format!("{p}-hash") });
        let mut doc = json!({"frames":[
            {"frame":1,"file":"a","sha256":"a-hash","part":2,"plane":3},
            {"frame":2,"file":"c","sha256":"c-hash","part":2,"plane":3}],
            "skipped":[{"file":"b"}]});
        assert_eq!(frame_indices(&doc, &files, slice).unwrap(), [0, 2]);
        assert!(frame_indices(&doc, &files, Slice { plane: 2, ..slice }).is_err());
        assert!(frame_indices(&doc, &files, Slice { part: 3, ..slice }).is_err());
        doc["frames"][1]["sha256"] = json!("b-hash");
        assert!(frame_indices(&doc, &files, slice).is_err());
    }
}
