//! Check a header or a fitted plate against separately supplied catalogue positions.
//! Never refit the WCS here or use the field associations to validate themselves.
use super::{Catalogue, Detection};
use crate::{
    annotate::catalogue::reference_kind,
    doctor::astrometry::{self, Input, Outcome, RefStar, Star},
    fits, identify,
    model::Kind,
};
use serde_json::{Value, json};

pub(super) fn star(x: f64, y: f64, measured: &Value, clean: bool) -> Option<Star> {
    let snr = measured["snr"].as_f64()?;
    (clean && snr >= 6. && measured["ellipticity"].as_f64()? <= 0.4 && measured["fwhm_pixels"].as_f64()? >= 1.)
        .then_some(Star { x, y, snr })
}

// Different access paths to the same catalogue cannot corroborate a fit.
pub(super) fn family(source: &str) -> String {
    let v = source.trim().to_ascii_lowercase();
    let key = v.replace([' ', '-', '_'], "");
    if key.starts_with("gaia") || key.contains("i/355/") || key.contains("i/350/") || key.contains("i/345/") {
        return "gaia".into();
    }
    if key.starts_with("panstarrs") || key.starts_with("ps1") || key.contains("ii/349/") {
        return "ps1".into();
    }
    if key.starts_with("2mass") || key.contains("ii/246/") {
        return "2mass".into();
    }
    if key.starts_with("allwise") || key.contains("ii/328/") {
        return "allwise".into();
    }
    key.trim_end_matches("vizier").to_owned()
}

pub(super) fn named(source: &str) -> bool {
    !matches!(source.trim().to_ascii_lowercase().as_str(), "" | "unknown" | "local" | "csv" | "file")
        && !source.to_ascii_lowercase().starts_with("file ")
}

