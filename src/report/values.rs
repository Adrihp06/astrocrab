//! Present one catalogue row at a time in the desktop inspector, the
//! portable page and the two human-readable reports. Only copy known fields.
use super::{chance, plain};
use serde_json::Value;

pub(crate) type Facts = Vec<(&'static str, String)>;

fn position(p: &Value) -> Option<String> {
    let (a, d) = (p["ra"].as_f64()?, p["dec"].as_f64()?);
    Some(format!("{a:.7}°, {d:+.7}°"))
}

fn number(v: &Value, suffix: &str) -> Option<String> {
    Some(format!("{}{suffix}", v.as_f64()?))
}

/// Exclude inferred shapes, the fitted flux and measurements of all other entries.
pub(crate) fn measurements(m: &Value) -> Facts {
    let p = &m["published"];
    let mut list = Facts::new();
    if let Some(value) = p["magnitude"]["value"].as_f64()
        && let Some(band) = p["magnitude"]["band"].as_str().map(plain).filter(|b| !b.is_empty())
    {
        list.push(("Magnitude", format!("{value} mag · {}", band.chars().take(40).collect::<String>())));
    }
    if let Some(z) = number(&p["redshift"], "") {
        list.push(("Redshift z", z));
    }
    if let Some((x, y)) = p["pm_ra_cosdec_mas_yr"].as_f64().zip(p["pm_dec_mas_yr"].as_f64()) {
        list.push(("Motion (RA cos Dec, Dec)", format!("{x:+}, {y:+} mas/yr")));
    }
    if let Some(err) = number(&p["error_arcsec"], "″") {
        list.push(("Position error", err));
    }
    let shape = &p["outline"];
    for (column, label, unit) in [
        ("diameter_arcmin", "Major diameter", "′"),
        ("axis_ratio", "Minor / major", ""),
        ("angle", "Position angle", "°"),
    ] {
        if let Some(s) = number(&shape[column], unit) {
            list.push((label, s));
        }
    }
    list
}

pub(crate) fn details(m: &Value) -> Facts {
    let mut list = measurements(m);
    let p = &m["published"];
    if let Some(pos) = position(&m["position"]) {
        let year = p["propagated_to_year"].as_f64();
        if let Some(original) = position(&p["position"])
            && year.is_some()
        {
            list.push(("Catalogue RA, Dec", original));
        }
        let value = year.map_or_else(|| pos.clone(), |y| format!("{pos} · {y:.4}"));
        list.push(("RA, Dec used for match", value));
    }
    if let Some(e) = number(&m["epoch"], "") {
        list.push(("Catalogue epoch", e));
    }
    if let Some(d) = m["date"].as_str().map(plain).filter(|s| !s.is_empty()) {
        list.push(("Record date", d));
    }
    if let Some(e) = number(&m["error_arcsec"], "″") {
        list.push(("Combined error", e));
    }
    if m["chance"].as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)) {
        list.push(("Chance alignment", chance(&m["chance"])));
    }
    list
}
