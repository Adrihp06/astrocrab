//! Catalogue objects for a field: from the services in one query for the whole field, or from a file that was saved
//! before. Nothing is completed: a value that the catalogue does not give stays missing.
use crate::engine::{Engine, Question};
use crate::geo::{Observatory, Position};
use crate::model::{Kind, clean};
use crate::sources;
use chrono::Utc;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// One object of a catalogue, as the catalogue gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cat {
    pub name: String,
    pub pos: Position,
    pub motion: Option<crate::geo::Motion>,
    pub kind: Option<Kind>,
    /// The class in the words of the service or file
    pub class: Option<String>,
    /// Services, or the file, that gave it
    pub sources: Vec<String>,
    pub magnitude: Option<f64>,
    pub band: Option<String>,
    /// The service or file that gave the magnitude, if it is not the same that gave the object
    pub magnitude_source: Option<String>,
    pub redshift: Option<f64>,
    pub redshift_source: Option<String>,
    /// Published major axis in arcminutes, minor over major, and degrees from north to east
    pub diameter_arcmin: Option<f64>,
    pub axis_ratio: Option<f64>,
    pub angle: Option<f64>,
    /// Position error in arcseconds, 1 sigma, if the catalogue gives it
    pub error_arcsec: Option<f64>,
}

impl Cat {
    pub(crate) fn new(name: String, pos: Position) -> Self {
        Self {
            name,
            pos,
            motion: None,
            kind: None,
            class: None,
            sources: vec![],
            magnitude: None,
            band: None,
            magnitude_source: None,
            redshift: None,
            redshift_source: None,
            diameter_arcmin: None,
            axis_ratio: None,
            angle: None,
            error_arcsec: None,
        }
    }

    /// The object as the JSON of this command keeps it, and reads it back.
    pub fn json(&self) -> Value {
        let mut o = json!({"name": self.name, "ra": self.pos.ra, "dec": self.pos.dec, "sources": self.sources});
        let mut put = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                o[k] = v;
            }
        };
        put("kind", self.kind.and_then(|k| serde_json::to_value(k).ok()));
        put("class", self.class.clone().map(Value::from));
        put("magnitude", self.magnitude.map(Value::from));
        put("band", self.band.clone().map(Value::from));
        put("magnitude_source", self.magnitude_source.clone().map(Value::from));
        put("redshift", self.redshift.map(Value::from));
        put("redshift_source", self.redshift_source.clone().map(Value::from));
        put("diameter_arcmin", self.diameter_arcmin.map(Value::from));
        put("axis_ratio", self.axis_ratio.map(Value::from));
        put("angle_deg", self.angle.map(Value::from));
        put("error_arcsec", self.error_arcsec.map(Value::from));
        put("proper_motion", self.motion.map(|m| json!(m)));
        o
    }
}

/// A record without motion is kept at its catalogue position. An object
/// with known motion needs a dated image for an epoch-specific association.
pub(crate) fn at_epoch(cats: &mut Vec<Cat>, year: Option<f64>) -> Option<Value> {
    let count = cats.iter().filter(|c| c.motion.is_some()).count();
    if count == 0 {
        return None;
    }
    cats.retain_mut(|c| {
        if let Some(m) = c.motion {
            let Some(y) = year else { return false };
            c.pos = m.at(y);
        }
        true
    });
    Some(json!({"year":year,"propagated":if year.is_some(){count}else{0},
        "without_image_epoch":if year.is_none(){count}else{0}, "model":"linear_tangent_plane_mas_yr"}))
}

fn read_motion(v: &Value) -> Result<Option<crate::geo::Motion>, String> {
    let m = &v["proper_motion"];
    if m.is_null() {
        return Ok(None);
    }
    let pos = crate::observations::field_pos(&m["reference"])?;
    crate::geo::Motion::from_columns(pos, number(m, "ref_epoch"), number(m, "pmra"), number(m, "pmdec"))?
        .map(Some)
        .ok_or("missing proper motion values".into())
}

/// What a file gave, and what it did not.
pub struct Loaded {
    pub objects: Vec<Cat>,
    /// (row or position in the file, why) of what was set aside
    pub rejected: Vec<(String, String)>,
    pub format: &'static str,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(clean).filter(|s| !s.is_empty())
}

