//! A Cartesian grid on the unit sphere is a candidate filter only. Great
//! circle separations decide inclusion, including across RA zero and poles.
use super::catalogue::{Catalogue, Record, Service, Status};
use crate::{detect, geo::Position, model::Kind};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) use crate::geo::SkyGrid as Grid;

#[derive(Serialize, Debug)]
pub(super) struct Association {
    pub record_id: usize,
    pub offset_arcsec: f64,
    pub sigma: Option<f64>,
    pub nearest: bool,
    pub mutual: bool,
    pub shared: bool,
    pub ambiguous: bool,
    pub group: usize,
}

#[derive(Serialize, Debug)]
pub(super) struct Detection {
    pub id: usize,
    pub name: String,
    pub x: f64,
    pub y: f64,
    #[serde(flatten)]
    pub pos: Position,
    pub measured: Value,
    #[serde(skip)]
    pub error: f64,
    pub flags: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extrapolated: Option<bool>,
    pub status: &'static str,
    pub groups: usize,
    pub source_count: usize,
    pub searched: usize,
    pub matches: Vec<Association>,
    pub discovery: super::discover::Decision,
}

impl Detection {
    pub fn new(id: usize, s: &detect::Source, pos: Position, error: f64, measured: Value) -> Self {
        Self {
            id,
            name: format!("d{id}"),
            x: s.x,
            y: s.y,
            pos,
            error,
            measured,
            flags: s.flags.words().collect(),
            extrapolated: None,
            status: "unobserved",
            groups: 0,
            source_count: 0,
            searched: 0,
            matches: vec![],
            discovery: Default::default(),
        }
    }
}

pub(super) fn mark_support(detections: &mut [Detection], solution: &Value) {
    let vertices: Vec<_> = crate::solve::vertices(solution).collect();
    for d in detections {
        d.extrapolated = Some(crate::solve::extrapolated(vertices.iter().copied(), d.x, d.y));
    }
}

// This is deliberately tighter than the candidate radius. A group is
// positional agreement, not a claim that different catalogues share an ID.
pub(super) fn group_radius(radius: f64) -> f64 {
    (radius / 3.).clamp(0.1, 1.).min(radius)
}

fn agrees(a: &Record, b: &Record, limit: f64) -> bool {
    let known = |k: &Kind| !matches!(k, Kind::Unknown | Kind::Other);
    let compatible = match (a.cat.kind.filter(known), b.cat.kind.filter(known)) {
        (Some(x), Some(y)) => x.accepts(y) || y.accepts(x),
        _ => true,
    };
    a.source != b.source
        && !a.cat.sources.iter().any(|id| b.cat.sources.contains(id))
        && compatible
        && a.position().unwrap().separation(&b.position().unwrap()) <= limit
}

#[derive(Default, Clone, Copy)]
struct Nearest(Option<(f64, bool)>);
impl Nearest {
    fn add(&mut self, offset: f64) {
        self.0 = Some(match self.0 {
            Some((v, _)) if (v - offset).abs() < 1e-9 => (v.min(offset), false),
            Some(pair) if pair.0 < offset => pair,
            _ => (offset, true),
        });
    }
    fn unique(self, offset: f64) -> bool {
        self.0 == Some((offset, true))
    }
}

