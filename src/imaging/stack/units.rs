//! Two different unit policies. Subtract detector masters only in
//! integrated counts. In drizzle, a solid-angle density keeps its value.
//! The scale factor changes the flux assigned to a pixel, never the angle.
use crabfits::Header;

fn normalized(unit: &str) -> String {
    unit.to_ascii_lowercase().replace([' ', '\t', '^', '*', '(', ')'], "").replace("²", "2")
}

pub(super) fn integrated(h: &Header) -> Result<(), String> {
    let Some(raw) = h.text("BUNIT") else { return Ok(()) };
    let u = normalized(&raw);
    let label = ["/pixel", "/pix", "pixel-1", "pix-1"].iter().find_map(|s| u.strip_suffix(s)).unwrap_or(&u);
    match label {
        "" | "adu" | "adus" | "dn" | "ct" | "cts" | "count" | "counts" | "electron" | "electrons" | "e-" | "photon"
        | "photons" | "ph" => Ok(()),
        _ => Err(format!("calibration with bias or dark needs integrated detector counts. Check BUNIT '{raw}'")),
    }
}

pub(super) fn surface(raw: &str) -> Result<bool, String> {
    let u = normalized(raw);
    if u.contains("beam")
        || u.starts_with("mag")
        || u.starts_with("log")
        || matches!(u.as_str(), "k" | "kelvin" | "mk" | "uk" | "rayleigh" | "r")
    {
        return Err(format!("drizzle cannot rescale BUNIT '{raw}'. Use linear per-pixel flux or flux per solid angle"));
    }
    let solid_angle = [
        "/sr",
        "sr-1",
        "/steradian",
        "steradian-1",
        "/arcsec2",
        "arcsec-2",
        "/arcmin2",
        "arcmin-2",
        "/deg2",
        "deg-2",
        "/rad2",
        "rad-2",
    ];
    if solid_angle.iter().any(|key| u.contains(key)) {
        return Ok(true);
    }
    if ["arcmin", "arcsec", "sterad", "sr", "/deg", "/rad"].iter().any(|s| u.contains(s)) {
        return Err(format!("ambiguous angular unit in BUNIT '{raw}'. Specify the solid angle explicitly"));
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognize_solid_angles_and_keep_per_pixel_rates() {
        for u in ["MJy sr^-1", "MJy/sr", "Jy/arcsec**2", "W m-2 sr-1", "count s-1 arcsec^(-2)"] {
            assert!(surface(u).unwrap(), "{u}");
        }
        for u in ["nanomaggies", "ADU", "DN/s", "count / pixel", "e- s-1", "microJy"] {
            assert!(!surface(u).unwrap(), "{u}");
        }
        assert!(surface("Jy/arcsec").is_err());
    }
}
