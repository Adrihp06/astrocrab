//! Validate an identify response once, off the paint thread. The live
//! measurement window is at most 513 x 513 pixels, including on a mosaic.
use super::{App, large};
use crate::{fits, identify, view::merge};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) enum Pixels {
    Region(Box<large::Query>),
    Full { im: Box<fits::Image>, sha: String, stamp: identify::measure::Stamp },
}

pub(super) struct Answer {
    pub summary: Value,
    pub original: Vec<u8>,
}

impl Answer {
    pub fn save(&self, app: &App, ext: &str) -> Result<String, String> {
        use crate::report::{Format, render};
        let format = match ext {
            "json" => return app.save_bytes("answer", "json", &self.original),
            "html" => Format::Html,
            "md" => Format::Markdown,
            _ => return Err("Unknown point report format".into()),
        };
        let report: Value = serde_json::from_slice(&self.original).map_err(|e| e.to_string())?;
        let text = render(&report, format);
        app.save_bytes("answer", ext, text.as_bytes())
    }
}

impl Pixels {
    pub fn new(app: &App, x: f64, y: f64) -> Result<Self, String> {
        let image = app.built.image.as_ref().ok_or("Missing sky coordinates")?;
        if let Some(region) = &app.built.large {
            return Ok(Self::Region(Box::new(region.query(image))));
        }
        let sha = app.built.sha256.clone().ok_or("Missing image fingerprint")?;
        let stamp = identify::measure::Stamp::from_pixels(image, x, y, &app.built.pixels)?;
        Ok(Self::Full { im: Box::new(image.clone()), sha, stamp })
    }

    pub fn check(&self, image: &str, cancel: &AtomicBool) -> Result<(), String> {
        if let Self::Full { sha, .. } = self {
            let hash = identify::sha256_checked(image, || {
                if cancel.load(Ordering::SeqCst) { Err("Query cancelled".into()) } else { Ok(()) }
            })?;
            if &hash != sha {
                return Err("The file has changed. Reopen it before querying the sky.".into());
            }
        }
        Ok(())
    }

    pub fn verify(self, doc: &Value, x: f64, y: f64) -> Result<Value, String> {
        match self {
            Self::Region(r) => r.verify(doc, x, y),
            Self::Full { im, sha, stamp } => {
                let click = &doc["request"]["fits"];
                let same = |key: &str, v: f64| click[key].as_f64().is_some_and(|p| (v - p).abs() < 0.0005);
                if !same("x", x) || !same("y", y) {
                    return Err("The reply is about another pixel.".into());
                }
                merge::check_stamp(doc, "this query", &im, &sha, stamp).map(|(_, report)| report)
            }
        }
    }
}
