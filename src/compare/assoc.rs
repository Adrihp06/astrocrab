//! Catalogue objects at the place of a residual. An association is a coincidence of positions with an object that a
//! file or a service lists, with its citation; it is not an explanation, and it does not remove the residual.
use crate::annotate::{self, Cat};
use crate::geo::Position;
use crate::model::Kind;
use serde_json::{Value, json};
use std::path::PathBuf;

pub struct Catalogue {
    pub objects: Vec<Cat>,
    /// Files read and services asked, by name
    pub from: Vec<String>,
    /// Services that did not answer, with the reason
    pub failed: Vec<(String, String)>,
    pub online: bool,
    /// The circle that the online question covered, if any
    pub query: Option<(Position, f64)>,
    pub notes: Vec<String>,
}

impl Catalogue {
    pub fn none() -> Self {
        Self { objects: vec![], from: vec![], failed: vec![], online: false, query: None, notes: vec![] }
    }

    pub fn asked(&self) -> bool {
        !self.from.is_empty() || self.online
    }

    /// `not_asked`, `complete` (everything that was asked answered) or `incomplete`.
    pub fn status(&self) -> &'static str {
        if !self.asked() {
            "not_asked"
        } else if self.failed.is_empty() {
            "complete"
        } else {
            "incomplete"
        }
    }
}

pub fn load(files: &[PathBuf], online: Option<(Position, f64)>, threads: usize) -> Result<Catalogue, String> {
    let mut c = Catalogue::none();
    for f in files {
        let l = annotate::load_catalogue(f, threads)?;
        let label = f.file_name().map_or(f.display().to_string(), |n| n.to_string_lossy().into_owned());
        c.from.push(format!("file {} ({}, {} objects)", crate::model::clean(&label), l.format, l.objects.len()));
        if !l.rejected.is_empty() {
            c.notes.push(format!("{}: {} rows could not be read and were left out", label, l.rejected.len()));
        }
        c.objects.extend(l.objects);
    }
    if let Some((centre, radius)) = online {
        c.online = true;
        match annotate::ask_services(centre, radius, &[Kind::Star, Kind::Galaxy, Kind::Transient]) {
            Ok(a) => {
                c.query = Some((centre, radius));
                c.from.extend(a.asked.iter().map(|s| format!("service {s}")));
                c.failed.extend(a.failed.iter().cloned());
                c.objects.extend(a.objects);
            }
            Err(e) => c.failed.push(("all services".into(), e)),
        }
    }
    Ok(c)
}

/// What one candidate has at its place.
pub struct Found<'a> {
    pub cat: &'a Cat,
    pub separation: f64,
    /// Inside the published extent of the object, if it has one
    pub inside_extent: bool,
}

pub fn near<'a>(c: &'a Catalogue, p: &Position, radius: f64) -> Vec<Found<'a>> {
    let mut v: Vec<Found> = c
        .objects
        .iter()
        .filter_map(|o| {
            let sep = o.pos.separation(p);
            let extent = o.diameter_arcmin.map(|d| d * 60.0 / 2.0);
            let inside = extent.is_some_and(|r| sep <= r);
            (sep <= radius || inside).then_some(Found { cat: o, separation: sep, inside_extent: inside })
        })
        .collect();
    v.sort_by(|a, b| a.separation.total_cmp(&b.separation));
    v.truncate(8);
    v
}

/// What the catalogues say about a candidate, in words that never say "new" or "confirmed".
pub fn status(c: &Catalogue, covered: bool, found: &[Found]) -> &'static str {
    if !c.asked() {
        "not_asked"
    } else if !covered {
        "outside_the_area_asked"
    } else if !found.is_empty() {
        "associated"
    } else if c.failed.is_empty() {
        "no_object_within_radius_in_the_catalogues_asked"
    } else {
        "unknown_some_catalogues_did_not_answer"
    }
}

pub fn covered(c: &Catalogue, p: &Position) -> bool {
    match c.query {
        Some((centre, radius)) => centre.separation(p) <= radius || !c.online,
        None => true,
    }
}

pub fn json_found(f: &Found) -> Value {
    let c = f.cat;
    let mut v = json!({
        "name": crate::model::clean(&c.name), "separation_arcsec": f.separation, "ra": c.pos.ra, "dec": c.pos.dec,
        "sources": c.sources, "inside_published_extent": f.inside_extent,
    });
    let o = v.as_object_mut().unwrap();
    if let Some(m) = c.motion {
        o.insert("proper_motion".into(), json!(m));
    }
    if let Some(k) = c.kind {
        o.insert("kind".into(), json!(format!("{k:?}")));
    }
    if let Some(k) = &c.class {
        o.insert("class".into(), json!(k));
    }
    if let Some(m) = c.magnitude {
        o.insert("magnitude".into(), json!(m));
        o.insert("magnitude_band".into(), json!(c.band));
        o.insert("magnitude_source".into(), json!(c.magnitude_source));
    }
    if let Some(z) = c.redshift {
        o.insert("redshift".into(), json!(z));
    }
    v
}
