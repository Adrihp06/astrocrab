//! Sources are data: one TOML per catalogue, replaceable without recompiling.
use crate::model::Kind;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Tap,
    Vizier,
    /// Virtual Observatory position service; `table` stays empty
    Cone,
    Skybot,
    Jpl,
    /// Searched in a copy kept on this computer
    Tns,
    Exoplanets,
}

impl Protocol {
    pub fn is_local(self) -> bool {
        matches!(self, Self::Tns | Self::Exoplanets)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Columns {
    pub name: String,
    pub ra: String,
    pub dec: String,
    #[serde(default)]
    pub error: Vec<String>,
    pub class: Option<String>,
    pub pmra: Option<String>,
    pub pmdec: Option<String>,
    pub epoch: Option<String>,
    pub redshift: Option<String>,
    /// A magnitude, in one band: the column, and the name of the band that it is of
    pub magnitude: Option<MagnitudeColumn>,
    /// Parallax and its error. With `pm_error`, they tell a star of our Galaxy.
    pub parallax: Option<[String; 2]>,
    /// Errors of `pmra` and `pmdec`
    pub pm_error: Option<[String; 2]>,
    #[serde(default)]
    pub shape: ShapeColumns,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagnitudeColumn {
    pub column: String,
    pub band: String,
}

/// Ellipse of a galaxy, in the ways the catalogues write it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeColumns {
    /// Apparent diameter in arcminutes
    pub diameter: Option<String>,
    /// log10 of the apparent diameter in 0.1 arcminutes
    pub log_diameter: Option<String>,
    /// Radius in arcseconds that holds half of the light
    pub half_light_radius: Option<String>,
    /// Minor axis over major axis
    pub axis_ratio: Option<String>,
    /// log10 of major axis over minor axis
    pub log_axis_ratio: Option<String>,
    /// Degrees from north to east
    pub angle: Option<String>,
    /// Both components of the ellipticity, instead of ratio and angle
    pub ellipticity: Option<[String; 2]>,
}

impl ShapeColumns {
    pub fn names(&self) -> impl Iterator<Item = &String> {
        [
            &self.diameter,
            &self.log_diameter,
            &self.half_light_radius,
            &self.axis_ratio,
            &self.log_axis_ratio,
            &self.angle,
        ]
        .into_iter()
        .flatten()
        .chain(self.ellipticity.iter().flatten())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanaryKind {
    Known,
    Empty,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canary {
    pub kind: CanaryKind,
    pub ra: f64,
    pub dec: f64,
    pub radius: Option<f64>,
    pub date: Option<String>,
    pub name: Option<String>,
    pub class: Option<String>,
    /// Arcseconds between the position above and the one the source returns.
    #[serde(default = "tolerance")]
    pub tolerance: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub title: String,
    pub country: String,
    pub protocol: Protocol,
    pub urls: Vec<String>,
    #[serde(default = "seconds")]
    pub seconds: u64,
    /// It sends so much about each object that a whole field takes longer than each position on its own.
    #[serde(default)]
    pub one_by_one: bool,
    /// It sends megabytes for a few arcminutes and identifies nothing, so `unknown` only asks it about what the others
    /// leave open.
    #[serde(default)]
    pub heavy: bool,
    /// It has so few objects in each square degree that one request can cover a whole image.
    #[serde(default)]
    pub sparse: bool,
    /// Only asked when this other source fails or is late.
    pub backup_of: Option<String>,
    /// Essential group: one answering source of the group is enough.
    pub essential: Option<String>,
    #[serde(default)]
    pub table: String,
    #[serde(default)]
    pub format: String,
    #[serde(default = "frame")]
    pub frame: String,
    pub radius: f64,
    #[serde(default = "max_rows")]
    pub max_rows: u32,
    pub error_floor: f64,
    pub epoch: Option<f64>,
    /// Also looks, within this radius, for stars faster than 800 mas/yr.
    pub fast_star_radius: Option<f64>,
    #[serde(default)]
    pub all_sky: bool,
    /// Identifier in the CDS coverage service.
    pub moc: Option<String>,
    pub columns: Option<Columns>,
    /// Extra conditions, VizieR only.
    #[serde(default)]
    pub constraints: BTreeMap<String, String>,
    /// Kind of whatever is not listed in `classes`.
    pub default_kind: Option<Kind>,
    #[serde(default = "yes")]
    pub reliable: bool,
    #[serde(default)]
    pub classes: BTreeMap<Kind, Vec<String>>,
    #[serde(default)]
    pub ignore: Vec<String>,
    pub canaries: Vec<Canary>,
}
fn tolerance() -> f64 {
    0.5
}
fn seconds() -> u64 {
    30
}
fn frame() -> String {
    "ICRS".into()
}
fn max_rows() -> u32 {
    500
}
fn yes() -> bool {
    true
}

impl Source {
    pub fn classify(&self, class: Option<&str>) -> (Kind, bool) {
        // "SN~" stands for anything that starts with SN.
        let fits = |x: &str, c: &str| x.strip_suffix('~').map_or(x == c, |p| c.starts_with(p));
        let k = class
            .and_then(|c| self.classes.iter().find(|(_, v)| v.iter().any(|x| fits(x, c))).map(|(k, _)| *k))
            .or(self.default_kind)
            .unwrap_or(Kind::Unknown);
        (k, self.reliable && !matches!(k, Kind::Other | Kind::Unknown))
    }

    /// Can share one request with others: VizieR answers for several catalogues at a time.
    pub fn shares(&self) -> bool {
        self.protocol == Protocol::Vizier && self.constraints.is_empty() && self.radius <= 60.0
    }

    /// The same source, ready to cover a field `extent` arcseconds around.
    pub fn widened(&self, extent: f64) -> Self {
        Self {
            max_rows: self.max_rows.max(FIELD_ROWS),
            fast_star_radius: self.fast_star_radius.map(|r| r + extent),
            ..self.clone()
        }
    }

    /// Whether it measures distances well enough to tell a star.
    fn tells_stars(&self) -> bool {
        self.columns.as_ref().is_some_and(|c| c.parallax.is_some() && c.pm_error.is_some())
    }

    /// Whether this source can say that something is of one of these kinds.
    pub fn knows(&self, kinds: &[Kind]) -> bool {
        let star = self.tells_stars().then_some(&Kind::Star);
        let mut known = self.classes.keys().chain(&self.default_kind).chain(star);
        self.reliable && known.any(|k| kinds.iter().any(|f| f.accepts(*k)))
    }

    /// Whether it can ever say what something is.
    pub fn identifies(&self) -> bool {
        let says = |k: &Kind| !matches!(k, Kind::Other | Kind::Unknown);
        self.reliable && (self.tells_stars() || self.classes.keys().chain(&self.default_kind).any(says))
    }

    fn validate(&self) -> Result<(), String> {
        let e = |m: &str| Err(format!("source {}: {m}", self.id));
        if self.urls.is_empty() || self.urls.iter().any(|d| !d.starts_with("https://")) {
            return e("addresses must be https");
        }
        let sql = self.protocol == Protocol::Tap;
        let no_table = self.table.is_empty() && self.protocol != Protocol::Cone;
        if matches!(self.protocol, Protocol::Tap | Protocol::Vizier | Protocol::Cone)
            && (self.columns.is_none() || no_table)
        {
            return e("missing table or columns");
        }
        if let (true, Some(c)) = (sql, &self.columns) {
            let mut names = vec![&c.name, &c.ra, &c.dec, &self.table, &self.frame];
            names.extend(&c.error);
            names.extend([&c.class, &c.pmra, &c.pmdec, &c.epoch, &c.redshift].into_iter().flatten());
            names.extend(c.magnitude.iter().map(|m| &m.column));
            names.extend(c.parallax.iter().chain(&c.pm_error).flatten());
            names.extend(c.shape.names());
            if names.iter().any(|n| !n.chars().all(|c| c.is_ascii_alphanumeric() || "_.".contains(c))) {
                return e("table or column name not allowed");
            }
        }
        if self.heavy && (self.identifies() || self.essential.is_some()) {
            return e("a heavy source is asked last, so it cannot be essential nor identify anything");
        }
        if !(self.radius > 0.0 && self.radius <= 7200.0 && self.error_floor > 0.0) {
            return e("invalid radius or error floor");
        }
        if [CanaryKind::Known, CanaryKind::Empty].iter().any(|k| !self.canaries.iter().any(|c| c.kind == *k)) {
            return e("needs one known and one empty canary");
        }
        Ok(())
    }
}

macro_rules! builtin { ($($n:literal),* $(,)?) => { [$(include_str!(concat!("../sources/", $n, ".toml"))),*] } }
const BUILTIN: &[&str] = &builtin![
    "simbad",
    "ned",
    "tns",
    "skybot",
    "jpl",
    "gaia",
    "gaia_vizier",
    "vsx",
    "gcvs",
    "milliquas",
    "exoplanets",
    "glade",
    "pgc",
    "alerce",
    "panstarrs",
    "sdss",
    "allwise",
    "2mass",
    "skymapper",
    "lamost",
    "akari",
    "erosita",
    "chandra",
    "ztf",
    "euclid",
    "racs",
    "xmm",
    "legacy",
    "delve",
    "sga",
];

/// Row limit when one request covers a whole field.
const FIELD_ROWS: u32 = 10_000;

/// Built-in ones plus those in `~/.config/astrocrab/sources`, which win by `id`.
pub fn load() -> Result<Vec<Source>, String> {
    let mut all: Vec<Source> = vec![];
    let mut add = |text: &str, from: &str| -> Result<(), String> {
        let f: Source = toml::from_str(text).map_err(|e| format!("{from}: {e}"))?;
        f.validate()?;
        match all.iter_mut().find(|x| x.id == f.id) {
            Some(x) => *x = f,
            None => all.push(f),
        }
        Ok(())
    };
    for t in BUILTIN {
        add(t, "built-in source")?;
    }
    let conf = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")));
    if let Some(Ok(d)) = conf.map(|c| std::fs::read_dir(c.join("astrocrab/sources"))) {
        for f in d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")) {
            let t = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            add(&t, &f.display().to_string())?;
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vsx_holds_more_than_stars() {
        let f = load().unwrap().into_iter().find(|f| f.id == "vsx").unwrap();
        for (c, k) in [
            ("RRAB/BL", Kind::Variable),
            ("AGN", Kind::ActiveNucleus),
            ("SN II-L", Kind::Supernova),
            ("SR", Kind::Variable),
        ] {
            assert_eq!(f.classify(Some(c)), (k, true), "{c}");
        }
        assert!(f.knows(&[Kind::Transient]) && !f.knows(&[Kind::Exoplanet]));
    }
}
