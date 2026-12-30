//! Re-establish a field report against a fresh view of the same pixels.
//! Re-project catalogue coordinates and repeat the join. Saved links, pixel
//! projections and associations never determine what gets drawn.
use super::{Catalogue, Cone, Detection, catalogue::Input, cross, local, matching};
use crate::{fits, geo::Position};
use serde_json::{Value, json};

fn number(v: &Value, k: &str) -> Result<f64, String> {
    v[k].as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("Missing or invalid {k}"))
}

fn check_image(r: &Value, im: &fits::Image, digest: &str) -> Result<(), String> {
    let v = &r["image"];
    if r["schema"] != "astrocrab.field" || r["version"] != 1 || !v.is_object() {
        return Err("Choose a version 1 field report made from a FITS image".into());
    }
    if v["sha256"] != digest
        || v["part"] != im.part
        || v["plane"] != im.plane
        || v["width"] != im.width as usize
        || v["height"] != im.height as usize
    {
        return Err("The field report belongs to a different FITS file, HDU or plane".into());
    }
    Ok(())
}

fn catalogue(report: &Value, im: &fits::Image, radius: f64) -> Result<Catalogue, String> {
    let saved = &report["catalogue"];
    let mut c = Catalogue {
        mode: match saved["mode"].as_str() {
            Some("online") => "online",
            Some("online_and_files") => "online_and_files",
            Some("files") => "files",
            _ => "offline",
        },
        complete: false,
        services: Vec::new(),
        objects: Vec::new(),
        rejected: Vec::new(),
        selection: None,
    };
    let input = Input { file: String::new(), format: "field JSON".into(), sha256: String::new() };
    local::replay(&mut c, &input, saved)?;
    for s in &mut c.services {
        s.inputs.pop();
        for src in &mut s.inputs {
            src.file = src.file.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        }
    }
    let cone = serde_json::from_value::<Cone>(report["field"].clone()).map_err(|e| e.to_string())?.validate()?;
    let centre = im.at((im.width + 1.) / 2., (im.height + 1.) / 2.)?;
    if cone.pos().separation(&centre) > 1e-5 || cone.radius_arcsec < radius {
        return Err("Report footprint is inconsistent with the FITS sky position".into());
    }
    c.prepare(cone, Some(im), crate::observations::epoch(&im.header), &mut Vec::new());
    Ok(c)
}

fn detection(row: &Value, mark: &Value, id: usize, im: &fits::Image) -> Result<Detection, String> {
    let (x, y) = (number(row, "x")?, number(row, "y")?);
    let at = &mark["position"];
    let pos = im.at(x, y)?;
    let saved = Position::new(number(row, "ra")?, number(row, "dec")?)?;
    let name = format!("d{id}");
    if row["id"] != id
        || row["name"] != name
        || mark["name"] != name
        || (x - number(at, "x")?).abs() > 0.00051
        || (y - number(at, "y")?).abs() > 0.00051
        || pos.separation(&saved) > 1e-5
    {
        return Err(format!("Source {name} has a different centroid or sky position"));
    }
    let error = number(&row["measured"], "error_arcsec")?;
    if error < 0. {
        return Err(format!("Invalid positional error for {name}"));
    }
    Ok(Detection {
        id,
        name,
        x,
        y,
        pos,
        error,
        measured: row["measured"].clone(),
        // Flags were re-measured from the FITS by check_measurements.
        flags: if row["flags"].as_array().is_some_and(Vec::is_empty) { vec![] } else { vec!["flagged"] },
        discovery: Default::default(),
        extrapolated: None,
        status: "unobserved",
        groups: 0,
        source_count: 0,
        searched: 0,
        matches: vec![],
    })
}