pub(super) fn assess(
    im: &fits::Image,
    solution: Option<&Value>,
    catalogue: &Catalogue,
    stars: impl Iterator<Item = Star>,
) -> Option<Value> {
    let reference = &solution.unwrap_or(&Value::Null)["reference"];
    let derived = reference["kind"] == "catalogue";
    let provenance = reference["sources"].as_array();
    let missing = solution.is_none() && im.header.text("ACREFID").is_some()
        || derived && provenance.is_none_or(|v| v.is_empty() || v.iter().any(|id| !named(id.as_str().unwrap_or(""))));
    let used: std::collections::HashSet<_> =
        provenance.into_iter().flatten().filter_map(Value::as_str).map(family).collect();
    let mut fitted = crate::geo::SkyGrid::new(0.001);
    let mut positions = Vec::new();
    if let Some(s) = solution.filter(|_| derived) {
        for m in s["matches"].as_array().into_iter().flatten() {
            let p = crate::geo::Position::new(m["ra"].as_f64()?, m["dec"].as_f64()?).ok()?;
            fitted.add(p, positions.len());
            positions.push(p);
        }
    }
    let mut excluded = Vec::new();
    let stars: Vec<_> = stars.collect();
    let mut groups: Vec<Vec<RefStar>> = catalogue.services.iter().map(|_| Vec::new()).collect();
    for r in &catalogue.objects {
        let s = &catalogue.services[r.service_id - 1];
        let origin = s.inputs.first().map_or("", |i| i.format.as_str());
        if !s.answered() || s.summary_only || reference_kind(&r.cat, r.reliable, origin).is_none() {
            continue;
        }
        let Some(pos) = r.position() else { continue };
        groups[r.service_id - 1].push(RefStar {
            pos,
            error_arcsec: r.cat.error_arcsec,
            magnitude: r.cat.magnitude,
            position_only: matches!(r.cat.kind, None | Some(Kind::Unknown)),
        });
    }
    let mut ranked = vec![];
    for (s, refs) in catalogue.services.iter().zip(groups) {
        if refs.len() < 6 {
            continue;
        }
        if missing
            || derived
                && (!named(&s.source)
                    || used.contains(&family(&s.source))
                    || s.backup_of.as_deref().is_some_and(|id| used.contains(&family(id)))
                    || s.inputs.iter().any(|i| reference["sha256"] == i.sha256)
                    || refs.iter().any(|r| fitted.nearby(r.pos).any(|i| positions[i].separation(&r.pos) <= 0.001)))
        {
            excluded.push(s.id);
            continue;
        }
        ranked.push((s, refs));
    }
    // Never combine stars from several surveys. Repeated entries must
    // not increase the significance of a peak in the offset histogram.
    ranked
        .sort_by_key(|(s, g)| (!matches!(s.source.as_str(), "gaia" | "gaia_vizier"), std::cmp::Reverse(g.len()), s.id));
    let eligible = ranked.len();
    let (width, height) = (im.width, im.height);
    let scale = identify::scale(im.sky(), 0.5 * (width + 1.), 0.5 * (height + 1.));
    let search_arcsec = (0.25 * width.min(height)).clamp(10., 100.) * scale;
    let mut checks = vec![];
    let mut agree = false;
    let mut conflict = false;
    for (s, refs) in ranked.into_iter().take(8) {
        let outcome = astrometry::compare(&Input {
            stars: &stars,
            refs: &refs,
            sky: im.sky(),
            width,
            height,
            scale,
            search_arcsec,
            has_data: &|_, _| true,
        });
        let result = astrometry::check(&outcome, scale, 1., None);
        let mut row = json!({"service_id":s.id,"source":s.source,"title":s.title,"reference_count":refs.len(),
            "summary":result.summary,"status":"unverified"});
        if let Outcome::Fit(fit) = &outcome {
            let ok = result.status == crate::doctor::Status::Ok;
            // The doctor can accept a shift from six stars. For whole-field
            // use also require leverage on scale and rotation and a small
            // upper bound on the displacement across the detector.
            let points: Vec<_> = fit.measured["pairs"]
                .as_array()?
                .iter()
                .filter_map(|p| Some([p["x"].as_f64()?, p["y"].as_f64()?]))
                .collect();
            let area = crate::solve::geometry::coverage(points.clone(), [width / 2., height / 2.]);
            let footprint = crate::solve::geometry::footprint(points);
            let strong = ok
                && s.status == super::catalogue::Status::Ok
                && s.withheld == 0
                && s.rejected == 0
                && fit.associations >= 12
                && fit.model.kind == "affine"
                && area >= 0.18
                && fit.rms_pixels <= 0.65
                && fit.model.displacement + 3. * fit.model.displacement_error <= 1.;
            row["coverage_fraction"] = json!(area);
            row["footprint_pixels"] = json!(footprint);
            if ok && !strong {
                row["summary"] = json!(
                    "Weak check. Need a usable response, 12 stars, an affine fit spanning 18% of the image, RMS at most 0.65 px and offset plus three errors within 1 px."
                );
            }
            agree |= strong;
            conflict |= !ok;
            row["status"] = json!(if strong {
                "consistent"
            } else if ok {
                "unverified"
            } else {
                "conflict"
            });
            row["associations"] = json!(fit.associations);
            row["model"] = json!(fit.model.kind);
            row["max_offset_pixels"] = json!(fit.model.displacement);
            row["uncertainty_pixels"] = json!(fit.model.displacement_error);
            row["rms_pixels"] = json!(fit.rms_pixels);
        }
        checks.push(row);
    }
    let (status, summary) = if conflict {
        (
            "conflict",
            "Catalogue positions disagree with this plate. Check the reference, epoch and WCS. Pair significances are withheld.",
        )
    } else if missing {
        (
            "unverified",
            "Missing calibration provenance. Supply the original solution or refit with a named reference catalogue.",
        )
    } else if agree {
        (
            "consistent",
            "Catalogue positions support this plate. The catalogue and reference may share a calibration error.",
        )
    } else {
        ("unverified", "No separate catalogue confirms this plate. Its absolute position remains unverified.")
    };
    Some(
        json!({"status":status,"summary":summary,"checks":checks,"eligible_services":eligible,"compact_sources":stars.len(),
        "excluded_services":excluded,"basis":reference["kind"].as_str().unwrap_or("header"),"search_arcsec":search_arcsec,"tolerance_pixels":1.0}),
    )
}

pub(super) fn conflict(check: Option<&Value>) -> bool {
    check.is_some_and(|c| c["status"] == "conflict")
}

pub(super) fn limit(check: Option<&Value>, detections: &mut [Detection]) {
    if conflict(check) {
        for d in detections {
            for pair in &mut d.matches {
                pair.sigma = None;
            }
        }
    }
}
