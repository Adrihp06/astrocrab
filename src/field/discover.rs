//! Conservative visual review of compact sources. These rules qualify the
//! evidence for inspection. No inference of novelty or physical class.
use super::{Catalogue, Detection, catalogue::Status, cross};
use crate::geo::SkyGrid;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Default, Debug, Serialize)]
pub(super) struct Decision {
    pub state: &'static str,
    pub reasons: Vec<&'static str>,
    pub rank: Option<usize>,
}

// Require distinct survey families with actual objects on this frame.
// An empty cone can be a valid response but does not demonstrate depth.
fn surveys(c: &Catalogue) -> BTreeSet<String> {
    let mut names = Vec::new();
    let mut hashes = std::collections::HashMap::new();
    for s in &c.services {
        let eligible = s.status == Status::Ok
            && !s.clipped
            && !s.summary_only
            && s.withheld == 0
            && s.rejected == 0
            && s.coverage == "full"
            && cross::named(&s.source);
        let mut name = cross::family(s.backup_of.as_deref().unwrap_or(&s.source));
        if eligible && let Some(hash) = &s.response_sha256 {
            name = hashes.entry(hash).or_insert(name).clone();
        }
        names.push(eligible.then_some(name));
    }
    // Count only families which contribute a distinct matched position.
    // In particular a renamed copy or subset cannot qualify a single list,
    // regardless of the order in which the user supplies the two files.
    let mut grid = SkyGrid::new(0.001);
    let mut positions = Vec::new();
    let mut owners: Vec<Option<&String>> = Vec::new();
    for row in &c.objects {
        if row.in_frame != Some(true) || row.detection_ids.is_empty() || row.cat.sources.len() != 1 {
            continue;
        }
        let Some(name) = names[row.service_id - 1].as_ref() else { continue };
        let Some(pos) = row.position() else { continue };
        let same = grid.nearby(pos).find(|&i| pos.separation(&positions[i]) <= 0.001);
        if let Some(i) = same {
            if owners[i] != Some(name) {
                owners[i] = None;
            }
        } else {
            grid.add(pos, positions.len());
            positions.push(pos);
            owners.push(Some(name));
        }
    }
    owners.into_iter().flatten().collect::<BTreeSet<_>>().into_iter().cloned().collect()
}

pub(super) fn rank(
    dets: &mut [Detection],
    cat: &Catalogue,
    image: &Value,
    plate: Option<&Value>,
    radius: f64,
    wcs_error: f64,
) -> Value {
    let plate = plate.unwrap_or(&Value::Null);
    let surveys = surveys(cat);
    let mut blocked = Vec::new();
    match plate["status"].as_str() {
        Some("consistent") => (),
        Some("conflict") => blocked.push("plate_conflict"),
        _ => blocked.push("plate_unverified"),
    }
    if !cat.services.iter().any(|s| s.searchable()) {
        blocked.push("no_coverage");
    } else if !cat.complete
        || cat
            .services
            .iter()
            .any(|s| s.answered() && (s.summary_only || s.clipped || s.rejected > 0 || s.withheld > 0))
    {
        blocked.push("incomplete_search");
    }
    if surveys.len() < 2 {
        blocked.push("insufficient_catalogues");
    }
    let scale = image["arcsec_per_pixel"].as_f64().unwrap_or(f64::INFINITY);
    let (width, height) = (image["width"].as_f64().unwrap_or(0.), image["height"].as_f64().unwrap_or(0.));
    let hulls: Vec<Vec<_>> = plate["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["status"] == "consistent")
        .map(|row| {
            row["footprint_pixels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| Some((p[0].as_f64()?, p[1].as_f64()?)))
                .collect()
        })
        .collect();
    let mut near = SkyGrid::new(2. * radius);
    if blocked.is_empty() {
        for (i, r) in cat.objects.iter().enumerate() {
            if let Some(p) = r.position() {
                near.add(p, i);
            }
        }
    }
    let mut review = Vec::new();
    let mut held = 0;
    for (index, d) in dets.iter_mut().enumerate() {
        let mut reasons = vec![];
        let mut state = d.status;
        if state == "unobserved" {
            reasons.push("no_coverage");
        }
        if state == "unmatched" {
            reasons.extend_from_slice(&blocked);
            if d.extrapolated == Some(true) {
                reasons.push("extrapolated");
            }
            if plate["status"] == "consistent"
                && !hulls.iter().any(|h| h.len() >= 3 && !crate::solve::extrapolated(h.iter().copied(), d.x, d.y))
            {
                reasons.push("outside_check_area");
            }
            if !d.flags.is_empty() {
                reasons.push("flagged");
            }
            let snr = d.measured["snr"].as_f64().unwrap_or(0.);
            let width_px = d.measured["fwhm_pixels"].as_f64().unwrap_or(0.);
            if snr < 8. {
                reasons.push("low_snr");
            }
            if width_px < 1.
                || d.measured["ellipticity"].as_f64().is_none_or(|e| e > 0.4)
                || image["detection"]["fwhm_pixels"]
                    .as_f64()
                    .is_some_and(|p| p > 0. && !(0.5 * p..=2. * p).contains(&width_px))
            {
                reasons.push("non_stellar_shape");
            }
            if (d.x - 0.5).min(d.y - 0.5).min(width + 0.5 - d.x).min(height + 0.5 - d.y) < (2. * width_px).max(3.) {
                reasons.push("near_edge");
            }
            if radius + 1e-8 < (2. * scale).max(2. * wcs_error.max(d.error)) {
                reasons.push("small_match_radius");
            }
            if blocked.is_empty()
                && near
                    .nearby(d.pos)
                    .any(|i| cat.objects[i].position().is_some_and(|p| d.pos.separation(&p) <= 2. * radius))
            {
                reasons.push("near_catalogue_source");
            }
            if reasons.is_empty() {
                state = "review";
                review.push((index, snr));
            } else {
                state = "hold";
                held += 1;
            }
        }
        d.discovery = Decision { state, reasons, rank: None };
    }
    review.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let ids: Vec<_> = review
        .iter()
        .enumerate()
        .map(|(i, &(j, _))| {
            dets[j].discovery.rank = Some(i + 1);
            dets[j].id
        })
        .collect();
    let summary = match blocked.first().copied() {
        Some("plate_conflict") => "Catalogue positions disagree with the plate. Check the reference and refit.",
        Some("plate_unverified") => "Verify the field with a separate, well-distributed set of catalogue stars.",
        Some("incomplete_search") => "Incomplete or unknown coverage. Check the service responses and query cones.",
        Some(_) => "Supply two distinct catalogues covering the field with matched objects.",
        None if ids.is_empty() => "No unmatched compact sources passed the review checks.",
        None => "Inspect in decreasing signal-to-noise order. Check survey depth, motion and repeat exposures.",
    };
    json!({"summary":summary,"blocked_by":blocked,"review_ids":ids,"held":held,"catalogues":surveys,
        "scope":"Compact sources for review. Survey depth, masks, motion and novelty are unverified."})
}