/// Keep original catalogue evidence, but only display positions, pairings,
/// separations and coverage that reproduce from the inputs.
pub(crate) fn validate(mut r: Value, im: &fits::Image, digest: &str, marks: &[Value]) -> Result<Value, String> {
    check_image(&r, im, digest)?;
    if r.get("calibration").is_some() {
        r["calibration"] = crate::solve::check_solution(&r["calibration"], im, digest)?;
    }
    let settings = &r["settings"];
    let radius = number(settings, "match_radius_arcsec")?;
    let error = number(settings, "wcs_error_arcsec")?;
    if !(0.0..=60.0).contains(&error) || !(0.0 < radius && radius <= 648000.) {
        return Err("Invalid match radius or WCS uncertainty".into());
    }
    let mut cat = catalogue(&r, im, radius)?;
    let solution = r.get("calibration").cloned();
    let plate_check = {
        cross::assess(
            im,
            solution.as_ref(),
            &cat,
            r["detections"].as_array().into_iter().flatten().filter_map(|row| {
                cross::star(
                    row["x"].as_f64()?,
                    row["y"].as_f64()?,
                    &row["measured"],
                    row["flags"].as_array()?.is_empty(),
                )
            }),
        )
    };
    // A previous or edited judgement must not determine confidence in a pair.
    r.as_object_mut().ok_or("Invalid field report")?.remove("plate_check");
    let image = r["image"].clone();
    let rows = r["detections"].as_array_mut().ok_or("Missing field detections")?;
    if rows.len() != marks.len() {
        return Err("The number of measured sources differs from the field report".into());
    }
    let mut dets = rows
        .iter()
        .zip(marks)
        .enumerate()
        .map(|(i, (row, m))| detection(row, m, i + 1, im))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(s) = &solution {
        matching::mark_support(&mut dets, s);
    }
    matching::associate(&mut dets, &mut cat, radius, error)?;
    cross::limit(plate_check.as_ref(), &mut dets);
    let discover = super::discover::rank(&mut dets, &cat, &image, plate_check.as_ref(), radius, error);
    let counts = matching::counts(&dets, &cat);
    for (d, row) in dets.iter_mut().zip(rows) {
        let saved = row["matches"].as_array().ok_or("Missing matches")?;
        if row["status"] != d.status
            || saved.len() != d.matches.len()
            || saved.iter().zip(&d.matches).any(|(s, m)| {
                s["record_id"] != m.record_id
                    || s["offset_arcsec"].as_f64().is_none_or(|v| (v - m.offset_arcsec).abs() > 1e-5)
            })
        {
            return Err(format!("The saved associations for {} do not reproduce", d.name));
        }
        row["matches"] = serde_json::to_value(std::mem::take(&mut d.matches)).map_err(|e| e.to_string())?;
        if let Some(outside) = d.extrapolated {
            row["extrapolated"] = json!(outside);
        } else if let Some(object) = row.as_object_mut() {
            object.remove("extrapolated");
        }
        row["discovery"] = json!(d.discovery);
        row["searched"] = json!(d.searched);
        row["source_count"] = json!(d.source_count);
        row["groups"] = json!(d.groups);
    }
    if let Some(check) = plate_check {
        r["plate_check"] = check;
    }
    for key in ["matched", "ambiguous", "unmatched", "unobserved", "records", "detections", "pairs"] {
        if counts[key] != r["counts"][key] {
            return Err(format!("Field totals disagree for {key}"));
        }
    }
    // A changed status can leave every measured pair intact while
    // replacing a failed or truncated search with a purported empty one.
    for key in ["services", "responses", "failed_services", "truncated_services", "incomplete_services", "rejected"] {
        if let Some(saved) = r["counts"].get(key)
            && *saved != counts[key]
        {
            return Err(format!("Field coverage totals disagree for {key}"));
        }
    }
    r["discover"] = discover;
    r["counts"] = counts;
    r["catalogue"] = serde_json::to_value(cat).map_err(|e| e.to_string())?;
    Ok(r)
}

/// Called on the detector's full-precision samples, before the viewer rounds
/// centroids, fluxes and uncertainties to draw its marks. A stored row may
/// not enlarge its association tolerance by supplying a spurious error.
pub(crate) fn check_measurements(
    r: &mut Value,
    im: &fits::Image,
    found: &crate::detect::Found,
    zero: Option<(f64, &'static str)>,
) -> Result<(), String> {
    let centre = im.at((im.width + 1.) * 0.5, (im.height + 1.) * 0.5)?;
    let scale = crate::identify::scale(im.sky(), (im.width + 1.) * 0.5, (im.height + 1.) * 0.5);
    let mut extent = super::image::border(im, centre)?;
    let radius = number(&r["settings"], "match_radius_arcsec")?;
    let rows = r["detections"].as_array_mut().ok_or("Missing field detections")?;
    if rows.len() != found.sources.len() {
        return Err("Saved and measured detection counts differ".into());
    }
    for (i, (row, s)) in rows.iter_mut().zip(&found.sources).enumerate() {
        let pos = im.at(s.x, s.y)?;
        extent = extent.max(centre.separation(&pos));
        let (measured, _) = super::image::measurement(im, s, scale, zero.map(|(v, _)| v));
        if (number(row, "x")? - s.x).hypot(number(row, "y")? - s.y) > 1e-5
            || pos.separation(&Position::new(number(row, "ra")?, number(row, "dec")?)?) > 1e-5
        {
            return Err(format!("Saved centroid differs for d{}", i + 1));
        }
        for (k, v) in measured.as_object().unwrap() {
            let saved = &row["measured"][k];
            // Tolerate rounding of equivalent calculations across platforms.
            if !match (v.as_f64(), saved.as_f64()) {
                (Some(a), Some(b)) => (a - b).abs() <= 1e-7 * a.abs().max(1e-8),
                _ => v == saved,
            } {
                return Err(format!("The saved {k} for d{} differs from the measurement", i + 1));
            }
        }
        row["measured"] = measured;
        row["flags"] = json!(s.flags.words().collect::<Vec<_>>());
        row["x"] = json!(s.x);
        row["y"] = json!(s.y);
        row["ra"] = json!(pos.ra);
        row["dec"] = json!(pos.dec);
    }
    let cone = Cone::new(centre, (extent + radius).min(648000.));
    if (cone.radius_arcsec - number(&r["field"], "radius_arcsec")?).abs() > 1e-5 {
        return Err("The reported search cone does not reproduce from the frame and matching radius".into());
    }
    let original: Cone = serde_json::from_value(r["field"].clone()).map_err(|e| e.to_string())?;
    if original.validate()?.pos().separation(&centre) > 1e-5 {
        return Err("The reported field centre differs from the image".into());
    }
    r["field"] = json!(cone);
    let image = &mut r["image"];
    image["arcsec_per_pixel"] = json!(scale);
    image["zero_point"] = json!(zero.map(|(v, src)| json!({"value":v,"source":src})));
    image["date"] = json!(im.date);
    image["epoch_year"] = json!(crate::observations::epoch(&im.header));
    image["detection"] = json!({"sky":found.sky,"noise":found.noise,"fwhm_pixels":found.fwhm,"width_stars":found.stars,
        "threads":image["detection"]["threads"].as_u64()});
    r["settings"]["epoch_year"] = r["image"]["epoch_year"].clone();
    r["settings"]["group_radius_arcsec"] = json!(matching::group_radius(radius));
    Ok(())
}
