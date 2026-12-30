use crate::view::Options;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Auto,
    Header,
    Reference,
    Stars,
    Index,
    Hint,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Header => "Use header coordinates",
            Self::Reference => "Fit to a reference FITS",
            Self::Stars => "Fit to a star catalogue",
            Self::Index => "Search local sky indexes",
            Self::Hint => "Search near a sky position",
        }
    }
}

#[derive(Clone)]
pub(super) struct Config {
    pub method: Method,
    pub references: Vec<String>,
    pub ref_part: String,
    pub ref_plane: usize,
    pub index: String,
    pub centre: String,
    pub hint: Option<crate::view::pointing::Hint>,
    pub cone: String,
    pub extended: bool,
    pub lists: Vec<String>,
    pub line: String,
    pub sigma: f32,
    pub min_size: u32,
    pub wcs_error: f64,
    pub radius: String,
    pub output: String,
}

fn index_folder() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ASTROCRAB_INDEX_DIR").filter(|p| !p.is_empty()) {
        return Some(p.into());
    }
    ["/usr/share/astrometry", "/opt/homebrew/share/astrometry", "/usr/local/share/astrometry"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| {
            std::fs::read_dir(p).is_ok_and(|mut files| {
                files.any(|f| {
                    f.is_ok_and(|f| {
                        let name = f.file_name();
                        let s = name.to_string_lossy();
                        s.starts_with("index-") && s.ends_with(".fits")
                    })
                })
            })
        })
}

