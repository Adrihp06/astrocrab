//! Optional starting position for a field search on an uncalibrated plane.
//! A requested pointing is never a WCS. Keep it out of the mark layer, saved
//! coordinates, and exported web pages. Only a checked solution can set those.
use crate::geo::Position;
use crabfits::Header;

#[derive(Clone, Debug)]
pub(super) struct Hint {
    pub source: &'static str,
    pub centre: String,
    pub radius: Option<u32>,
}

fn coordinate(ra: &str, dec: &str, degrees: bool) -> Option<Position> {
    let (ra, dec) = (ra.trim(), dec.trim());
    if !degrees && !ra.contains([':', 'h', ' ']) {
        // A decimal RA in (0,24] could be degrees or hours.
        let n = ra.parse::<f64>().ok()?;
        if n > 0. && n <= 24. {
            return None;
        }
    }
    if ra.contains(['d', '°']) || dec.contains('h') {
        return None;
    }
    let pos = Position::parse(ra, dec).ok()?;
    // Common placeholder in camera headers.
    (pos.ra != 0. || pos.dec != 0.).then_some(pos)
}

fn cone(h: &Header, w: usize, height: usize) -> Option<u32> {
    let value = |k| h.float(k).ok().flatten().filter(|x| x.is_finite() && *x > 0.);
    let scale = value("SECPIX").or_else(|| value("PIXSCALE")).or_else(|| {
        let pixel = value("XPIXSZ")?;
        let y = value("YPIXSZ").unwrap_or(pixel);
        let focal = value("FOCALLEN")?;
        // Camera pixel size can already include binning. Don't multiply twice.
        if ["XBINNING", "YBINNING"].into_iter().any(|k| h.has(k) && value(k) != Some(1.))
            || !(0.5..=50.).contains(&pixel)
            || !(0.5..=50.).contains(&y)
            || !(10.0..=30000.).contains(&focal)
        {
            return None;
        }
        Some(206.264806 * pixel.max(y) / focal)
    })?;
    if !(0.01..=100.).contains(&scale) {
        return None;
    }
    // Half diagonal with 20% space for a nominal pointing offset.
    Some(((w as f64).hypot(height as f64) * scale * 0.6).ceil().max(1.) as u32)
}

pub(super) fn estimate(h: &Header, w: usize, height: usize) -> Option<Hint> {
    if h.text("RADESYS")
        .or_else(|| h.text("RADECSYS"))
        .is_some_and(|s| !matches!(s.trim().to_ascii_uppercase().as_str(), "ICRS" | "FK5" | ""))
        || h.has("EQUINOX") && h.float("EQUINOX").ok().flatten() != Some(2000.)
    {
        return None;
    }
    let mut hints = vec![];
    for (a, b, label) in [
        ("OBJCTRA", "OBJCTDEC", "OBJCTRA, OBJCTDEC"),
        ("RA", "DEC", "RA, DEC"),
        ("RA_TARG", "DEC_TARG", "RA_TARG, DEC_TARG"),
    ] {
        if let (Some(ra), Some(dec)) = (h.text(a), h.text(b))
            && let Some(p) = coordinate(&ra, &dec, false)
        {
            hints.push((p, label));
        }
    }
    // A reference pixel can be far from the detector centre. Use only a
    // partial RA/Dec pair explicitly in degrees and within the image.
    if h.text("CTYPE1").is_some_and(|s| s.starts_with("RA--"))
        && h.text("CTYPE2").is_some_and(|s| s.starts_with("DEC-"))
        && ["CUNIT1", "CUNIT2"].iter().all(|k| h.text(k).is_none_or(|u| u.trim().eq_ignore_ascii_case("deg")))
        && h.float("CRPIX1").ok().flatten().is_some_and(|v| (1.0..=w as f64).contains(&v))
        && h.float("CRPIX2").ok().flatten().is_some_and(|v| (1.0..=height as f64).contains(&v))
        && let (Some(a), Some(b)) = (h.text("CRVAL1"), h.text("CRVAL2"))
        && let Some(p) = coordinate(&a, &b, true)
        && !a.trim().contains([':', 'h', ' '])
    {
        hints.push((p, "CRVAL1, CRVAL2"));
    }
    let &(p, source) = hints.first()?;
    let radius = cone(h, w, height);
    if hints.iter().any(|(other, _)| p.separation(other) > f64::from(radius.unwrap_or(1200)) * 0.5) {
        return None;
    }
    Some(Hint { source, centre: format!("{:.7},{:+.7}", p.ra, p.dec), radius })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header(cards: &[&str]) -> Header {
        let mut bytes = Vec::new();
        for line in
            ["SIMPLE  =                    T", "BITPIX  =                    8", "NAXIS   =                    0"]
                .iter()
                .chain(cards)
                .chain(["END"].iter())
        {
            bytes.extend_from_slice(format!("{line:80}").as_bytes());
        }
        bytes.resize(2880, b' ');
        crabfits::from_reader(bytes.as_slice()).unwrap().parts()[0].header.clone()
    }

    #[test]
    fn ambiguous_and_inconsistent_pointing_must_not_choose_a_sky_position() {
        for cards in [
            vec!["RA      = 12.5", "DEC     = -20.0"],
            vec!["RA      = 0", "DEC     = 0"],
            vec!["RA      = 100.0", "DEC     = 92.5"],
            vec!["RA      = 100.0", "DEC     = -40.0", "RADESYS = 'FK4'"],
            vec!["RA      = 100.0", "DEC     = -40.0", "EQUINOX = 1950.0"],
            vec!["RA      = 100.0", "DEC     = -40.0", "OBJCTRA = '13:00:00'", "OBJCTDEC= '+22:00:00'"],
        ] {
            assert!(estimate(&header(&cards), 1024, 800).is_none(), "{cards:?}");
        }
    }

    #[test]
    fn pointing_is_only_a_guess_and_the_cone_must_cover_the_corners() {
        let h = header(&["OBJCTRA = '10 00 24'", "OBJCTDEC= '-02 12 00'", "SECPIX  = 1.5"]);
        let p = estimate(&h, 800, 600).unwrap();
        assert_eq!(p.centre, "150.1000000,-2.2000000");
        assert_eq!(p.radius, Some(900));
        let h = header(&["RA      = 290", "DEC     = -10", "XPIXSZ  = 5", "FOCALLEN= 1000", "XBINNING= 2"]);
        assert!(estimate(&h, 800, 600).unwrap().radius.is_none());
        let h = header(&[
            "CTYPE1  = 'RA---TAN'",
            "CTYPE2  = 'DEC--TAN'",
            "CRPIX1  = 400",
            "CRPIX2  = 300",
            "CRVAL1  = 2.4",
            "CRVAL2  = -52",
        ]);
        assert_eq!(estimate(&h, 800, 600).unwrap().centre, "2.4000000,-52.0000000");
    }
}