fn number(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn kind_of(s: &str) -> Option<Kind> {
    serde_json::from_value(Value::from(s.trim().to_lowercase().replace([' ', '_'], "-"))).ok()
}

/// Keep an unfamiliar label (e.g. "G") as catalogue evidence. Treating it
/// as an absent type would silently promote it to a reference position.
fn read_kind(c: &mut Cat, kind: Option<&str>, class: Option<String>) {
    c.class = class;
    c.kind = kind.map(|k| {
        kind_of(k).unwrap_or_else(|| {
            c.class.get_or_insert_with(|| clean(k));
            Kind::Unknown
        })
    });
}

/// One eligibility rule for a star sample, a local WCS check and a plate fit.
/// Missing type in a user-supplied list permits a position, never a classification.
/// A merged list of services cannot establish who supplied the position or error.
pub(crate) fn reference_kind(c: &Cat, reliable: Option<bool>, origin: &str) -> Option<&'static str> {
    if c.sources.len() > 1 || c.error_arcsec.is_some_and(|e| e > 1.) || c.diameter_arcmin.is_some() {
        return None;
    }
    let class = c.class.as_deref().unwrap_or("").trim();
    if matches!(
        class.to_ascii_lowercase().as_str(),
        "g" | "gal" | "galaxy" | "agn" | "active-nucleus" | "qso" | "quasar"
    ) {
        return None;
    }
    let gaia = matches!(c.sources.first().map(String::as_str), Some("gaia" | "gaia_vizier"));
    match c.kind {
        Some(Kind::Star | Kind::Variable) if reliable != Some(false) => {
            Some(if reliable == Some(true) { "classified_star" } else { "declared_star" })
        }
        None | Some(Kind::Unknown)
            if gaia
                && (class.is_empty() || class.eq_ignore_ascii_case("unknown"))
                && c.error_arcsec.is_some_and(|e| e <= 0.2)
                && c.magnitude.is_some()
                && c.magnitude_source.as_ref().is_none_or(|src| Some(src) == c.sources.first()) =>
        {
            Some("gaia_position_only")
        }
        None if !gaia && reliable.is_none() && class.is_empty() && matches!(origin, "CSV" | "annotate JSON") => {
            Some("local_position_only")
        }
        _ => None,
    }
}

/// For a replay, find the original source of a position, never the outer JSON
/// wrapper or a flag attached by a previous selection.
fn eligible(c: &Cat, row: &Value, format: &str, catalogue: &Value) -> bool {
    let origin = if matches!(format, "field JSON" | "field stars JSON") {
        let Some(id) = row["service_id"].as_u64().and_then(|id| id.checked_sub(1)) else { return false };
        let service = &catalogue["services"][id as usize];
        if service["source"] != row["source"] || row["source"].as_str() != c.sources.first().map(String::as_str) {
            return false;
        }
        service["inputs"][0]["format"].as_str().unwrap_or("")
    } else {
        format
    };
    reference_kind(c, row["reliable"].as_bool(), origin).is_some()
}

/// An object of the JSON of `astrocrab region --json`.
pub(crate) fn from_region(o: &Value) -> Result<Cat, String> {
    let name = text(o, "name").ok_or("no name")?;
    let (ra, dec) = (number(&o["position"], "ra"), number(&o["position"], "dec"));
    let pos = Position::new(ra.ok_or("no ra")?, dec.ok_or("no dec")?)?;
    let mut c = Cat::new(name, pos);
    c.motion = read_motion(o)?;
    read_kind(&mut c, text(o, "kind").as_deref(), text(o, "class"));
    c.sources = o["sources"].as_array().into_iter().flatten().filter_map(Value::as_str).map(clean).collect();
    if let Some(z) = number(&o["redshift"], "value") {
        c.redshift = Some(z);
        c.redshift_source = text(&o["redshift"], "source");
    }
    if let Some(m) = number(&o["magnitude"]["value"], "value") {
        c.magnitude = Some(m);
        c.band = text(&o["magnitude"]["value"], "band");
        c.magnitude_source = text(&o["magnitude"], "source");
    }
    let outline = &o["outline"]["value"];
    c.diameter_arcmin = number(outline, "diameter_arcmin").filter(|d| *d > 0.0);
    c.axis_ratio = number(outline, "axis_ratio").filter(|q| *q > 0.0 && *q <= 1.0);
    c.angle = number(outline, "angle");
    Ok(c)
}

