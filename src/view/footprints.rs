//! Optional diffuse-light layer. A footprint belongs to a pixel grid, never to
//! a catalogue entry. Embedded paths from the analysis are not opened or copied.
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

#[derive(Deserialize)]
struct Report {
    schema: String,
    version: u8,
    image: Image,
    joint: Option<Joint>,
    regions: Vec<Region>,
}
#[derive(Deserialize)]
struct Joint {
    regions: Vec<Review>,
}

#[derive(Deserialize)]
struct Review {
    region_id: usize,
    split_test: String,
    peak_in_group_footprint: [Option<bool>; 2],
    same_sign: Option<bool>,
}

#[derive(Deserialize)]
struct Image {
    width: usize,
    height: usize,
    part: usize,
    plane: usize,
    sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Region {
    pub id: usize,
    pub sign: String,
    pub area_px: usize,
    pub cores: usize,
    pub score: f64,
    pub flux: f64,
    pub scale_px: usize,
    pub mag_per_arcsec2: Option<f64>,
    pub flags: Vec<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub split: Option<&'static str>,
    #[serde(skip_serializing)]
    runs: Vec<[usize; 3]>,
}

#[derive(Serialize)]
pub(super) struct Layer {
    pub regions: Vec<Region>,
    // FITS y, first x, last x, zero-based index of region. Sorted by row.
    pub spans: Vec<[usize; 4]>,
}

pub(super) fn read(path: &Path, image: &str, part: usize, plane: usize, w: usize, h: usize) -> Result<Layer, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > super::MAX_JSON {
        return Err("the report exceeds 64 MiB".into());
    }
    let mut buffer = Vec::new();
    file.take(super::MAX_JSON + 1).read_to_end(&mut buffer).map_err(|e| e.to_string())?;
    if buffer.len() as u64 > super::MAX_JSON {
        return Err("the report exceeds 64 MiB".into());
    }
    decode(&buffer, image, part, plane, w, h)
}

pub(super) fn decode(
    buffer: &[u8],
    image: &str,
    part: usize,
    plane: usize,
    w: usize,
    h: usize,
) -> Result<Layer, String> {
    let mut doc: Report = serde_json::from_slice(buffer).map_err(|e| format!("expected a deep report ({e})"))?;
    if doc.schema != "astrocrab.deep" || doc.version != 1 {
        return Err("expected an Astrocrab deep v1 report".into());
    }
    let im = doc.image;
    let sha = im.sha256.ok_or("in-memory coadd. Save the joint image with deep --coadd and view that image")?;
    if sha != image || (im.width, im.height, im.part, im.plane) != (w, h, part, plane) {
        return Err("different image, HDU or plane in the diffuse-light report".into());
    }
    if let Some(joint) = doc.joint {
        if joint.regions.len() != doc.regions.len() {
            return Err("missing split tests in the diffuse-light report".into());
        }
        for (review, r) in joint.regions.into_iter().zip(&mut doc.regions) {
            if r.id != review.region_id {
                return Err("mismatched split test region".into());
            }
            let label = match review.split_test.as_str() {
                "detected_in_both"
                    if review.peak_in_group_footprint == [Some(true); 2]
                        && review.same_sign == Some(true)
                        && !r.flags.iter().any(|f| f == "check_split_groups" || f == "halo_subtracted") =>
                {
                    "Peak seen in both groups"
                }
                "not_repeated" => "Peak not repeated in both groups",
                "halo_model_required" => "Inspect the original stellar wings",
                "unavailable" => "Incomplete group coverage",
                _ => return Err(format!("invalid split test for region {}", r.id)),
            };
            r.split = Some(label);
        }
    }
    let mut spans = Vec::new();
    for (i, r) in doc.regions.iter_mut().enumerate() {
        let mut area = 0usize;
        if r.id != i + 1
            || !matches!(r.sign.as_str(), "positive" | "negative")
            || r.score == 0.
            || (r.sign == "positive") != (r.score > 0.)
            || r.area_px == 0
            || r.cores == 0
            || r.cores > r.area_px
            || !(5..=511).contains(&r.scale_px)
            || r.flags.len() > 32
            || r.flags.iter().any(|f| f.len() > 64 || !f.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'))
        {
            return Err(format!("invalid measurements for region {}", i + 1));
        }
        for [y, x, last] in std::mem::take(&mut r.runs) {
            if y == 0 || y > h || x == 0 || last > w || x > last {
                return Err("a footprint is outside this image".into());
            }
            area = area.checked_add(last - x + 1).ok_or("region area overflow")?;
            spans.push([y, x, last, i]);
        }
        if area != r.area_px {
            return Err(format!("inconsistent footprint area for region {}", r.id));
        }
    }
    spans.sort_unstable();
    if spans.windows(2).any(|s| s[0][0] == s[1][0] && s[1][1] <= s[0][2]) {
        return Err("overlapping rows in diffuse-light footprints".into());
    }
    Ok(Layer { regions: doc.regions, spans })
}

#[cfg(feature = "desktop")]
impl Layer {
    pub(super) fn at(&self, x: usize, y: usize) -> Option<&Region> {
        let i = self.spans.partition_point(|s| (s[0], s[1]) <= (y, x));
        let &[row, _, last, idx] = self.spans.get(i.checked_sub(1)?)?;
        (y == row && x <= last).then(|| &self.regions[idx])
    }
}
