//! A new 2D primary HDU. Copy the original sample bytes, rather than the
//! floating-point detection buffer or a resampling of the reference field.
use super::{Options, geometry::Wcs, input::Image};
use crabfits::{Fits, Sky};
use std::fs::File;
use std::io::Write;
use std::path::Path;

pub(super) fn check(o: &Options) -> Result<(), String> {
    let new = |p: &Path, suffixes: &[&str]| {
        let suffix = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
        if !suffixes.contains(&suffix.as_str()) || p.to_str().is_none() {
            return Err(format!("Choose a new .{} file for {}", suffixes[0], p.display()));
        }
        if p.symlink_metadata().is_ok() {
            return Err(format!("{} already exists. Choose a new file", p.display()));
        }
        if p.parent().is_some_and(|d| !d.as_os_str().is_empty() && !d.is_dir()) {
            return Err(format!("Missing output directory for {}", p.display()));
        }
        Ok(())
    };
    new(&o.output, &["fits", "fit", "fts"])?;
    if let Some(p) = &o.report {
        new(p, &["json"])?;
    }
    Ok(())
}

fn metadata(image: &Image, lines: &mut Vec<String>) -> Result<(), String> {
    // Pixel scaling belongs exclusively to this HDU. Copy approved observing
    // metadata from the merged header but no old spatial or higher-axis WCS,
    // distortion tables, file offsets, checksums or obsolete sky positions.
    let mut continuation = false;
    for c in image.header.cards() {
        if c.key == "CONTINUE" && continuation {
            lines.push(format!("CONTINUE{}", c.rest));
            continue;
        }
        continuation = false;
        if !c.valued {
            if matches!(c.key, "HISTORY" | "COMMENT") {
                lines.push(format!("{:<8}{}", c.key, c.rest));
            }
            continue;
        }
        let keep = match c.key {
            "BSCALE" | "BZERO" | "BLANK" => image.own.has(c.key),
            "BUNIT" | "BOFFSET" | "BSOFTEN" | "BTYPE" | "OBJECT" | "TELESCOP" | "INSTRUME" | "DETECTOR"
            | "OBSERVER" | "OBSERVAT" | "ORIGIN" | "CAMERA" | "CCDNAME" | "CCDNUM" | "CCDSEC" | "DATASEC"
            | "DETSEC" | "DETSIZE" | "XBINNING" | "YBINNING" | "CCDSUM" | "XPIXSZ" | "YPIXSZ" | "FOCALLEN"
            | "APTDIA" | "APERTURE" | "PIXSIZE" | "FILTER" | "FILTERID" | "FILTER1" | "FILTER2" | "INSFILTE"
            | "BAND" | "BANDS" | "IMAGETYP" | "OBSTYPE" | "IMGTYPE" | "GAIN" | "EGAIN" | "CELL.GAIN" | "SATURATE"
            | "SATLEVEL" | "RDNOISE" | "READNOIS" | "MAGSYS" | "MAGTYPE" | "MAGZERO" | "MAGZP" | "FPA.ZP"
            | "PHOTFLAM" | "PHOTPLAM" | "PHOTZPT" | "PHOTMODE" | "FLXSCALE" | "ZP" | "ZPERR" | "EXPTIME"
            | "EXPOSURE" | "EXP_TIME" | "TELAPSE" | "LIVETIME" | "NCOMBINE" | "NEXP" | "NCOADD" | "NCOMB"
            | "ACPROD" | "DATE-OBS" | "DATE-END" | "DATE-AVG" | "DATE-BEG" | "MJD_OBS" | "DATE_OBS" | "JD_OBS"
            | "TIME_OBS" | "MJD-OBS" | "MJD-END" | "MJD-BEG" | "MJD-AVG" | "MJD" | "OBSMJD" | "JD" | "JD-OBS"
            | "BJD" | "HJD" | "TIME-OBS" | "TIME-END" | "UT" | "UTC-OBS" | "TIMESYS" | "TIMEUNIT" | "TREFPOS"
            | "AIRMASS" | "ALTITUDE" | "AZIMUTH" | "SITELAT" | "SITELONG" | "SITEELEV" | "OBSGEO-X" | "OBSGEO-Y"
            | "OBSGEO-Z" | "OBSGEO-L" | "OBSGEO-B" | "OBSGEO-H" | "MPC-CODE" | "MPC_CODE" | "CCD-TEMP" | "SET-TEMP"
            | "OFFSET" | "ISOSPEED" | "BAYERPAT" | "XBAYROFF" | "YBAYROFF" => true,
            k => crate::observations::exposure_key(k) || k.starts_with("ESO DET ") || k.starts_with("ESO INS "),
        };
        if !keep {
            continue;
        }
        let key = c.key;
        let rest = c.rest.trim_end();
        let card = if key.len() > 8 || key.contains(' ') {
            format!("HIERARCH {key} ={rest}")
        } else {
            format!("{key:<8}= {rest}")
        };
        if card.len() > 80 {
            return Err(format!("Cannot preserve the metadata card {key}"));
        }
        lines.push(card);
        continuation = true;
    }
    Ok(())
}

