//! Saved comparisons use verified sibling files, explicit replacements, or
//! a copy of the exact FITS response. A session is never a network request.
use super::{
    App, Compare, Entry, Source,
    layers::{Snapshot, digest},
};
use crate::view::Options;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    name: String,
    sha256: String,
}
impl Local {
    fn record(path: &Path, expected: Option<&str>) -> Result<Self, String> {
        let name = path.file_name().and_then(|n| n.to_str()).ok_or("Missing UTF-8 filename")?.to_owned();
        if !path.is_file() {
            return Err(format!("Missing {name}"));
        }
        let sha256 = crate::identify::sha256(path.to_str().ok_or("Invalid UTF-8 path")?)?;
        if expected.is_some_and(|s| sha256 != s) {
            return Err(format!("{name} changed. Reopen it before saving."));
        }
        Ok(Self { name, sha256 })
    }
    fn resolve(&self, a: &str, replacement: Option<&PathBuf>, option: &str) -> Result<PathBuf, String> {
        let error =
            || format!("Cannot verify {}. Place the original beside the primary FITS or supply {option}.", self.name);
        if self.name.is_empty() || self.name.contains(['/', '\\', ':']) || matches!(self.name.as_str(), "." | "..") {
            return Err("Invalid filename in comparison session".into());
        }
        let path = if let Some(given) = replacement {
            given.clone()
        } else {
            let path = Path::new(a).with_file_name(&self.name);
            if path.is_symlink() {
                return Err(error());
            }
            path
        };
        if !path.is_file() || crate::identify::sha256(path.to_str().ok_or_else(error)?)? != self.sha256 {
            return Err(error());
        }
        Ok(path)
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum Stored {
    File { file: Local },
    Cutout { survey: String, sha256: String, fits: String },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::view::native) struct Saved {
    open: bool,
    index: usize,
    blend: bool,
    fraction: f32,
    bin: u16,
    layers: Vec<Stored>,
    field: Option<Local>,
    threshold: Option<String>,
    min_size: Option<String>,
    pub(in crate::view::native) discover: bool,
    pub(in crate::view::native) detection: bool,
}
impl Saved {
    pub(in crate::view::native) fn capture(app: &App) -> Result<Option<Self>, String> {
        let c = &app.compare;
        if c.sources.is_empty() {
            return Ok(None);
        }
        let mut layers = Vec::new();
        for entry in &c.sources {
            if let Some(error) = &entry.error {
                return Err(format!("{} · {error}", entry.label));
            }
            let snap = entry.snapshot.as_ref().ok_or("Wait for the comparison layers to finish before saving.")?;
            layers.push(match &entry.source {
                Source::File(p) => Stored::File { file: Local::record(p, Some(&snap.sha))? },
                Source::Survey(s, b) => Stored::Cutout {
                    survey: format!("{}:{b}", s.name),
                    sha256: snap.sha.clone(),
                    fits: BASE64_STANDARD.encode(snap.survey.as_deref().ok_or("Missing cutout")?),
                },
            });
        }
        let o = app.frame_options();
        let field = app.survey.report.as_deref().map(|p| Local::record(p, None)).transpose()?;
        let detection =
            app.sel.as_ref().and_then(|s| app.mark_index(s)).is_some_and(|i| app.marks()[i]["measured"].is_object());
        Ok(Some(Self {
            open: c.open,
            index: c.index,
            blend: c.mix,
            fraction: c.fraction,
            bin: app.built.bin as u16,
            layers,
            field,
            threshold: o.threshold,
            min_size: o.min_size,
            discover: app.survey.discovering() && app.built.data["field"].is_object(),
            detection,
        }))
    }

    pub(in crate::view::native) fn prepare(&self, o: &mut Options) -> Result<Compare, String> {
        if self.index >= self.layers.len()
            || self.layers.len() > 8
            || !(0.0..=1.0).contains(&self.fraction)
            || !(1..=64).contains(&self.bin)
        {
            return Err("Invalid comparison session controls".into());
        }
        if !o.survey.is_empty() || o.tiles {
            return Err("Use the saved layers without --survey or --tiles".into());
        }
        if let Some(report) = &self.field {
            if !o.catalogue.is_empty() {
                return Err("This session already includes a field report".into());
            }
            o.field_report = Some(report.resolve(&o.image, o.field_report.as_ref(), "--field-report")?);
        } else {
            o.threshold = self.threshold.clone();
            o.min_size = self.min_size.clone();
        }
        o.bin = Some(self.bin);
        let explicit = std::mem::take(&mut o.overlay);
        let mut paths = explicit.iter();
        let mut c = Compare::new(o);
        for layer in &self.layers {
            let (source, snapshot) = match layer {
                Stored::File { file } => {
                    let replacement = if explicit.is_empty() {
                        None
                    } else {
                        Some(paths.next().ok_or("Supply one --overlay per local layer in order")?)
                    };
                    let path = file.resolve(&o.image, replacement, "--overlay")?;
                    (Source::File(path), Snapshot { sha: file.sha256.clone(), survey: None })
                }
                Stored::Cutout { survey, sha256, fits } => {
                    let source = Source::parse(survey)?;
                    if fits.len() > 10 << 20 {
                        return Err("Saved survey cutout too large".into());
                    }
                    let bytes = BASE64_STANDARD.decode(fits).map_err(|_| "Invalid cutout encoding")?;
                    if digest(&bytes) != *sha256 {
                        return Err("Saved survey cutout checksum mismatch".into());
                    }
                    (source, Snapshot { sha: sha256.clone(), survey: Some(Arc::new(bytes)) })
                }
            };
            let mut entry = Entry::new(source);
            entry.snapshot = Some(snapshot);
            c.sources.push(entry);
        }
        if paths.next().is_some() {
            return Err("Too many --overlay files for this session".into());
        }
        c.open = self.open;
        c.index = self.index;
        c.mix = self.blend;
        c.fraction = self.fraction;
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Args {
        #[command(flatten)]
        options: Options,
    }
    fn input() -> Options {
        Args::parse_from(["view", "site/sky.fits", "--offline"]).options
    }
    fn state() -> Saved {
        Saved {
            open: true,
            index: 0,
            blend: true,
            fraction: 0.72,
            bin: 1,
            layers: vec![Stored::File { file: Local::record(Path::new("site/sky.fits"), None).unwrap() }],
            field: None,
            threshold: None,
            min_size: None,
            discover: false,
            detection: true,
        }
    }
    #[test]
    fn comparison_validates_files_locations_and_controls() {
        let mut s = state();
        let c = s.prepare(&mut input()).unwrap();
        assert!(c.open && c.mix && c.fraction == 0.72);
        s.index = 1;
        assert!(s.prepare(&mut input()).is_err());
        s.index = 0;
        s.fraction = 1.1;
        assert!(s.prepare(&mut input()).is_err());
        s.fraction = 0.5;
        if let Stored::File { file } = &mut s.layers[0] {
            file.name = "../site/sky.fits".into();
        }
        assert!(s.prepare(&mut input()).is_err());
        let mut opts = input();
        opts.overlay.push("site/field.fits".into());
        assert!(state().prepare(&mut opts).is_err());
        if let Stored::File { file } = &mut s.layers[0] {
            file.name = "sky.fits".into();
            file.sha256.push('0');
        }
        assert!(s.prepare(&mut input()).is_err());
    }
    #[test]
    fn survey_bytes_round_trip_without_fetch_and_are_rechecked() {
        let bytes = include_bytes!("../../../../tests/samples/legacy_cutout.fits");
        let mut s = state();
        s.layers = vec![Stored::Cutout {
            survey: "Legacy Surveys DR10:r".into(),
            sha256: digest(bytes),
            fits: BASE64_STANDARD.encode(bytes),
        }];
        let saved: Saved = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        let c = saved.prepare(&mut input()).unwrap();
        let e = &c.sources[0];
        let data = e.snapshot.as_ref().unwrap().survey.as_deref().unwrap();
        let Source::Survey(service, band) = e.source else { panic!() };
        let pos = crate::geo::Position { ra: 150.1, dec: 2.2 };
        assert_eq!(crate::cutout::survey::retained(data, service, band, pos, 5.).unwrap().side, 26);
        assert!(crate::cutout::survey::retained(data, service, "g", pos, 5.).is_err());
        assert!(
            crate::cutout::survey::retained(data, service, band, crate::geo::Position { ra: 153., dec: 2.2 }, 5.)
                .is_err()
        );
        if let Stored::Cutout { sha256, .. } = &mut s.layers[0] {
            sha256.push('0');
        }
        assert!(s.prepare(&mut input()).is_err());
    }
}
