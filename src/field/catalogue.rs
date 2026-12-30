//! A record belongs to exactly one evidence stream. Keep the original
//! catalogue coordinates separate from their projection on this image.
use super::{Cone, Options};
use crate::{annotate::Cat, fits, geo::Position, model::clean};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Ok,
    Empty,
    Partial,
    Failed,
    Truncated,
    NotAsked,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Input {
    pub file: String,
    pub format: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Service {
    pub id: usize,
    pub source: String,
    pub title: String,
    pub status: Status,
    pub reason: Option<String>,
    pub query: Option<Cone>,
    pub coverage: String,
    pub records: usize,
    pub received: usize,
    pub rejected: usize,
    pub outside: usize,
    #[serde(default)]
    pub withheld: usize,
    #[serde(default)]
    pub summary_only: bool,
    pub columns: Vec<Value>,
    pub inputs: Vec<Input>,
    pub table: Option<String>,
    pub queried_utc: Option<String>,
    pub response_sha256: Option<String>,
    pub error_floor_arcsec: Option<f64>,
    pub all_sky: Option<bool>,
    pub row_limit: Option<usize>,
    pub limitations: Vec<String>,
    pub clipped: bool,
    pub backup_of: Option<String>,
}

impl Service {
    pub fn new(source: String, title: String, query: Option<Cone>) -> Self {
        Self {
            id: 0,
            source,
            title,
            query,
            coverage: "unknown".into(),
            status: Status::Ok,
            reason: None,
            records: 0,
            received: 0,
            rejected: 0,
            outside: 0,
            withheld: 0,
            summary_only: false,
            columns: vec![],
            inputs: vec![],
            table: None,
            queried_utc: None,
            response_sha256: None,
            error_floor_arcsec: None,
            all_sky: None,
            row_limit: None,
            limitations: vec![],
            clipped: false,
            backup_of: None,
        }
    }

    pub fn answered(&self) -> bool {
        matches!(self.status, Status::Ok | Status::Empty)
            || (self.records > 0 && matches!(self.status, Status::Partial | Status::Truncated))
    }

    pub fn gap(&self) -> bool {
        matches!(self.status, Status::Partial | Status::Failed | Status::Truncated)
            || self.status == Status::NotAsked && self.backup_of.is_none()
            || self.answered() && matches!(self.coverage.as_str(), "outside" | "partial")
    }

    pub fn searchable(&self) -> bool {
        self.answered() && (self.records == 0 || self.withheld < self.records)
    }
}

fn flatten<S: Serializer>(cat: &Cat, s: S) -> Result<S::Ok, S::Error> {
    cat.json().serialize(s)
}

#[derive(Debug, Serialize, Clone)]
pub(super) struct Record {
    pub id: usize,
    pub service_id: usize,
    pub source: String,
    pub title: String,
    pub row: usize,
    #[serde(flatten, serialize_with = "flatten")]
    pub cat: Cat,
    pub reliable: Option<bool>,
    pub date: Option<String>,
    pub data: Vec<String>,
    pub url: Option<String>,
    pub url_kind: Option<String>,
    pub match_ra: Option<f64>,
    pub match_dec: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub in_frame: Option<bool>,
    pub flags: Vec<String>,
    pub detection_ids: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_from: Option<usize>,
}

impl Record {
    pub fn new(cat: Cat, row: usize, data: Vec<String>) -> Self {
        Self {
            id: 0,
            service_id: 0,
            source: String::new(),
            title: String::new(),
            row,
            cat,
            reliable: None,
            date: None,
            data,
            url: None,
            url_kind: None,
            match_ra: None,
            match_dec: None,
            x: None,
            y: None,
            in_frame: None,
            flags: vec![],
            detection_ids: vec![],
            selected_from: None,
        }
    }

    pub fn position(&self) -> Option<Position> {
        Some(Position { ra: self.match_ra?, dec: self.match_dec? })
    }

    fn project(&mut self, im: &fits::Image, epoch: Option<f64>) {
        let pos = match (self.cat.motion, epoch) {
            (Some(m), Some(t)) => m.at(t),
            (Some(_), None) => {
                self.flags.push("missing_image_epoch".into());
                return;
            }
            _ => self.cat.pos,
        };
        self.match_ra = Some(pos.ra);
        self.match_dec = Some(pos.dec);
        self.in_frame = Some(false);
        if let Some((x, y)) = im.sky().to_pixel(pos.ra, pos.dec).filter(|(x, y)| x.is_finite() && y.is_finite()) {
            self.x = Some(x);
            self.y = Some(y);
            self.in_frame = Some((0.5..im.width + 0.5).contains(&x) && (0.5..im.height + 0.5).contains(&y));
        } else {
            self.flags.push("no_inverse_wcs".into());
        }
    }

    fn link(&mut self) {
        // Never follow a URL in an input file. Rebuild only project links
        // from the service code, checked name and numeric position.
        let m = json!({"name":self.cat.name,"source":self.source,"position":self.cat.pos});
        if let Some(link) = crate::report::links(None, &[m]).first() {
            self.url = link["url"].as_str().map(String::from);
            self.url_kind = link["kind"].as_str().map(String::from);
        }
    }
}

#[derive(Serialize)]
pub(super) struct Catalogue {
    pub mode: &'static str,
    pub complete: bool,
    pub services: Vec<Service>,
    pub objects: Vec<Record>,
    pub rejected: Vec<Value>,
    pub selection: Option<Value>,
}

impl Catalogue {
    pub fn new(o: &Options) -> Self {
        let mode = match (o.online, o.catalogue.is_empty()) {
            (true, true) => "online",
            (true, false) => "online_and_files",
            (false, true) => "offline",
            (false, false) => "files",
        };
        Self { mode, complete: false, services: vec![], objects: vec![], rejected: vec![], selection: None }
    }

    pub fn add_service(&mut self, mut s: Service) -> usize {
        let index = self.services.len();
        s.id = index + 1;
        s.records = 0;
        self.services.push(s);
        index
    }

    pub fn add_record(&mut self, index: usize, mut r: Record) {
        let s = &mut self.services[index];
        r.id = self.objects.len() + 1;
        r.service_id = s.id;
        r.source = s.source.clone();
        r.title = s.title.clone();
        if r.cat.sources.is_empty() {
            r.cat.sources.push(r.source.clone())
        }
        s.records += 1;
        self.objects.push(r);
    }

    pub fn reject(&mut self, index: usize, row: usize, why: &str) {
        let s = &mut self.services[index];
        s.rejected += 1;
        s.status = Status::Partial;
        s.reason.get_or_insert_with(|| format!("Rejected row {row}: {}", clean(why)));
        if self.rejected.len() < 100 {
            self.rejected.push(json!({"service_id":s.id,"row":row,"reason":clean(why)}));
        }
    }

    pub fn has_gaps(&self) -> bool {
        self.services.iter().any(Service::gap)
    }

    pub fn prepare(&mut self, field: Cone, im: Option<&fits::Image>, epoch: Option<f64>, notes: &mut Vec<String>) {
        for service in &mut self.services {
            service.withheld = 0;
            if service.status == Status::Ok && service.records == 0 && !service.summary_only && service.received == 0 {
                service.status = Status::Empty
            }
            service.coverage = match service.query {
                Some(q) if service.answered() => match q.coverage(field) {
                    "full" if service.clipped => "unknown",
                    // annotate v1 reports the radius to a tenth of an
                    // arcsecond. Its own exact cone can appear slightly
                    // larger on replay of the very same frame.
                    "partial"
                        if service.summary_only
                            && service.clipped
                            && service.inputs.first().is_some_and(|i| i.format == "annotate JSON")
                            && (Cone { radius_arcsec: q.radius_arcsec + 0.05, ..q }).coverage(field) == "full" =>
                    {
                        "unknown"
                    }
                    c => c,
                },
                _ => "unknown",
            }
            .into();
        }
        let mut skipped = 0;
        for r in &mut self.objects {
            if r.cat.sources.len() > 1 {
                r.flags.push("combined_input".into());
            }
            r.link();
            if let Some(im) = im {
                r.project(im, epoch);
                if r.match_ra.is_none() {
                    self.services[r.service_id - 1].withheld += 1;
                    skipped += 1;
                }
            }
        }
        if skipped > 0 {
            notes.push(format!("{skipped} rows with proper motion lack a usable image epoch. They remain in the catalogue without a match."));
        }
        self.complete = skipped == 0
            && !self.has_gaps()
            && self.services.iter().any(Service::answered)
            && self.services.iter().filter(|s| s.answered()).all(|s| s.coverage == "full");
    }
}