fn path(p: &Option<PathBuf>) -> String {
    p.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

impl Config {
    pub fn new(o: &Options) -> Self {
        let method = if !o.reference.is_empty() {
            Method::Reference
        } else if o.index_dir.is_some() {
            Method::Index
        } else {
            Method::Auto
        };
        Self {
            method,
            references: if o.reference.is_empty() {
                vec![String::new()]
            } else {
                o.reference.iter().map(|p| p.to_string_lossy().to_string()).collect()
            },
            ref_part: String::new(),
            ref_plane: 1,
            index: path(&o.index_dir.clone().or_else(index_folder)),
            centre: String::new(),
            hint: None,
            cone: "1200".into(),
            extended: o.all && !o.offline,
            lists: o.catalogue.iter().chain(o.field_report.iter()).map(|p| p.to_string_lossy().to_string()).collect(),
            line: String::new(),
            sigma: o.threshold.as_deref().and_then(|v| v.parse().ok()).unwrap_or(5.),
            min_size: o.min_size.as_deref().and_then(|v| v.parse().ok()).unwrap_or(3),
            wcs_error: o.wcs_error.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0.5),
            radius: o.match_radius.clone().unwrap_or_default(),
            output: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).to_string_lossy().to_string(),
        }
    }

    pub fn suggest(&mut self, p: &crate::view::pointing::Hint) {
        self.centre = p.centre.clone();
        if let Some(radius) = p.radius {
            self.cone = radius.to_string();
        }
        self.hint = Some(p.clone());
    }

    pub fn use_pointing(&self, sky: bool) -> bool {
        !sky && !self.has_list() && self.index.trim().is_empty() && self.hint.is_some()
    }

    pub fn has_list(&self) -> bool {
        !self.lists.is_empty() || !self.line.trim().is_empty()
    }

    pub fn add(&mut self) {
        let line = self.line.trim();
        if !line.is_empty() && !self.lists.iter().any(|p| p == line) {
            self.lists.push(line.into());
        }
        self.line.clear();
    }

    pub fn files(&self) -> Result<Vec<String>, String> {
        let mut files = vec![];
        for name in
            self.lists.iter().map(String::as_str).chain(std::iter::once(self.line.trim())).filter(|s| !s.is_empty())
        {
            let path = Path::new(name);
            if !path.is_file() {
                return Err(format!("Catalogue not found: {name}"));
            }
            if files.iter().any(|p: &String| crate::fits::same_file(p, name)) {
                return Err("The same catalogue was supplied twice".into());
            }
            files.push(name.to_string());
        }
        Ok(files)
    }

    pub fn dropped(&mut self, p: &Path) -> Result<(), String> {
        let value = p.to_str().ok_or("Choose a path with a UTF-8 name")?;
        if p.is_dir() {
            self.method = Method::Index;
            self.index = value.into();
        } else if matches!(
            p.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase().as_str(),
            "csv" | "json"
        ) {
            self.add();
            self.line = value.into();
            self.add();
        } else {
            self.method = Method::Reference;
            if self.references.iter().any(|r| r.trim() == value) {
                return Err("That reference is already listed.".into());
            }
            if let Some(empty) = self.references.iter_mut().find(|r| r.trim().is_empty()) {
                *empty = value.into();
            } else if self.references.len() < 8 {
                self.references.push(value.into());
            } else {
                return Err("Use up to eight reference images.".into());
            }
        }
        Ok(())
    }

    pub fn effective(&self, sky: bool, online: bool) -> Result<Method, String> {
        let method = match self.method {
            Method::Auto if !sky && self.has_list() => Method::Stars,
            Method::Auto if !sky && !self.index.trim().is_empty() => Method::Index,
            Method::Auto if online && self.use_pointing(sky) => Method::Hint,
            Method::Auto if !sky => {
                return Err(
                    "Drop a reference FITS or star list, or choose an index or approximate sky position.".into()
                );
            }
            Method::Header if !sky => return Err("This plane has no supported sky coordinates.".into()),
            Method::Reference if !(1..=8).contains(&self.references.len()) => {
                return Err("Use one to eight reference FITS images.".into());
            }
            Method::Reference if self.references.iter().any(|p| p.trim().is_empty()) => {
                return Err("Drop a reference FITS with sky coordinates.".into());
            }
            Method::Stars if !self.has_list() => return Err("Add a catalogue covering this field.".into()),
            Method::Index if self.index.trim().is_empty() => {
                return Err("Choose a folder of Astrometry.net indexes.".into());
            }
            Method::Hint if !online => return Err("A sky hint needs a field query.".into()),
            Method::Hint if self.centre.trim().is_empty() => {
                return Err("Enter the approximate centre in degrees.".into());
            }
            method => method,
        };
        if method == Method::Hint {
            let Some((a, b)) = self.centre.split_once(',') else { return Err("Use RA, Dec in degrees.".into()) };
            let number = |s: &str| s.trim().parse::<f64>().unwrap_or(f64::NAN);
            crate::geo::Position::new(number(a), number(b)).map_err(|_| "Use RA, Dec in degrees.")?;
            let cone = number(&self.cone);
            if !(0.01..=7200.).contains(&cone) {
                return Err("Choose 0.01 to 7200 arcsec or supply a local reference.".into());
            }
        }
        if !self.radius.trim().is_empty() {
            crate::annotate::radius(self.radius.trim())?;
        }
        Ok(method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct View {
        #[command(flatten)]
        options: Options,
    }

    #[test]
    fn a_hint_only_seeds_an_explicit_online_request() {
        let o = View::parse_from(["view", "i.fits"]);
        let mut c = Config::new(&o.options);
        c.index.clear();
        c.suggest(&crate::view::pointing::Hint { source: "RA, DEC", centre: "30,-2".into(), radius: Some(1770) });
        assert!(c.effective(false, false).is_err());
        assert_eq!(c.effective(false, true), Ok(Method::Hint));
        assert_eq!(c.effective(true, true), Ok(Method::Auto));
        assert_eq!(c.cone, "1770");
        c.cone = "9000".into();
        assert!(c.effective(false, true).is_err());
        c.line = "stars.csv".into();
        assert_eq!(c.effective(false, true), Ok(Method::Stars));
        assert_eq!(c.effective(false, false), Ok(Method::Stars));
    }

    #[test]
    fn auto_prefers_a_supplied_anchor_and_never_asks_without_an_action() {
        let opts = View::parse_from(["view", "image.fits", "--offline"]);
        let mut c = Config::new(&opts.options);
        c.index.clear();
        assert_eq!(c.effective(true, false), Ok(Method::Auto));
        assert!(c.effective(false, false).is_err());
        assert!(c.effective(false, true).is_err());
        c.index = "local indexes".into();
        assert_eq!(c.effective(false, false), Ok(Method::Index));
        c.line = "list.csv".into();
        assert_eq!(c.effective(false, false), Ok(Method::Stars));
        c.method = Method::Hint;
        c.centre = "1,-2".into();
        assert!(c.effective(false, false).is_err());
        assert_eq!(c.effective(false, true), Ok(Method::Hint));
        c.dropped(Path::new("other.fits")).unwrap();
        assert_eq!(c.effective(false, false), Ok(Method::Reference));
        c.dropped(Path::new("third.fits")).unwrap();
        assert_eq!(c.references, ["other.fits", "third.fits"]);
        assert!(c.dropped(Path::new("third.fits")).is_err());
    }

    #[test]
    fn opening_several_references_requests_a_single_field_run() {
        let v =
            View::parse_from(["view", "i.fits", "--reference", "north.fits", "--reference", "south.fits", "--offline"]);
        assert!(v.options.start_field());
        let c = Config::new(&v.options);
        assert_eq!(c.references, ["north.fits", "south.fits"]);
        assert_eq!(c.effective(false, false), Ok(Method::Reference));
    }
}
