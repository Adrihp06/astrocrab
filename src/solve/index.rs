//! Blind plate search. Only the ranked training centroids go to the
//! Astrometry.net executable. Use its reference list, not its fitted WCS
//! nor the projection of our own detections onto that WCS.
use super::{
    geometry::{P, sky},
    input, matching,
};
use crate::compare::fitsout::{Value, block, card, int, text};
use crate::{geo::Position, scratch::Scratch};
use serde_json::json;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn xy_list(width: i64, height: i64, points: &[[f64; 2]]) -> Vec<u8> {
    let flag = |name, b| card(name, Value::Bool(b), "");
    let mut bytes = block(&[
        flag("SIMPLE", true),
        int("BITPIX", 8, ""),
        int("NAXIS", 0, ""),
        flag("EXTEND", true),
        int("IMAGEW", width, ""),
        int("IMAGEH", height, ""),
        flag("ANRUN", true),
        int("ANCLIM", 60, ""),
        text("ANXCOL", "X", ""),
        text("ANYCOL", "Y", ""),
        flag("ANVERUNI", true),
        flag("ANTWEAK", false),
        text("ANSOLVED", "matched", ""),
        text("ANRDLS", "stars.rdls", ""),
    ]);
    bytes.extend(block(&[
        text("XTENSION", "BINTABLE", ""),
        int("BITPIX", 8, ""),
        int("NAXIS", 2, ""),
        int("NAXIS1", 16, ""),
        int("NAXIS2", points.len() as i64, ""),
        int("PCOUNT", 0, ""),
        int("GCOUNT", 1, ""),
        int("TFIELDS", 2, ""),
        text("TTYPE1", "X", ""),
        text("TFORM1", "1D", ""),
        text("TTYPE2", "Y", ""),
        text("TFORM2", "1D", ""),
    ]));
    for coord in points.iter().flatten() {
        bytes.extend(coord.to_be_bytes());
    }
    bytes.resize(bytes.len().div_ceil(2880) * 2880, 0);
    bytes
}

// astrometry-engine expands each -i as a POSIX glob. Pass literal file
// names, in a reproducible order, even for an index folder with brackets.
fn literal(path: &Path) -> Result<String, String> {
    let path = path.to_str().ok_or("Index file paths must be UTF-8")?;
    #[cfg(windows)]
    let path = path.trim_start_matches(r"\\?\").replace('\\', "/");
    let mut name = String::new();
    for c in path.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\' | '{' | '}') {
            name.push('\\');
        }
        name.push(c);
    }
    Ok(name)
}

// Recognise single-file Astrometry.net indexes by their primary HDU,
// ignoring unrelated FITS images, subdirectories and non-regular files.
fn indexes(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = vec![];
    let files = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in files {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path.is_file() || !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("fits")) {
            continue;
        }
        let mut f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut buf = [0; 2880];
        if f.read_exact(&mut buf).is_ok()
            && buf.as_chunks::<80>().0.iter().any(|c| c.starts_with(b"AN_FILE ") && c.windows(5).any(|w| w == b"'QUAD"))
        {
            names.push(literal(&path)?);
        }
    }
    names.sort();
    if names.is_empty() {
        return Err(format!("No blind solution: no Astrometry.net index FITS files in {}", dir.display()));
    }
    Ok(names)
}