/// An object of the JSON that this command writes.
pub(crate) fn from_annotate(o: &Value) -> Result<Cat, String> {
    let name = text(o, "name").ok_or("no name")?;
    let pos = Position::new(number(o, "ra").ok_or("no ra")?, number(o, "dec").ok_or("no dec")?)?;
    let mut c = Cat::new(name, pos);
    c.motion = read_motion(o)?;
    read_kind(&mut c, text(o, "kind").as_deref(), text(o, "class"));
    c.sources = o["sources"].as_array().into_iter().flatten().filter_map(Value::as_str).map(clean).collect();
    c.magnitude = number(o, "magnitude");
    c.band = text(o, "band");
    c.magnitude_source = text(o, "magnitude_source");
    c.redshift = number(o, "redshift");
    c.redshift_source = text(o, "redshift_source");
    c.diameter_arcmin = number(o, "diameter_arcmin").filter(|d| *d > 0.0);
    c.axis_ratio = number(o, "axis_ratio").filter(|q| *q > 0.0 && *q <= 1.0);
    c.angle = number(o, "angle_deg");
    c.error_arcsec = number(o, "error_arcsec").filter(|e| *e >= 0.0);
    Ok(c)
}

type Rejected = Vec<(String, String)>;
type Parser = fn(&Value) -> Result<Cat, String>;

/// Where the columns of a catalogue CSV are.
pub(crate) struct Columns {
    ra: usize,
    dec: usize,
    name: Option<usize>,
    kind: Option<usize>,
    class: Option<usize>,
    mag: Option<usize>,
    band: Option<usize>,
    z: Option<usize>,
    diameter: Option<usize>,
    ratio: Option<usize>,
    angle: Option<usize>,
    error: Option<usize>,
    source: Option<usize>,
    ref_epoch: Option<usize>,
    pmra: Option<usize>,
    pmdec: Option<usize>,
}

impl Columns {
    pub(crate) fn of(head: &[String]) -> Result<Self, String> {
        let find = |names: &[&str]| head.iter().position(|h| names.contains(&h.as_str()));
        let (Some(ra), Some(dec)) = (find(&["ra", "ra_deg"]), find(&["dec", "dec_deg"])) else {
            return Err("a catalogue CSV needs the columns ra and dec, in decimal degrees".into());
        };
        Ok(Self {
            ra,
            dec,
            name: find(&["name", "id"]),
            kind: find(&["kind"]),
            class: find(&["class", "type", "otype"]),
            mag: find(&["mag", "magnitude"]),
            band: find(&["band", "filter"]),
            z: find(&["z", "redshift"]),
            diameter: find(&["diameter", "diameter_arcmin"]),
            ratio: find(&["axis_ratio", "b/a"]),
            angle: find(&["angle", "angle_deg", "pa"]),
            error: find(&["error_arcsec", "pos_error_arcsec"]),
            source: find(&["source", "sources"]),
            ref_epoch: find(&["ref_epoch", "epoch_year", "epoch"]),
            pmra: find(&["pmra", "pm_ra_cosdec_mas_yr", "pmra_mas_yr"]),
            pmdec: find(&["pmdec", "pm_dec_mas_yr", "pmdec_mas_yr"]),
        })
    }

