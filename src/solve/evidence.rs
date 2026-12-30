//! Recover the spatial support of a solved plate. Recompute the footprint,
//! residuals and summary on the actual WCS, and keep only portable fields.
use super::{geometry, statistics};
use crate::{fits::Image, geo::Position};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

pub(crate) fn read_solution(path: &Path, im: &Image, digest: &str) -> Result<Value, String> {
    const LIMIT: u64 = 128 << 20;
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !f.metadata().is_ok_and(|m| m.is_file() && m.len() <= LIMIT) {
        return Err("Supply a local solve or field report no larger than 128 MiB".into());
    }
    let mut bytes = vec![];
    f.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Solution report grew beyond the size limit".into());
    }
    let saved: Value = serde_json::from_slice(&bytes).map_err(|e| format!("--solution: {e}"))?;
    let proof =
        if saved["schema"] == "astrocrab.field" && saved["version"] == 1 { &saved["calibration"] } else { &saved };
    check_solution(proof, im, digest)
}

fn number(o: &Value, k: &str) -> Result<f64, String> {
    o[k].as_f64().filter(|v| v.is_finite()).ok_or_else(|| format!("Missing or invalid {k} in the solution"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 2e-6
}

// Bind the reference type, portable name and digest to the emitted FITS.
// The label of a local index directory is immaterial. Identical stars should
// produce identical images on computers with different index locations.
pub(super) fn label(r: &Value) -> String {
    if r["kind"] == "index" {
        return "Local sky index".into();
    }
    crate::model::clean(r["file"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or(""))
}

pub(super) fn reference_id(r: &Value) -> String {
    let mut identity = json!([r["kind"], label(r), r["sha256"], r["digest_of"]]);
    // Preserve the original identity for pre-provenance solutions.
    if let Some(sources) = r.get("sources") {
        identity.as_array_mut().unwrap().push(sources.clone());
    }
    let hash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, identity.to_string().as_bytes());
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn vertices(s: &Value) -> impl Iterator<Item = (f64, f64)> + Clone + '_ {
    s["quality"]["footprint_pixels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v[0].as_f64()?, v[1].as_f64()?)))
}

// Counterclockwise hull in the FITS plane. Display marks are rounded to
// 0.001 pixel, so treat a point that close to the boundary as inside.
pub(crate) fn extrapolated(v: impl Iterator<Item = (f64, f64)> + Clone, x: f64, y: f64) -> bool {
    v.clone().zip(v.cycle().skip(1)).any(|((a, b), (u, v))| {
        let (dx, dy) = (u - a, v - b);
        dx * (y - b) - dy * (x - a) < -1e-3 * dx.hypot(dy)
    })
}

// A file digest binds a report to the output pixels, not to the truth of
// the reference catalogue. Its sky coordinates are still user-supplied.
pub(crate) fn check_solution(s: &Value, im: &Image, digest: &str) -> Result<Value, String> {
    let out = &s["output"];
    if s["schema"] != "astrocrab.solve"
        || s["version"] != 1
        || s["status"] != "solved"
        || out["sha256"] != digest
        || out["part"] != im.part
        || out["plane"] != im.plane
    {
        return Err("The astrometric solution does not belong to this FITS file and plane".into());
    }
    let pairs =
        s["matches"].as_array().filter(|a| (12..=512).contains(&a.len())).ok_or("Missing or invalid solve pairs")?;
    let mut fit = vec![];
    let mut hold = vec![];
    let mut used = BTreeSet::new();
    let mut coords = BTreeSet::new();
    let mut stars = vec![];
    let mut matches = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let x = number(pair, "x")?;
        let y = number(pair, "y")?;
        let p = Position::new(number(pair, "ra")?, number(pair, "dec")?)?;
        let residual = im.at(x, y)?.separation(&p);
        if !used.insert((x.to_bits(), y.to_bits()))
            || !coords.insert((p.ra.to_bits(), p.dec.to_bits()))
            || !close(residual, number(pair, "residual_arcsec")?)
        {
            return Err("A reference star was repeated or its residual does not reproduce".into());
        }
        let role = pair["role"].as_str().ok_or("Unknown calibration role")?;
        match role {
            "fit" => {
                stars.push([x, y]);
                fit.push(residual);
            }
            "held_out" => hold.push(residual),
            _ => return Err("Unknown role in solve report".into()),
        }
        matches.push(json!({"role":role,"x":x,"y":y,"ra":p.ra,"dec":p.dec,"residual_arcsec":residual}));
    }
    let q = &s["quality"];
    if fit.len() < 9
        || hold.len() < 3
        || q["fit_stars"] != fit.len()
        || q["held_out"] != hold.len()
        || im.header.int("ACNVAL").ok().flatten() != Some(hold.len() as i64)
    {
        return Err("Calibration sample counts disagree with the FITS or the saved solution".into());
    }
    let scale = crate::identify::scale(im.sky(), (im.width + 1.) * 0.5, (im.height + 1.) * 0.5);
    let (a, max) = statistics(&fit);
    let (b, bmax) = statistics(&hold);
    let area = geometry::coverage(stars.clone(), [im.width * 0.5, im.height * 0.5]);
    if !close(area, number(q, "coverage_fraction")?)
        || !close(a, number(q, "fit_rms_arcsec")?)
        || !close(b, number(q, "held_out_rms_arcsec")?)
        || !close(bmax, number(q, "held_out_max_arcsec")?)
        || !im.header.float("ACVRMS").ok().flatten().is_some_and(|v| close(b, v))
        || !scale.is_finite()
        || scale <= 0.
    {
        return Err("Solution residuals or footprint disagree with the calibrated image".into());
    }
    let r = &s["reference"];
    let mut previous = "";
    let mut saved_hash = None;
    for card in im.header.cards().filter(|c| c.key == "HISTORY") {
        if previous == "Reference SHA-256" {
            saved_hash = Some(card.rest.trim());
        }
        previous = card.rest.trim();
    }
    let file = label(r);
    if saved_hash.is_none() || r["sha256"].as_str() != saved_hash || im.header.text("ACREFID") != Some(reference_id(r))
    {
        return Err("The reference identity does not match the calibrated FITS".into());
    }
    let projection = if im.header.text("CTYPE1").is_some_and(|v| v.ends_with("-SIP")) { "TAN-SIP" } else { "TAN" };
    let mut reference = json!({"kind":r["kind"],"file":file,"sha256":r["sha256"],"digest_of":r["digest_of"],
                     "search_orders":r["search_orders"]});
    if let Some(sources) = r.get("sources") {
        reference["sources"] = sources.clone();
    }
    if r["kind"] == "fits_set" {
        reference["frames"] = super::mosaic::manifest(r)?;
    }
    Ok(json!({
        "schema":"astrocrab.solve","version":1,"status":"solved",
        "reference":reference,
        "output":{"sha256":digest,"part":im.part,"plane":im.plane},
        "wcs":{"projection":projection,"arcsec_per_pixel":scale},
        "quality":{"fit_stars":fit.len(),"held_out":hold.len(),"absolute_error_arcsec":null,
            "fit_rms_arcsec":a,"max_arcsec":max,"held_out_rms_arcsec":b,"held_out_max_arcsec":bmax,
            "held_out_rms_pixels":b/scale,"coverage_fraction":area,"footprint_pixels":geometry::footprint(stars)},
        "matches":matches
    }))
}