fn engine(dir: &Path, work: &Path, files: &[String]) -> Result<(), String> {
    let cancel = std::env::var_os("ASTROCRAB_SOLVE_CANCEL").map(std::path::PathBuf::from);
    let log = std::fs::File::create_new(work.join("diagnostic.txt")).map_err(|e| e.to_string())?;
    let mut program = Command::new("astrometry-engine");
    program.current_dir(work).args(["-c", "none", "-E"]);
    for file in files {
        program.arg("-i").arg(file);
    }
    let mut child = program
        .arg("positions.axy")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .spawn()
        .map_err(|e| {
            format!("Cannot run astrometry-engine: {e}. Install Astrometry.net locally or choose a FITS or catalogue.")
        })?;
    let start = Instant::now();
    loop {
        let cancelled = cancel.as_ref().is_some_and(|p| p.exists());
        let error = if cancelled {
            "Index search cancelled".to_owned()
        } else if start.elapsed() >= Duration::from_secs(90) {
            "Local index search exceeded 90 seconds. Try indexes for the image scale or a smaller field catalogue."
                .to_owned()
        } else {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() && work.join("matched").is_file() && work.join("stars.rdls").is_file() {
                        return Ok(());
                    }
                    let diagnosis = std::fs::read_to_string(work.join("diagnostic.txt")).unwrap_or_default();
                    let why = diagnosis.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
                    return Err(format!(
                        "No blind solution from {}. Check index sky and scale coverage. {}",
                        dir.display(),
                        why.chars().take(200).collect::<String>()
                    ));
                }
                Ok(None) => {
                    std::thread::sleep(Duration::from_millis(32));
                    continue;
                }
                Err(e) => format!("Index process: {e}"),
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
}

fn search(dir: &Path, files: &[String], data: &[u8], count: usize) -> Result<input::Reference, String> {
    let tmp = Scratch::new()?;
    let work = tmp.path();
    std::fs::write(work.join("positions.axy"), data).map_err(|e| e.to_string())?;
    engine(dir, work, files)?;
    let path = work.join("stars.rdls");
    if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 32 << 20 {
        return Err("The index returned an unexpectedly large star table".into());
    }
    let file_hash = input::digest(&path)?;
    let f = crabfits::open(&path).map_err(|e| format!("Index coordinates: {e}"))?;
    let t = f.table(1).map_err(|e| format!("Index reference table: {e}"))?;
    if !(12..=4096).contains(&t.rows()) {
        return Err(format!("The index returned {} positions. A local fit needs 12 to 4096", t.rows()));
    }
    let read = |key| t.read::<f64>(key).map_err(|e| format!("Index {key}: {e}"));
    let (ra, dec) = (read("RA")?, read("DEC")?);
    if ra.len() != t.rows() || dec.len() != t.rows() {
        return Err("Each index star must have one RA and one Dec".into());
    }
    let mut stars = Vec::with_capacity(t.rows());
    // HISTORY contains invocation details. Bind the FITS copy to the ordered
    // positions used by the fit, and retain the separate RDLS file checksum.
    let mut positions = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    for (i, (r, d)) in ra.into_iter().zip(dec).enumerate() {
        positions.update(&r.to_be_bytes());
        positions.update(&d.to_be_bytes());
        stars.push(input::Star { name: format!("index-{}", i + 1), pos: Position::new(r, d)?, error: None, xy: None });
    }
    let hash: String = positions.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let info = json!({"kind":"index","file":dir,"engine":"astrometry-engine",
        "sha256":hash,"digest_of":"ordered_ra_dec_degrees_f64_big_endian", "rdls_file_sha256":file_hash,
        "submitted_centroids":count,"index_files":files.len(),
        "held_out_submitted":0, "rows":stars.len(),"usable":stars.len(),
        "frame_assumption":"ICRS","external_wcs_used":false});
    Ok(input::Reference { stars, info, frame: "ICRS" })
}

// The engine stops at its first solution. With more than one index repeat
// the search with the opposite precedence. Refit independently if the other
// order returns different reference positions. This detects a competing
// solution without claiming exhaustive uniqueness across the whole sky.
pub(super) fn solve(
    dir: &Path,
    image: &input::Image,
    pixels: &[P],
) -> Result<(input::Reference, matching::Solution), String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory of Astrometry.net indexes", dir.display()));
    }
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let mut files = indexes(&dir)?;
    let points: Vec<_> = image
        .stars
        .iter()
        .take(512)
        .enumerate()
        .filter(|(i, _)| !matching::is_held(*i))
        .map(|(_, s)| [s.x, s.y])
        .collect();
    let bytes = xy_list((image.half[0] * 2.) as i64, (image.half[1] * 2.) as i64, &points);
    let fit = |r: &input::Reference| {
        let coords: Vec<_> = r.stars.iter().map(|s| s.pos).collect();
        matching::solve(pixels, image.half, &coords)
    };
    let mut first = search(&dir, &files, &bytes, points.len())?;
    let plate = fit(&first)?;
    first.info["search_orders"] = json!(1);
    if files.len() > 1 {
        files.reverse();
        let other = search(&dir, &files, &bytes, points.len())
            .map_err(|e| format!("Could not reproduce the index search in reverse order. {e}"))?;
        let mut max = 0_f64;
        if other.info["sha256"] != first.info["sha256"] {
            let other_plate =
                fit(&other).map_err(|e| format!("The alternative index result did not pass the field checks. {e}"))?;
            let at = |s: &matching::Solution, p| sky(s.origin, s.plate.at(p));
            for &p in pixels {
                let diff = at(&plate, p).separation(&at(&other_plate, p));
                max = max.max(diff);
            }
            if max > 2. * plate.plate.scale().min(other_plate.plate.scale()) {
                return Err(format!(
                    "Ambiguous field: reversing the index order gives another validated solution (up to {max:.2} arcsec apart). Supply an independent reference FITS or star list."
                ));
            }
        }
        first.info["search_orders"] = json!(2);
        first.info["reverse_positions_sha256"] = other.info["sha256"].clone();
        first.info["reverse_max_difference_arcsec"] = json!(max);
    }
    Ok((first, plate))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_double_precision_centroids_go_to_the_engine() {
        let data = super::xy_list(503, 417, &[[1.25, 30.75], [502.1, 415.7]]);
        let f = crabfits::Fits::new(&data[..]).unwrap();
        assert_eq!(f.parts().len(), 2);
        let h = &f.parts()[0].header;
        assert_eq!(h.int("IMAGEW").unwrap(), Some(503));
        assert_eq!(h.int("IMAGEH").unwrap(), Some(417));
        let table = f.table(1).unwrap();
        assert_eq!(table.columns().len(), 2);
        assert_eq!(table.read::<f64>("X").unwrap(), [1.25, 502.1]);
        assert_eq!(table.read::<f64>("Y").unwrap(), [30.75, 415.7]);
    }
}
