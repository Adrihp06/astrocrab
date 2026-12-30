//! Closed set of local operations. The preview and child use the same argument
//! builder. Neither the clipboard nor a file name can supply an option.
use super::{App, Options, basename, files::Stamp, pixel_of};
use crate::view;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Tool {
    #[default]
    Doctor,
    Deep,
    Compare,
    Cutout,
    Export,
}

impl Tool {
    pub const ALL: [Self; 5] = [Self::Doctor, Self::Deep, Self::Compare, Self::Cutout, Self::Export];

    pub fn label(self) -> &'static str {
        match self {
            Self::Doctor => "Check image",
            Self::Deep => "Diffuse light",
            Self::Compare => "Subtract reference",
            Self::Cutout => "Sky cutout",
            Self::Export => "Export field",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Doctor => "Check the FITS structure, time, pixels and WCS. Add reference stars to test astrometry.",
            Self::Deep => "Search for extended signals. Check positive footprints against the negative control.",
            Self::Compare => {
                "Use a separate exposure of this field in the same band. Positive residuals are brighter in the open frame."
            }
            Self::Cutout => "The outline follows the WCS. The PNG uses the original exposure without a survey request.",
            Self::Export => "Measure the full field with these settings, including sources outside the viewport.",
        }
    }

    pub fn report(self) -> bool {
        matches!(self, Self::Doctor | Self::Deep | Self::Compare)
    }

    pub fn catalogue(self) -> bool {
        matches!(self, Self::Doctor | Self::Compare | Self::Export)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Format {
    #[default]
    Csv,
    Ds9,
    Siril,
    Votable,
    Png,
    Html,
}

impl Format {
    pub const ALL: [Self; 6] = [Self::Csv, Self::Ds9, Self::Siril, Self::Votable, Self::Png, Self::Html];

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "Full CSV",
            Self::Ds9 => "DS9 regions",
            Self::Siril => "Siril CSV",
            Self::Votable => "VOTable",
            Self::Png => "Annotated PNG",
            Self::Html => "Interactive HTML",
        }
    }

    fn destination(self) -> (&'static str, &'static str) {
        match self {
            Self::Csv => ("csv", "csv"),
            Self::Ds9 => ("ds9", "reg"),
            Self::Siril => ("siril", "csv"),
            Self::Votable => ("votable", "vot"),
            Self::Png => ("png", "png"),
            Self::Html => ("output", "html"),
        }
    }
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
pub(super) struct Detection {
    pub threshold: f32,
    pub min_size: u32,
    #[serde(rename = "match_radius_arcsec")]
    pub match_radius: Option<f64>,
    #[serde(rename = "wcs_error_arcsec")]
    pub wcs_error: f64,
}

pub(super) struct Report {
    path: String,
    stamp: Result<Stamp, String>,
    previous: Option<Detection>,
}

#[derive(Default)]
pub(super) struct Settings {
    pub tool: Tool,
    pub format: Format,
    pub catalogue: String,
    pub field_report: Option<Report>,
    pub use_field_report: bool,
    pub detection: Detection,
    pub tolerance: Option<f64>,
    pub score: f32,
    pub area: usize,
    pub scale: Option<usize>,
    pub reference: String,
    pub hdu: Option<usize>,
    pub plane: usize,
    pub residual: f32,
    pub search: f64,
    pub size: f64,
    pub save: bool,
}

impl Settings {
    pub fn bind(&mut self, path: Option<&str>) -> bool {
        if self.field_report.as_ref().map(|r| r.path.as_str()) == path {
            return false;
        }
        if let Some(previous) = self.field_report.take().and_then(|r| r.previous) {
            self.detection = previous;
        }
        self.field_report = path.map(|p| Report { path: p.into(), stamp: Stamp::read(p), previous: None });
        self.use_field_report = path.is_some();
        true
    }

    // Only the validated, attached settings can initialise the controls.
    // Keep edits across panel changes and restore the old settings on unbind.
    pub fn initialise(&mut self, settings: &serde_json::Value) {
        if let Some(r) = &mut self.field_report
            && r.previous.is_none()
            && let Ok(detector) = serde_json::from_value(settings.clone())
        {
            r.previous = Some(std::mem::replace(&mut self.detection, detector));
        }
    }

    pub fn field(&self) -> Option<&str> {
        if self.tool == Tool::Export && self.format == Format::Html && self.use_field_report {
            self.field_report.as_ref().map(|r| r.path.as_str())
        } else {
            None
        }
    }