    /// What `object` checks of one row, without making the object: its right ascension and declination
    fn check<'a>(&self, get: impl Fn(usize) -> Option<&'a str>) -> Result<(f64, f64), String> {
        let cell = |i: Option<usize>| {
            i.and_then(&get).map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("nan"))
        };
        let num = |i: Option<usize>, what: &str| -> Result<Option<f64>, String> {
            match cell(i) {
                None => Ok(None),
                Some(s) => {
                    s.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or(format!("{what} is not a number"))
                }
            }
        };
        let quick = |i: usize, what: &str| -> Result<f64, String> {
            match cell(Some(i)) {
                None => Err(format!("no {what}")),
                Some(s) => decimal(s).filter(|v| v.is_finite()).ok_or(format!("{what} is not a number")),
            }
        };
        let (a, d) = (quick(self.ra, "ra")?, quick(self.dec, "dec")?);
        Position::new(a, d)?;
        for (i, what) in [
            (self.mag, "mag"),
            (self.z, "z"),
            (self.diameter, "diameter"),
            (self.ratio, "axis_ratio"),
            (self.angle, "angle"),
            (self.error, "error_arcsec"),
        ] {
            num(i, what)?;
        }
        Ok((a, d))
    }

    /// The object of one row, `get` giving the text of each column. `n` is the number of the row, counted from 1.
    pub(crate) fn object<'a>(&self, get: impl Fn(usize) -> Option<&'a str>, n: usize) -> Result<Cat, String> {
        let cell = |i: Option<usize>| {
            i.and_then(&get).map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("nan"))
        };
        let num = |i: Option<usize>, what: &str| -> Result<Option<f64>, String> {
            match cell(i) {
                None => Ok(None),
                Some(s) => {
                    s.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or(format!("{what} is not a number"))
                }
            }
        };
        let (a, d) = (num(Some(self.ra), "ra")?.ok_or("no ra")?, num(Some(self.dec), "dec")?.ok_or("no dec")?);
        let pos = Position::new(a, d)?;
        let label = cell(self.name).map(clean).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("row {n}"));
        let mut c = Cat::new(label, pos);
        if self.pmra.is_some() || self.pmdec.is_some() {
            c.motion = crate::geo::Motion::from_columns(
                pos,
                num(self.ref_epoch, "ref_epoch")?,
                num(self.pmra, "pmra")?,
                num(self.pmdec, "pmdec")?,
            )?;
        }
        // `kind` is Astrocrab's word; `type` is also what Siril calls its column, and is kept as the class.
        read_kind(&mut c, cell(self.kind), cell(self.class).map(clean));
        if c.kind.is_none() {
            c.kind = cell(self.class).and_then(kind_of);
        }
        c.magnitude = num(self.mag, "mag")?;
        c.band = cell(self.band).map(clean);
        c.redshift = num(self.z, "z")?;
        c.diameter_arcmin = num(self.diameter, "diameter")?.filter(|d| *d > 0.0);
        c.axis_ratio = num(self.ratio, "axis_ratio")?.filter(|q| *q > 0.0 && *q <= 1.0);
        c.angle = num(self.angle, "angle")?;
        c.error_arcsec = num(self.error, "error_arcsec")?.filter(|e| *e >= 0.0);
        c.sources = cell(self.source).map(|s| vec![clean(s)]).unwrap_or_default();
        if c.magnitude.is_some() {
            c.magnitude_source = c.sources.first().cloned();
        }
        if c.redshift.is_some() {
            c.redshift_source = c.sources.first().cloned();
        }
        Ok(c)
    }
}

fn csv_objects(text: &str, threads: usize) -> Result<(Vec<Cat>, Rejected), String> {
    if !text.contains('"') {
        return plain_csv_objects(text, threads);
    }
    let mut reader = csv::ReaderBuilder::new().comment(Some(b'#')).flexible(true).from_reader(text.as_bytes());
    let head: Vec<String> =
        reader.headers().map_err(|e| e.to_string())?.iter().map(|h| h.trim().to_lowercase()).collect();
    let cols = Columns::of(&head)?;
    let (mut out, mut rejected) = (vec![], vec![]);
    let (mut r, mut n) = (csv::StringRecord::new(), 0usize);
    loop {
        match reader.read_record(&mut r) {
            Ok(false) => break,
            Ok(true) => n += 1,
            Err(e) => {
                n += 1;
                rejected.push((format!("row {n}"), e.to_string()));
                continue;
            }
        }
        match cols.object(|i| r.get(i), n) {
            Ok(c) => out.push(c),
            Err(e) => rejected.push((format!("row {n}"), e)),
        }
    }
    Ok((out, rejected))
}