pub(super) fn encode(
    image: &Image,
    w: &Wcs,
    reference_hash: &str,
    reference_id: &str,
    validation: (usize, f64),
) -> Result<(Vec<u8>, Sky), String> {
    let mut lines = vec![format!("SIMPLE  = {:>20}", "T")];
    let integer = |key: &str, v: i64| format!("{key:<8}= {v:>20}");
    let real = |key: &str, v: f64| format!("{key:<8}= {v:>20.16E}");
    let text = |key: &str, v: &str| format!("{key:<8}= '{v:<8}'");
    let bitpix = image.samples.bitpix;
    let [width, height] = image.half.map(|x| (x * 2.) as usize);
    lines.extend([
        integer("BITPIX", bitpix),
        integer("NAXIS", 2),
        integer("NAXIS1", width as i64),
        integer("NAXIS2", height as i64),
    ]);
    metadata(image, &mut lines)?;
    if bitpix > 0
        && image.own.is_true("ZIMAGE")
        && !image.own.has("BLANK")
        && let Some(blank) = image.own.int("ZBLANK").map_err(|e| e.to_string())?
    {
        lines.push(integer("BLANK", blank));
    }
    lines.extend([
        text("CTYPE1", &format!("RA---{}", w.projection)),
        text("CTYPE2", &format!("DEC--{}", w.projection)),
        text("CUNIT1", "deg"),
        text("CUNIT2", "deg"),
        text("RADESYS", w.frame),
        real("CRPIX1", w.crpix[0]),
        real("CRPIX2", w.crpix[1]),
        real("CRVAL1", w.crval[0]),
        real("CRVAL2", w.crval[1]),
        real("CD1_1", w.cd[0][0]),
        real("CD1_2", w.cd[0][1]),
        real("CD2_1", w.cd[1][0]),
        real("CD2_2", w.cd[1][1]),
    ]);
    if w.frame == "FK5" {
        lines.push(real("EQUINOX", 2000.));
    }
    if let Some(sip) = w.sip {
        for (prefix, [xx, xy, yy]) in ["A", "B"].into_iter().zip(sip) {
            lines.extend([
                integer(&format!("{prefix}_ORDER"), 2),
                real(&format!("{prefix}_2_0"), xx),
                real(&format!("{prefix}_1_1"), xy),
                real(&format!("{prefix}_0_2"), yy),
            ]);
        }
    }
    lines.extend([
        text("CREATOR", &format!("astrocrab {} solve", env!("CARGO_PKG_VERSION"))),
        text("ACREFID", reference_id),
        integer("ACNVAL", validation.0 as i64),
        format!("{} / Held-out radial RMS (arcsec)", real("ACVRMS", validation.1)),
        format!(
            "HISTORY Input HDU {}, plane {}. Original sample bytes. Input SHA-256",
            image.info["part"], image.info["plane"]
        ),
        format!("HISTORY {}", image.info["sha256"].as_str().unwrap()),
        "HISTORY Reference SHA-256".into(),
        format!("HISTORY {reference_hash}"),
        "HISTORY Local WCS fit. Absolute accuracy depends on the reference.".into(),
        "END".into(),
    ]);
    let mut raw = vec![];
    for line in lines {
        if line.len() > 80 || !line.is_ascii() {
            return Err("Invalid output FITS card".into());
        }
        raw.extend(format!("{line:<80}").bytes());
    }
    let start = raw.len().checked_next_multiple_of(2880).ok_or("Header size overflow")?;
    let end = start.checked_add(image.samples.bytes).ok_or("FITS size overflow")?;
    let size = end.checked_next_multiple_of(2880).ok_or("Padded FITS size overflow")?;
    raw.try_reserve_exact(size - raw.len()).map_err(|_| "Cannot allocate the solved FITS plane")?;
    raw.resize(start, b' ');
    raw.resize(size, 0);
    image.samples.copy_into(&mut raw[start..end])?;
    let fits = Fits::new(raw.as_slice()).map_err(|e| e.to_string())?;
    let sky = fits.sky(0).map_err(|e| e.to_string())?;
    Ok((raw, sky))
}

pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}
