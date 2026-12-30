//! Reference candidates independent of the detections being solved. Selecting
//! a Gaia position must not convert an unclassified source into a star.
use super::{
    Report,
    catalogue::{Catalogue, Record},
    matching::Grid,
};
use crate::{annotate::catalogue::reference_kind, geo::Position};
use serde_json::json;

fn gaia(r: &Record) -> bool {
    matches!(r.source.as_str(), "gaia" | "gaia_vizier")
}

fn position(r: &Record) -> Position {
    r.position().unwrap_or(r.cat.pos)
}

pub(super) fn select(report: &Report, reserve: bool) -> Catalogue {
    let source = &report.catalogue;
    let quality = |r: &Record| {
        let service = &source.services[r.service_id - 1];
        let origin = service.inputs.first().map_or("", |i| i.format.as_str());
        reference_kind(&r.cat, r.reliable, origin)
    };
    let mut candidates: Vec<_> =
        source.objects.iter().filter(|r| quality(r).is_some() && report.field.contains(position(r), 0.)).collect();
    let error = |r: &Record| r.cat.error_arcsec.unwrap_or(f64::INFINITY);
    let mag = |r: &Record| r.cat.magnitude.unwrap_or(f64::INFINITY);
    candidates.sort_by(|a, b| {
        gaia(b).cmp(&gaia(a)).then(error(a).total_cmp(&error(b))).then(mag(a).total_cmp(&mag(b))).then(a.id.cmp(&b.id))
    });
    let mut result = Catalogue {
        mode: "reference_sample",
        complete: false,
        services: source.services.clone(),
        objects: vec![],
        rejected: source.rejected.clone(),
        selection: None,
    };
    for s in &mut result.services {
        s.records = 0;
        s.clipped = true;
        s.withheld = 0;
        s.coverage = "unknown".into();
    }
    let mut grid = Grid::new(1.);
    let eligible = candidates.len();
    for r in candidates {
        let p = position(r);
        if grid.nearby(p).any(|i| position(&result.objects[i]).separation(&p) <= 1.) {
            continue;
        }
        let mut selected = r.clone();
        selected.selected_from = Some(r.id);
        selected.detection_ids.clear();
        let flag = quality(r).unwrap().to_string();
        if !selected.flags.contains(&flag) {
            selected.flags.push(flag);
        }
        grid.add(p, result.objects.len());
        result.add_record(r.service_id - 1, selected);
    }
    // With sufficient anchors, fit a single survey and leave the other
    // positions untouched in the full catalogue for the field check.
    let distinct = result.objects.len();
    let mut reserved = false;
    if reserve {
        let mut counts = std::collections::BTreeMap::new();
        for r in &result.objects {
            if (report.image.is_null() || r.in_frame == Some(true)) && super::cross::named(&r.source) {
                *counts.entry(r.service_id).or_insert(0usize) += 1;
            }
        }
        if let Some((&id, _)) = counts.iter().filter(|(_, n)| **n >= 24).max_by_key(|&(&id, n)| {
            (super::cross::family(&source.services[id - 1].source) == "gaia", *n, std::cmp::Reverse(id))
        }) {
            result.objects.retain(|r| r.service_id == id);
            for s in &mut result.services {
                s.records = 0;
            }
            for (i, r) in result.objects.iter_mut().enumerate() {
                r.id = i + 1;
                result.services[id - 1].records += 1;
            }
            reserved = true;
        }
    }
    let in_frame = result.objects.iter().filter(|r| r.in_frame == Some(true)).count();
    let usable = if report.image.is_null() { result.objects.len() } else { in_frame };
    result.selection = Some(
        json!({"mode":"astrometric_references","eligible":eligible,"selected":result.objects.len(),
        "within_one_arcsec_removed":eligible-distinct,"single_survey_fit":reserved,"other_rows_reserved":distinct-result.objects.len(),"in_frame":(!report.image.is_null()).then_some(in_frame),
        "local_position_only":result.objects.iter().filter(|r|quality(r)==Some("local_position_only")).count(),
        "gaia_position_only":result.objects.iter().filter(|r|quality(r)==Some("gaia_position_only")).count(),
        "with_proper_motion":result.objects.iter().filter(|r|r.cat.motion.is_some()).count(),
        "supply":if usable<12{"fewer_than_12"}else if usable<25{"12_to_24"}else{"25_or_more"},
        "rule":"Classified or declared stars and variables, untyped local list positions, and unclassified Gaia positions with magnitude and reported error <= 0.2 arcsec. Exclude merged sources, extended diameters and known errors > 1 arcsec. Within 1 arcsec prefer Gaia, smaller published error, then brighter magnitude.",
        "limitations":"No positional fit has been made. Check footprint, epoch, residuals and spatial distribution before using these candidates."}),
    );
    result
}