/// The same for a file with no quotes at all, which is most of them: a line is a row, so the lines are read by several
/// threads. The rows, their numbers and what is set aside are those of the reader above.
fn plain_csv_objects(text: &str, threads: usize) -> Result<(Vec<Cat>, Rejected), String> {
    let mut lines =
        text.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
    let head: Vec<String> =
        lines.next().ok_or("the file is empty")?.split(',').map(|h| h.trim().to_lowercase()).collect();
    let cols = Columns::of(&head)?;
    let rows: Vec<&str> = lines.collect();
    let share = rows.len().div_ceil(threads.max(1)).max(4096);
    let parts: Vec<(Vec<Cat>, Rejected)> = std::thread::scope(|scope| {
        let workers: Vec<_> = rows
            .chunks(share)
            .enumerate()
            .map(|(k, chunk)| {
                let cols = &cols;
                scope.spawn(move || {
                    let (mut out, mut rejected) = (Vec::with_capacity(chunk.len()), vec![]);
                    let mut fields: Vec<&str> = vec![];
                    for (i, line) in chunk.iter().enumerate() {
                        let n = k * share + i + 1;
                        fields.clear();
                        fields.extend(line.split(','));
                        match cols.object(|c| fields.get(c).copied(), n) {
                            Ok(c) => out.push(c),
                            Err(e) => rejected.push((format!("row {n}"), e)),
                        }
                    }
                    (out, rejected)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap_or_default()).collect()
    });
    let (mut out, mut rejected) = (Vec::with_capacity(rows.len()), vec![]);
    for (o, r) in parts {
        out.extend(o);
        rejected.extend(r);
    }
    Ok((out, rejected))
}

/// Reads a catalogue file: the JSON of `region --json` or of `annotate --report`, or a CSV with ra and dec.
pub fn load(path: &Path, threads: usize) -> Result<Loaded, String> {
    read_catalogue(path, threads, false, None).map(|(loaded, _)| loaded)
}

/// Return the reference candidates and the number of valid rows before the cut.
pub(crate) fn load_references(path: &Path, threads: usize) -> Result<(Loaded, usize), String> {
    read_catalogue(path, threads, true, None)
}

pub(super) fn load_saved(path: &Path, threads: usize, hash: bool) -> Result<(Loaded, super::saved::Saved), String> {
    let mut saved = super::saved::Saved::default();
    let (loaded, _) = read_catalogue(path, threads, false, Some((&mut saved, hash)))?;
    Ok((loaded, saved))
}

fn read_catalogue(
    path: &Path,
    threads: usize,
    references: bool,
    saved: Option<(&mut super::saved::Saved, bool)>,
) -> Result<(Loaded, usize), String> {
    let mut skipped = 0;
    let place = |e: String| format!("{}: {e}", path.display());
    let raw = std::fs::read(path).map_err(|e| place(e.to_string()))?;
    if raw.len() > 400 << 20 {
        return Err(place("the file is larger than 400 MB".into()));
    }
    let mut saved = saved.map(|(saved, hash)| {
        if hash {
            use aws_lc_rs::digest::{SHA256, digest};
            saved.sha256 = Some(digest(&SHA256, &raw).as_ref().iter().map(|b| format!("{b:02x}")).collect());
        }
        saved
    });
    let text = String::from_utf8(raw).map_err(|_| place("the file is not UTF-8 text".into()))?;
    let label = clean(&path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()));
    let (mut objects, rejected, format) = if text.trim_start().starts_with('{') {
        let v: Value = serde_json::from_str(&text).map_err(|e| place(format!("not valid JSON: {e}")))?;
        let (list, parse, format): (&Value, Parser, &'static str) = if v["schema"] == "astrocrab.annotate" {
            if v["version"] != 1 {
                return Err(place(format!("annotate JSON version {} is not the one this program reads", v["version"])));
            }
            (&v["catalogue"]["objects"], from_annotate, "annotate JSON")
        } else if matches!(v["schema"].as_str(), Some("astrocrab.field" | "astrocrab.field.catalogue")) {
            if v["version"] != 1 || !v["catalogue"]["objects"].is_array() {
                return Err(place("unsupported or missing field catalogue".into()));
            }
            let format = if v["catalogue"]["selection"]["mode"] == "astrometric_references" {
                "field stars JSON"
            } else {
                "field JSON"
            };
            (&v["catalogue"]["objects"], from_annotate, format)
        } else if v["objects"].is_array() && v.get("radius_arcsec").is_some() {
            (&v["objects"], from_region, "region JSON")
        } else {
            return Err(place(
                "not the JSON of `astrocrab region --json`, `astrocrab annotate` or `astrocrab field`".into(),
            ));
        };
        if let Some(s) = saved.as_deref_mut() {
            s.read(&v, format);
        }
        let (mut out, mut bad) = (vec![], vec![]);
        for (n, o) in list.as_array().into_iter().flatten().enumerate() {
            match parse(o) {
                Ok(c) if references && !eligible(&c, o, format, &v["catalogue"]) => skipped += 1,
                Ok(c) => {
                    if let Some(s) = saved.as_deref_mut() {
                        s.push(o, format);
                    }
                    out.push(c)
                }
                Err(e) => bad.push((format!("object {}", n + 1), e)),
            }
        }
        (out, bad, format)
    } else {
        let (o, r) = csv_objects(&text, threads).map_err(place)?;
        (o, r, "CSV")
    };
    let total = skipped + objects.len();
    if references && format == "CSV" {
        objects.retain(|c| reference_kind(c, None, format).is_some());
    }
    if total == 0 && !rejected.is_empty() {
        return Err(place(format!("no usable object; first problem: {} {}", rejected[0].0, rejected[0].1)));
    }
    for c in &mut objects {
        if c.sources.is_empty() {
            c.sources.push(format!("file {label}"));
        }
    }
    Ok((Loaded { objects, rejected, format }, total))
}

/// What the services said about a field.
pub struct Asked {
    pub objects: Vec<Cat>,
    pub asked: Vec<String>,
    /// (service, reason): the list is incomplete if there is any
    pub failed: Vec<(String, String)>,
    pub replaced: Vec<(String, String)>,
}

/// One question for the whole field: a circle around `centre` that holds it, to every service that knows these kinds.
pub fn ask(centre: Position, radius_arcsec: f64, kinds: &[Kind]) -> Result<Asked, String> {
    // Without a date: the Solar System services are not asked, and annotate does not list those objects.
    let all = crate::identify::services(sources::load()?, false);
    let engine = Arc::new(Engine::new(false)?);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    Ok(runtime.block_on(ask_with(engine, all, centre, radius_arcsec, kinds)))
}

/// The same with the engine and the services given: for tests that ask nobody on the network.
pub async fn ask_with(
    engine: Arc<Engine>,
    all: Vec<sources::Source>,
    centre: Position,
    radius_arcsec: f64,
    kinds: &[Kind],
) -> Asked {
    let question = Question { pos: centre, error: 1.0, date: Utc::now(), observatory: Observatory::EARTH_CENTRE };
    engine.recall_down();
    let r = engine.clone().region(all, question, radius_arcsec, kinds.to_vec()).await;
    engine.save_down();
    let mut objects = vec![];
    for f in r.objects {
        let mut c = Cat::new(clean(&f.name), f.position);
        c.motion = f.proper_motion;
        c.kind = Some(f.kind);
        c.class = f.class.as_deref().map(clean);
        c.sources = f.sources;
        if let Some(z) = f.redshift {
            c.redshift = Some(z.value);
            c.redshift_source = Some(z.source);
        }
        if let Some(m) = f.magnitude {
            c.magnitude = Some(m.value.value);
            c.band = Some(clean(&m.value.band));
            c.magnitude_source = Some(m.source);
        }
        if let Some(o) = f.outline {
            c.diameter_arcmin = o.value.diameter_arcmin;
            c.axis_ratio = o.value.axis_ratio;
            c.angle = o.value.angle;
        }
        objects.push(c);
    }
    Asked {
        objects,
        asked: r.asked,
        failed: r.failed.into_iter().map(|(s, why)| (s, clean(&why))).collect(),
        replaced: r.replaced.into_iter().collect(),
    }
}

/// What a thread read of its share of a file: the rows, those it refused (by number in the share) and how many rows it saw
type Share = (Vec<Item>, Vec<(u32, String)>, usize);

/// The number of a plain decimal text (`-12.3456`), as `str::parse` gives it, a little faster: up to 15 digits of mantissa
/// are exact in a double and a division by a power of ten that is exact is rounded as the parse does. Anything else
/// (an exponent, `inf`, more digits) is left to `str::parse`.
fn decimal(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let (neg, rest) = match b.first()? {
        b'-' => (true, &b[1..]),
        b'+' => (false, &b[1..]),
        _ => (false, b),
    };
    let (mut mantissa, mut digits, mut scale, mut dot) = (0u64, 0u32, 0u32, false);
    for c in rest {
        match c {
            b'0'..=b'9' => {
                mantissa = mantissa * 10 + u64::from(c - b'0');
                digits += 1;
                scale += u32::from(dot);
            }
            b'.' if !dot => dot = true,
            _ => return s.parse().ok(),
        }
        if digits > 15 {
            return s.parse().ok();
        }
    }
    if digits == 0 {
        return s.parse().ok();
    }
    const TEN: [f64; 16] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];
    let v = mantissa as f64 / TEN[scale as usize];
    Some(if neg { -v } else { v })
}

/// One row of a catalogue CSV that is kept as text: where it is, and its place in the sky.
#[derive(Clone, Copy)]
pub struct Item {
    pub ra: f64,
    pub dec: f64,
    /// Byte of the text where its line begins, and its number among the rows of the file (from 1)
    pub offset: u32,
    pub row: u32,
}

/// A catalogue CSV read for what can be told without making every object: each row is checked as `load` checks it, and its
/// place in the sky is kept, but the object is made only of the rows that are asked for. Same rows, same refusals.
pub struct Lite {
    pub items: Vec<Item>,
    pub rejected: Rejected,
    text: String,
    cols: Columns,
    label: String,
}

impl Lite {
    fn line(&self, k: usize) -> &str {
        let from = self.items[k].offset as usize;
        let rest = &self.text[from..];
        rest.split('\n').next().unwrap_or("").trim_end_matches('\r')
    }

    pub fn name(&self, k: usize) -> String {
        let fields: Vec<&str> = self.line(k).split(',').collect();
        let named = self
            .cols
            .name
            .and_then(|c| fields.get(c))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("nan"));
        named.map(clean).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("row {}", self.items[k].row))
    }

    /// The object of the row, as `load` makes it
    pub fn cat(&self, k: usize) -> Cat {
        let fields: Vec<&str> = self.line(k).split(',').collect();
        let mut c =
            self.cols.object(|c| fields.get(c).copied(), self.items[k].row as usize).expect("the row was checked");
        if c.sources.is_empty() {
            c.sources.push(format!("file {}", self.label));
        }
        c
    }
}

