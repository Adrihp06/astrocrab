//! Detections read from the CSV that `astrocrab detect` writes, instead of measured again. Nothing is completed: a column
//! that is missing is an error, a value that is empty stays missing.
use super::marks::Det;
use crate::geo::Position;
use std::path::Path;

/// What `detect` writes, in any order. `mag`, `mag_error` and `flags` may be empty in a row.
const NEEDED: [&str; 12] =
    ["name", "x", "y", "error_pixels", "flux", "flux_error", "snr", "fwhm_pixels", "ellipticity", "angle", "ra", "dec"];

pub struct Read {
    pub dets: Vec<Det>,
    /// Rows with no usable position, left out
    pub unplaced: usize,
    pub has_magnitudes: bool,
    pub unknown_flags: usize,
}

fn flag(word: &str) -> Option<&'static str> {
    ["edge", "saturated", "bad_pixels", "cosmic_ray", "trail", "blended", "extended"].into_iter().find(|f| *f == word)
}

pub fn read(file: &Path) -> Result<Read, String> {
    let fail = |e: String| format!("{}: {e}", file.display());
    let mut r = csv::ReaderBuilder::new().flexible(false).from_path(file).map_err(|e| fail(e.to_string()))?;
    let head: Vec<String> =
        r.headers().map_err(|e| fail(e.to_string()))?.iter().map(|h| h.trim().to_lowercase()).collect();
    let at = |n: &str| head.iter().position(|h| h == n);
    let missing: Vec<&str> = NEEDED.iter().copied().filter(|n| at(n).is_none()).collect();
    if !missing.is_empty() {
        return Err(fail(format!(
            "--detections needs the table that `astrocrab detect` writes; the columns {} are missing",
            missing.join(", ")
        )));
    }
    let col = |n: &str| at(n).expect("checked above");
    let (cn, cx, cy, ce, cf, cfe, cs, cw, cel, ca, cr, cd) = (
        col("name"),
        col("x"),
        col("y"),
        col("error_pixels"),
        col("flux"),
        col("flux_error"),
        col("snr"),
        col("fwhm_pixels"),
        col("ellipticity"),
        col("angle"),
        col("ra"),
        col("dec"),
    );
    let (cm, cme, cfl) = (at("mag"), at("mag_error"), at("flags"));
    let mut out = Read { dets: vec![], unplaced: 0, has_magnitudes: false, unknown_flags: 0 };
    let mut rec = csv::StringRecord::new();
    while r.read_record(&mut rec).map_err(|e| fail(e.to_string()))? {
        let line = rec.position().map_or(0, |p| p.line());
        let num = |i: usize, what: &str| -> Result<f64, String> {
            rec.get(i)
                .and_then(|t| t.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .ok_or_else(|| fail(format!("line {line}: {what} is not a number")))
        };
        let opt = |i: Option<usize>| {
            i.and_then(|i| rec.get(i)).and_then(|t| t.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
        };
        let (x, y) = (num(cx, "x")?, num(cy, "y")?);
        // The place in the sky is the one of the file: it is what `detect` wrote.
        let Ok(pos) = Position::new(num(cr, "ra")?, num(cd, "dec")?) else {
            out.unplaced += 1;
            continue;
        };
        let mut flags = vec![];
        for w in cfl.and_then(|i| rec.get(i)).unwrap_or("").split_whitespace() {
            match flag(w) {
                Some(f) => flags.push(f),
                None => out.unknown_flags += 1,
            }
        }
        let mag = opt(cm);
        out.has_magnitudes |= mag.is_some();
        out.dets.push(Det {
            name: crate::model::clean(rec.get(cn).unwrap_or("").trim()),
            x,
            y,
            pos,
            error_pixels: num(ce, "error_pixels")?,
            flux: num(cf, "flux")?,
            flux_error: num(cfe, "flux_error")?,
            snr: num(cs, "snr")?,
            fwhm: num(cw, "fwhm_pixels")?,
            ellipticity: num(cel, "ellipticity")?,
            angle: num(ca, "angle")?,
            flags,
            mag,
            mag_error: opt(cme),
        });
    }
    Ok(out)
}
