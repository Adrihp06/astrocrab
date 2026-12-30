//! Local processing. Work in physical pixel values and write new, clearly
//! labelled FITS products. No viewer or catalogue service is required.
mod align;
pub(crate) mod filter;
pub(crate) mod quality;
pub mod restore;

pub mod stack;

use crate::{
    compare::fitsout::{self, Card, history, int, text},
    detect,
};
use std::path::Path;

fn check_cancel(cancel: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) { Err("processing cancelled".into()) } else { Ok(()) }
}

fn threads(requested: Option<u16>) -> usize {
    requested
        .map(usize::from)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
        .clamp(1, 256)
}

fn check_output(path: &Path) -> Result<(), String> {
    let suffix = path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !matches!(suffix.as_str(), "fits" | "fts" | "fit") {
        return Err("choose a new uncompressed .fits, .fit or .fts output file".into());
    }
    if path.symlink_metadata().is_ok() {
        return Err(format!("{} already exists. Choose a new output file", path.display()));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && !parent.is_dir()
    {
        return Err(format!("{} is not a directory", parent.display()));
    }
    Ok(())
}

fn read(path: &str, part: Option<usize>, plane: usize, n: usize, spare: Vec<f32>) -> Result<detect::Image, String> {
    let f = crabfits::open(path).map_err(|e| format!("{path}: {e}"))?;
    let image = detect::read_plane(f, part, plane, n, spare).map_err(|e| format!("{path}: {e}"))?;
    if !image.pixels.iter().any(|v| v.is_finite()) {
        return Err(format!("{path}: no finite pixels"));
    }
    Ok(image)
}

fn filter_name(h: &crabfits::Header) -> Option<String> {
    ["FILTER", "FILTERID", "INSFILTE", "BAND"].into_iter().find_map(|k| h.text(k).filter(|s| !s.trim().is_empty()))
}

/// Preserve only the spatial WCS and applicable descriptive metadata. In
/// particular do not inherit scaling, blank codes or the camera noise model.
fn spatial_keys(h: &crabfits::Header, origin: [usize; 2]) -> Vec<Card> {
    // Dropping a coupled cube axis from an unsupported solution can turn it
    // into an apparently usable but incorrect two-dimensional WCS.
    if crabfits::Sky::new(h).is_ok() {
        fitsout::wcs_cards(h, origin[0] as f64, origin[1] as f64)
    } else {
        history("No supported celestial WCS on the input grid. Use pixel coordinates.")
    }
}

fn metadata(h: &crabfits::Header, origin: [usize; 2], kind: &str) -> Vec<Card> {
    let mut keys = spatial_keys(h, origin);
    keys.push(text("CREATOR", &format!("astrocrab {}", env!("CARGO_PKG_VERSION")), ""));
    keys.push(text("ACPROD", kind, "Astrocrab derived product"));
    for k in ["OBJECT", "TELESCOP", "INSTRUME", "BUNIT"] {
        if let Some(v) = h.text(k) {
            keys.push(text(k, &v, ""));
        }
    }
    if let Some(band) = filter_name(h) {
        keys.push(text("FILTER", &band, ""));
    }
    keys
}

fn input_history(path: &str, part: usize, plane: usize) -> Result<Vec<Card>, String> {
    let mut cards = history(&format!("Input HDU {part}, plane {plane}. SHA-256 follows"));
    cards.extend(history(&crate::identify::sha256(path)?));
    Ok(cards)
}

fn coverage_keys(h: &crabfits::Header, n: usize) -> Vec<Card> {
    let mut cards = spatial_keys(h, [0, 0]);
    cards.push(text("ACPROD", "COVERAGE", "support map"));
    cards.push(int("NCOMBINE", n as i64, "input frames"));
    cards.push(text("BUNIT", "count", "samples used after rejection"));
    cards
}