/// Reads a catalogue CSV into a `Lite`, or `None` if the file is not a plain CSV (it is JSON, or has quoted cells), in
/// which case `load` is the way.
pub fn load_lite(path: &Path, threads: usize) -> Result<Option<Lite>, String> {
    let place = |e: String| format!("{}: {e}", path.display());
    let raw = std::fs::read(path).map_err(|e| place(e.to_string()))?;
    if raw.len() > 400 << 20 {
        return Err(place("the file is larger than 400 MB".into()));
    }
    let text = String::from_utf8(raw).map_err(|_| place("the file is not UTF-8 text".into()))?;
    if text.trim_start().starts_with('{') || text.contains('"') {
        return Ok(None);
    }
    let label = clean(&path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()));
    // The header is the first line that is not empty and not a comment
    let (mut at, mut head) = (0, None);
    for line in text.split_inclusive('\n') {
        let l = line.trim_end_matches(['\n', '\r']);
        at += line.len();
        if !l.trim().is_empty() && !l.starts_with('#') {
            head = Some(l.split(',').map(|h| h.trim().to_lowercase()).collect::<Vec<_>>());
            break;
        }
    }
    let head = head.ok_or_else(|| place("the file is empty".into()))?;
    let cols = Columns::of(&head).map_err(place)?;
    // Motion changes the sky index before pairing. Use the complete rows.
    if cols.pmra.is_some() || cols.pmdec.is_some() {
        return Ok(None);
    }
    let body = &text[at..];
    // Shares of whole lines, one for each thread
    let mut cuts = vec![0usize];
    let share = body.len().div_ceil(threads.max(1)).max(1 << 16);
    while *cuts.last().unwrap() + share < body.len() {
        let from = cuts.last().unwrap() + share;
        let to = body[from..].find('\n').map_or(body.len(), |i| from + i + 1);
        cuts.push(to);
    }
    cuts.push(body.len());
    cuts.dedup();
    let width = [cols.ra, cols.dec]
        .into_iter()
        .chain([cols.mag, cols.z, cols.diameter, cols.ratio, cols.angle, cols.error].into_iter().flatten())
        .max()
        .unwrap_or(0);
    // Nothing but the position to check in a row
    let plain = [cols.mag, cols.z, cols.diameter, cols.ratio, cols.angle, cols.error].iter().all(Option::is_none);
    let parts: Vec<Share> = std::thread::scope(|scope| {
        let workers: Vec<_> = cuts
            .windows(2)
            .map(|w| {
                let (cols, text, base, plain) = (&cols, &body[w[0]..w[1]], at + w[0], plain);
                scope.spawn(move || {
                    let (mut items, mut rejected, mut rows) = (Vec::with_capacity(text.len() / 24), vec![], 0usize);
                    let mut offset = base;
                    let mut fields: Vec<&str> = Vec::with_capacity(width + 1);
                    for line in text.split_inclusive('\n') {
                        let here = offset;
                        offset += line.len();
                        let l = line.strip_suffix('\n').unwrap_or(line);
                        let l = l.strip_suffix('\r').unwrap_or(l);
                        if l.starts_with('#') || l.trim().is_empty() {
                            continue;
                        }
                        rows += 1;
                        if plain {
                            // The two numbers that every row has, and nothing else to check: the usual file
                            let (mut a, mut d) = (None, None);
                            for (k, f) in l.split(',').enumerate() {
                                if k == cols.ra {
                                    a = Some(f);
                                }
                                if k == cols.dec {
                                    d = Some(f);
                                }
                                if k >= width {
                                    break;
                                }
                            }
                            let number = |f: Option<&str>| f.and_then(|f| decimal(f.trim())).filter(|v| v.is_finite());
                            if let (Some(ra), Some(dec)) = (number(a), number(d))
                                && Position::new(ra, dec).is_ok()
                            {
                                items.push(Item { ra, dec, offset: here as u32, row: rows as u32 });
                                continue;
                            }
                        }
                        // The way that says what is wrong with a row
                        fields.clear();
                        fields.extend(l.split(',').take(width + 1));
                        match cols.check(|c| fields.get(c).copied()) {
                            Ok((ra, dec)) => items.push(Item { ra, dec, offset: here as u32, row: rows as u32 }),
                            Err(e) => rejected.push((rows as u32, e)),
                        }
                    }
                    (items, rejected, rows)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap_or_default()).collect()
    });
    let (mut items, mut rejected, mut before) =
        (Vec::with_capacity(parts.iter().map(|p| p.0.len()).sum()), vec![], 0usize);
    for (it, rej, rows) in parts {
        items.extend(it.into_iter().map(|i| Item { row: i.row + before as u32, ..i }));
        rejected.extend(rej.into_iter().map(|(n, e)| (format!("row {}", n as usize + before), e)));
        before += rows;
    }
    if items.is_empty() && !rejected.is_empty() {
        return Err(place(format!("no usable object; first problem: {} {}", rejected[0].0, rejected[0].1)));
    }
    Ok(Some(Lite { items, rejected, text, cols, label }))
}

#[cfg(test)]
mod tests {
    use super::decimal;

    /// The fast reading is the reading of `str::parse`, bit for bit, or leaves it to it
    #[test]
    fn a_plain_decimal_is_read_as_the_standard_parse_reads_it() {
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            seed >> 11
        };
        let mut texts: Vec<String> = [
            "0",
            "-0",
            "+0.5",
            ".5",
            "5.",
            "-.25",
            "150.10112660",
            "359.99999999",
            "1e5",
            "1.5E-3",
            "inf",
            "nan",
            "",
            ".",
            "-",
            "+",
            "1.2.3",
            "12a",
            "0.1",
            "123456789012345",
            "1234567890123456",
            "0.000000000000001",
            "0.0000000000000001",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for _ in 0..20000 {
            let (whole, frac, digits) = (next() % 400, next() % 10u64.pow(15), 1 + next() % 15);
            let f = format!("{:0width$}", frac % 10u64.pow(digits as u32), width = digits as usize);
            texts.push(format!("{}{whole}.{f}", if next() % 2 == 0 { "-" } else { "" }));
        }
        for t in texts {
            let (mine, std) = (decimal(&t), t.parse::<f64>().ok());
            assert_eq!(mine.map(f64::to_bits), std.map(f64::to_bits), "{t:?}");
        }
    }
}