pub(super) fn associate(
    dets: &mut [Detection],
    catalogue: &mut Catalogue,
    radius: f64,
    wcs: f64,
) -> Result<(), String> {
    let mut grid = Grid::new(radius);
    for (i, d) in dets.iter().enumerate() {
        grid.add(d.pos, i)
    }
    let mut reverse = vec![Nearest::default(); catalogue.objects.len()];
    let mut pairs = 0usize;
    for (r, record) in catalogue.objects.iter_mut().enumerate() {
        let Some(p) = record.position() else { continue };
        let floor = catalogue.services[record.service_id - 1].error_floor_arcsec.unwrap_or(0.);
        for i in grid.nearby(p) {
            let d = &mut dets[i];
            let offset = d.pos.separation(&p);
            if offset > radius {
                continue;
            }
            pairs += 1;
            if pairs > 2_000_000 {
                return Err(
                    "more than two million candidate pairs. Reduce --match-radius or split the catalogue.".into()
                );
            }
            record.detection_ids.push(d.id);
            reverse[r].add(offset);
            let error = d.error.hypot(wcs).hypot(record.cat.error_arcsec.unwrap_or(0.).max(floor));
            d.matches.push(Association {
                record_id: record.id,
                offset_arcsec: offset,
                sigma: if error > 0. && d.extrapolated != Some(true) { Some(offset / error) } else { None },
                nearest: false,
                mutual: false,
                shared: false,
                ambiguous: false,
                group: 0,
            });
        }
        record.detection_ids.sort_unstable();
    }
    let records = &catalogue.objects;
    let limit = group_radius(radius);
    // Thousands of CSV provenance labels can share the same selection.
    // Test containment only once per distinct cone at each detection.
    let mut cones = HashMap::new();
    let mut unbounded = 0;
    for s in catalogue.services.iter().filter(|s| s.searchable()) {
        if let Some(q) = s.query {
            let key = [q.ra, q.dec, q.radius_arcsec].map(f64::to_bits);
            cones.entry(key).or_insert((q, 0usize)).1 += 1;
        } else {
            unbounded += 1;
        }
    }
    for d in dets {
        d.searched =
            unbounded + cones.values().filter(|(q, _)| q.contains(d.pos, radius)).map(|(_, n)| *n).sum::<usize>();
        if d.matches.is_empty() {
            d.status = if d.searched == 0 { "unobserved" } else { "unmatched" };
            continue;
        }
        d.matches.sort_by(|a, b| a.offset_arcsec.total_cmp(&b.offset_arcsec).then(a.record_id.cmp(&b.record_id)));
        let mut nearest = HashMap::<&str, Nearest>::new();
        for m in &d.matches {
            nearest.entry(&records[m.record_id - 1].source).or_default().add(m.offset_arcsec);
        }
        d.source_count = nearest.len();
        // Keep all pairs even in an overcrowded cone, but avoid quadratic
        // grouping there. Zero means that no group was inferred.
        let crowded = d.matches.len() > 256;
        let mut groups: Vec<Vec<usize>> = vec![];
        let mut ambiguous = crowded;
        for m in &mut d.matches {
            let i = m.record_id - 1;
            let r = &records[i];
            m.nearest = nearest[r.source.as_str()].unique(m.offset_arcsec);
            m.mutual = m.nearest && reverse[i].unique(m.offset_arcsec);
            m.shared = r.detection_ids.len() > 1;
            ambiguous |= m.shared;
            if crowded {
                continue;
            }
            let group =
                groups.iter().position(|g| g.iter().all(|&j| agrees(r, &records[j], limit))).unwrap_or(groups.len());
            if group == groups.len() {
                groups.push(vec![])
            }
            groups[group].push(i);
            m.group = group + 1;
        }
        d.groups = groups.len();
        ambiguous |= groups.len() > 1;
        for m in &mut d.matches {
            m.ambiguous = ambiguous
        }
        d.status = if ambiguous { "ambiguous" } else { "matched" };
    }
    Ok(())
}

pub(super) fn counts(dets: &[Detection], c: &Catalogue) -> Value {
    let n = |s: &str| dets.iter().filter(|d| d.status == s).count();
    let services = &c.services;
    let objects = &c.objects;
    let responses = services.iter().filter(|s| s.answered()).count();
    let answered_sources: HashSet<_> = services.iter().filter(|s| s.answered()).map(|s| s.source.as_str()).collect();
    json!({"detections":dets.len(),"records":objects.len(),"matched":n("matched"),"ambiguous":n("ambiguous"),
        "unmatched":n("unmatched"),"unobserved":n("unobserved"),
        "extrapolated":dets.iter().filter(|d| d.extrapolated == Some(true)).count(),
        "catalogue_only":objects.iter().filter(|r|r.in_frame==Some(true)&&r.detection_ids.is_empty()).count(),
        "in_frame":objects.iter().filter(|r|r.in_frame==Some(true)).count(),
        "pairs":dets.iter().map(|d|d.matches.len()).sum::<usize>(),
        "shared_records":objects.iter().filter(|r|r.detection_ids.len()>1).count(),
        "responses":responses,"distinct_sources":answered_sources.len(),
        "withheld":services.iter().map(|s|s.withheld).sum::<usize>(),
        "requests":services.iter().filter(|s|s.queried_utc.is_some()&&s.inputs.is_empty()).count(),
        "services":services.len(),"failed_services":services.iter().filter(|s|s.status==Status::Failed).count(),
        "truncated_services":services.iter().filter(|s|s.status==Status::Truncated).count(),
        "incomplete_services":services.iter().filter(|s|Service::gap(s)).count(),
        "rejected":services.iter().map(|s|s.rejected).sum::<usize>()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_neighbours_give_exact_cones_at_the_poles_and_wrap() {
        for centre in [
            Position { ra: 359.999999, dec: 0. },
            Position { ra: 0., dec: 89.9999999 },
            Position { ra: 35., dec: -89.99999 },
        ] {
            for radius in [0.01, 0.3, 1., 600.] {
                let mut grid = Grid::new(radius);
                let mut points = vec![centre];
                for i in 0..501 {
                    let a = ((i * 19 % 373) as f64 / 373. - 0.5) * radius * 4000.;
                    let b = ((i * 43 % 503) as f64 / 503. - 0.5) * radius * 4000.;
                    points.push(centre.moved(a, b, 1.));
                }
                for (i, p) in points.iter().enumerate() {
                    grid.add(*p, i)
                }
                for p in points.iter().step_by(23) {
                    let brute: Vec<_> = (0..points.len()).filter(|&i| p.separation(&points[i]) <= radius).collect();
                    let mut nearby: Vec<_> = grid.nearby(*p).filter(|&i| p.separation(&points[i]) <= radius).collect();
                    nearby.sort_unstable();
                    assert_eq!(brute, nearby)
                }
            }
        }
    }
}