    pub fn new(o: &Options) -> Self {
        Self {
            catalogue: o.catalogue.first().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            detection: Detection {
                threshold: o.threshold.as_deref().and_then(|v| v.parse().ok()).unwrap_or(5.),
                min_size: o.min_size.as_deref().and_then(|v| v.parse().ok()).unwrap_or(3),
                match_radius: o.match_radius.as_deref().and_then(|v| v.parse().ok()),
                wcs_error: o.wcs_error.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0.5),
            },
            score: 3.875,
            area: 12,
            plane: 1,
            residual: 5.,
            search: 12.,
            size: 60.,
            ..Default::default()
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Frame {
    pub path: String,
    pub hash: Option<String>,
    pub plate: Option<(String, String)>,
    pub part: usize,
    pub plane: usize,
    pub threads: usize,
    pub size: (usize, usize),
    pub tiles: bool,
}

impl Frame {
    pub fn current(app: &App) -> Self {
        Self {
            path: app.image_path.clone(),
            hash: app.built.sha256.clone(),
            plate: app.survey.reference_identity(),
            part: app.built.part,
            plane: app.built.plane,
            threads: app.built.threads,
            size: app.size(),
            tiles: app.built.large.is_some(),
        }
    }

    fn allowed(&self, tool: Tool) -> Result<(), String> {
        if self.tiles && tool != Tool::Cutout {
            return Err(
                "Region mode. Sky cutouts are available here. Full-field analysis needs a fully loaded plane.".into()
            );
        }
        if !self.tiles && self.hash.is_none() {
            return Err("Reopen the image to verify its checksum.".into());
        }
        if tool == Tool::Deep && self.size.0.min(self.size.1) < 32 {
            return Err("Diffuse light needs at least 32 pixels along both axes.".into());
        }
        if tool == Tool::Deep && self.threads > 256 {
            return Err("Reopen with at most 256 threads for diffuse light.".into());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Plan {
    pub frame: Frame,
    pub tool: Tool,
    pub command: &'static str,
    pub catalogue: Option<String>,
    pub report_stamp: Option<Stamp>,
    pub reference: Option<(String, Option<usize>, usize)>,
    pub target: Option<[f64; 2]>,
    pub destination: Option<(&'static str, &'static str)>,
    args: Vec<String>,
}

// Also protect the second argument parser used by the HTML viewer.
fn local(s: &str) -> Result<String, String> {
    if s.trim().is_empty() || s.chars().any(char::is_control) {
        return Err("Choose a local file.".into());
    }
    Ok(if s.starts_with('-') { format!("./{s}") } else { s.to_owned() })
}

pub(super) fn target(app: &App) -> Option<[f64; 2]> {
    let (x, y, _) = app.target()?;
    let (w, h) = app.size();
    pixel_of(x, y, w, h)?;
    let p = app.built.image.as_ref()?.at(x, y).ok()?;
    Some([p.ra, p.dec])
}

impl Plan {
    pub fn current(app: &App, s: &Settings) -> Result<Self, String> {
        if app.series.loading() {
            return Err("Waiting for the next frame.".into());
        }
        app.check_origin()?;
        if let Some(reason) = app.display_notice() {
            return Err(reason.into());
        }
        if !app.has_sky() {
            if s.tool == Tool::Export && s.format == Format::Html {
                if !s.catalogue.is_empty() || s.field().is_some() {
                    return Err("Clear the catalogue to export a pixel-only HTML page without WCS.".into());
                }
            } else if matches!(s.tool, Tool::Cutout | Tool::Compare | Tool::Export) {
                return Err("This tool needs celestial WCS. Use Check image to inspect the header.".into());
            }
        }
        Self::new(Frame::current(app), s, target(app))
    }

    pub(super) fn new(frame: Frame, s: &Settings, point: Option<[f64; 2]>) -> Result<Self, String> {
        use Tool::*;
        frame.allowed(s.tool)?;
        let catalogue = if let Some(path) = s.field() {
            Some(local(path)?)
        } else if s.tool.catalogue() && !s.catalogue.is_empty() {
            Some(local(&s.catalogue)?)
        } else {
            None
        };
        let report_stamp = if let Some(r) = &s.field_report
            && catalogue.is_some()
            && (s.field().is_some() || r.path == s.catalogue)
        {
            let stamp = r.stamp.clone()?;
            stamp.check(&r.path)?;
            Some(stamp)
        } else {
            None
        };
        let command = match s.tool {
            Doctor => "doctor",
            Deep => "deep",
            Compare => "compare",
            Cutout => "cutout",
            Export if s.format == Format::Html => "view",
            Export => "annotate",
        };
        let destination = match s.tool {
            Export => Some(s.format.destination()),
            Cutout => Some(("output", "png")),
            _ => s.save.then_some(("report", "json")),
        };
        let mut args = vec![format!("--threads={}", frame.threads)];
        if s.tool.report() {
            args.push("--json".into());
        }
        if s.tool != Compare {
            args.extend([format!("--part={}", frame.part), format!("--plane={}", frame.plane)]);
        }
        if let Some(c) = &catalogue {
            let flag = if s.field().is_some() { "field-report" } else { "catalogue" };
            args.push(format!("--{flag}={c}"));
        }
        if matches!(s.tool, Doctor | Export) && s.field().is_none() {
            args.extend([
                format!("--threshold={}", s.detection.threshold),
                format!("--min-size={}", s.detection.min_size),
            ]);
        }
        let mut reference = None;
        let mut target = None;
        match s.tool {
            Doctor => {
                if let Some(v) = s.tolerance {
                    args.push(format!("--tolerance={v}"));
                }
            }
            Deep => {
                args.extend([format!("--threshold={}", s.score), format!("--min-area={}", s.area)]);
                if let Some(v) = s.scale {
                    if v.is_multiple_of(2) || !(5..=511).contains(&v) || v > frame.size.0.min(frame.size.1) / 2 {
                        return Err("Choose an odd width from 5 to 511, at most half the shorter axis.".into());
                    }
                    args.push(format!("--scales={v}"));
                }
            }
            Compare => {
                if s.reference.trim().is_empty() {
                    return Err("Choose a local reference exposure.".into());
                }
                reference = Some((local(&s.reference)?, s.hdu, s.plane));
                args.extend([
                    format!("--science-part={}", frame.part),
                    format!("--science-plane={}", frame.plane),
                    format!("--reference-plane={}", s.plane),
                    format!("--threshold={}", s.residual),
                    format!("--search={}", s.search),
                ]);
                if let Some(p) = s.hdu {
                    args.push(format!("--reference-part={p}"));
                }
            }
            Cutout => {
                target = Some(point.ok_or("Click a pixel or select one source in the image.")?);
                args.extend(["--no-survey".into(), format!("--size={}", s.size)]);
            }
            Export => {
                args.push("--offline".into());
                if s.format == Format::Html {
                    args.extend(["--html".into(), "--no-open".into()]);
                } else {
                    args.push("--format=json".into());
                }
                if s.field().is_none() {
                    if let Some(v) = s.detection.match_radius {
                        // A computed radius from Field can exceed the range
                        // permitted for a manual override in annotate.
                        if !(0.01..=600.).contains(&v) {
                            return Err("Choose Auto or a match radius from 0.01 to 600 arcseconds.".into());
                        }
                        args.push(format!("--match-radius={v}"));
                    }
                    args.push(format!("--wcs-error={}", s.detection.wcs_error));
                }
                if s.format == Format::Png {
                    args.push("--zoom=1".into());
                }
            }
        }
        // Validate the name before enabling Run or Copy.
        local(&frame.path)?;
        Ok(Self { frame, tool: s.tool, command, reference, catalogue, report_stamp, target, destination, args })
    }

    pub fn field_evidence(&self) -> bool {
        self.command == "view" && self.args.iter().any(|a| a.starts_with("--field-report="))
    }

    pub fn argv(&self, out: Option<&str>) -> Result<Vec<String>, String> {
        let mut args = vec![self.command.to_owned()];
        args.extend_from_slice(&self.args);
        if let Some((flag, _)) = self.destination {
            args.push(format!("--{flag}={}", out.ok_or("Missing destination")?));
        }
        args.push("--".into());
        args.push(local(&self.frame.path)?);
        if let Some((r, _, _)) = &self.reference {
            args.push(r.clone());
        }
        if let Some(pos) = self.target {
            args.extend(pos.map(|x| x.to_string()));
        }
        Ok(args)
    }

    pub fn filename(&self, serial: usize) -> Option<String> {
        let (flag, ext) = self.destination?;
        let f = &self.frame;
        let stem: String = view::stem(&basename(&f.path))
            .chars()
            .take(48)
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
            .collect();
        let kind = if flag == "siril" { "siril" } else { self.command };
        let suffix = if serial == 0 { String::new() } else { format!("-{serial}") };
        Some(format!("{stem}-h{}-p{}.{kind}{suffix}.{ext}", f.part, f.plane))
    }

    pub fn copy(&self) -> Result<String, String> {
        let output = if self.destination.is_some() {
            Some(
                (0..1000)
                    .filter_map(|i| self.filename(i))
                    .find(|name| {
                        Path::new(name).symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    })
                    .ok_or("Choose another working folder.")?,
            )
        } else {
            None
        };
        let mut cmd = String::from("astrocrab");
        for arg in self.argv(output.as_deref())? {
            cmd.push(' ');
            if arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"./_-+,=".contains(&b)) {
                cmd.push_str(&arg);
            } else {
                cmd.push('\'');
                cmd.push_str(&arg.replace('\'', "'\\''"));
                cmd.push('\'');
            }
        }
        Ok(cmd)
    }
}
