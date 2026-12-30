//! The checks that read the header: date, WCS and scale. None of them says that a WCS is right: that is `astrometry`.
use super::astrometry::Fit;
use super::report::{Check, Status};
use crate::geo::Position;
use crate::model::clean;
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, TimeDelta, Utc};
use crabfits::{Error, Header, Sky};
use serde_json::json;

/// Oldest exposure date that is believable for a digital or digitised image.
const OLDEST_YEAR: i32 = 1950;

struct Written {
    key: &'static str,
    when: Option<DateTime<Utc>>,
    /// What is wrong with it, if it is there and cannot be used
    problem: Option<String>,
    text: String,
    /// Written as dd/mm/yy, the form of FITS 4.0 §4.4.2.2 for the years 1900 to 1999 (deprecated, but found in old archives)
    legacy: bool,
}

/// `dd/mm/yy`, and only that: the day and the month in 1 or 2 digits (some archives pad them with a blank), the year in
/// exactly 2, always of 1900 to 1999. Nothing else is read as a day: no `mm/dd/yy`, no 4-digit year, no other separator.
/// `None` if it does not have that shape at all; the error if it has it but is not a day of the calendar.
fn legacy_day(t: &str) -> Option<Result<NaiveDate, String>> {
    let parts: Vec<&str> = t.split('/').collect();
    let [d, m, y] = parts[..] else { return None };
    let number = |s: &str, digits: std::ops::RangeInclusive<usize>| {
        let s = s.trim();
        (digits.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten()
    };
    let (d, m, y) = (number(d, 1..=2)?, number(m, 1..=2)?, number(y, 2..=2)?);
    Some(NaiveDate::from_ymd_opt(1900 + y as i32, m, d).ok_or_else(|| {
        format!("it is written as dd/mm/yy, but day {d}, month {m} of {} is not a day of the calendar", 1900 + y)
    }))
}

fn mjd(h: &Header) -> Option<Written> {
    ["MJD-OBS", "OBSMJD"].into_iter().find(|k| h.has(k)).map(|key| {
        let text = clean(&h.text(key).unwrap_or_default());
        let (when, problem) = match h.float(key) {
            Ok(Some(d)) if d > 0.0 => {
                let t = DateTime::from_timestamp_millis(((d - 40587.0) * 86_400_000.0).round() as i64);
                (t, t.is_none().then(|| "outside the range of dates".to_string()))
            }
            Ok(Some(_)) => (None, Some("it is not a positive number of days".to_string())),
            Ok(None) => (None, Some("it has no value".to_string())),
            Err(e) => (None, Some(e.to_string())),
        };
        Written { key, when, problem, text, legacy: false }
    })
}

fn date_obs(h: &Header) -> Option<Written> {
    let text = h.text("DATE-OBS")?;
    let shown = clean(&text);
    let t = text.trim().trim_end_matches('Z');
    let time = |s: &str| NaiveTime::parse_from_str(s, "%H:%M:%S%.f").ok();
    let (day, hour) = match t.split_once('T') {
        Some((d, s)) => (d, time(s)),
        None => (t, ["TIME-OBS", "UT", "UTC-OBS"].iter().find_map(|k| time(&h.text(k)?))),
    };
    let (iso, old) = (NaiveDate::parse_from_str(day, "%Y-%m-%d"), legacy_day(day));
    let (day, legacy) = match (iso, old) {
        (Ok(d), _) => (Ok(d), false),
        (Err(_), Some(Ok(d))) => (Ok(d), true),
        (Err(_), Some(Err(e))) => {
            return Some(Written { key: "DATE-OBS", when: None, problem: Some(e), text: shown, legacy: true });
        }
        (Err(e), None) => (Err(e), false),
    };
    let (when, problem) = match (day, hour) {
        (Ok(d), Some(s)) => (Some(d.and_time(s).and_utc()), None),
        (Ok(d), None) if legacy => {
            (None, Some(format!("it is the day {d} (read as dd/mm/yy, 1900-1999), without a time of day")))
        }
        (Ok(d), None) => (None, Some(format!("it is the day {d} without a time of day"))),
        (Err(_), _) => (None, Some("it is not a date in the form YYYY-MM-DD or YYYY-MM-DDThh:mm:ss".to_string())),
    };
    Some(Written { key: "DATE-OBS", when, problem, text: shown, legacy })
}

fn t_year_implausible(t: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    t.year() < OLDEST_YEAR || t > now + TimeDelta::days(1)
}

/// Sequence tools can interpret the archive convention. Keep that time
/// separate from the date used for position lookups by identify and annotate.
fn archive_date(mut c: Check, h: &Header, now: DateTime<Utc>) -> Check {
    let mut keys = vec![];
    for key in ["MJD_OBS", "DATE_OBS"] {
        if h.has(key) {
            let value = clean(&h.text(key).unwrap_or_default());
            c.saw(format!("{key} = {value:?}"));
            keys.push(json!({"keyword":key, "value":value, "form":"archive", "usable":false}));
        }
    }
    let mut values = json!({"keywords":keys, "used_utc":null, "used_keyword":null, "sequence_utc":null,
                            "sequence_keyword":null});
    c.fix("check the archive time convention and observer before supplying a UTC date for a position lookup");
    c.limit("identify and annotate do not use the nonstandard time keywords DATE_OBS or MJD_OBS");
    let time = match crate::moving::frames::header_time(h, None) {
        Err(reason) => return c.measured(values).say(Status::Fail, reason),
        Ok(time) => time,
    };
    c.saw(time.how);
    if t_year_implausible(time.utc, now) {
        return c.measured(values).say(Status::Fail, format!("the archive date {} is not plausible", time.utc));
    }
    values["sequence_utc"] = json!(time.utc.to_rfc3339());
    values["sequence_keyword"] = json!(time.source);
    c.measured(values).say(
        Status::Warning,
        format!(
            "moving and compare read {} from the archive keyword {}. Check the time before using it elsewhere",
            time.utc.to_rfc3339(),
            time.source
        ),
    )
}

pub fn date(h: &Header, now: DateTime<Utc>) -> Check {
    let mut c = Check::new("date", "Date of the observation");
    let found: Vec<Written> = [mjd(h), date_obs(h)].into_iter().flatten().collect();
    if found.is_empty() {
        if h.has("MJD_OBS") || h.has("DATE_OBS") {
            return archive_date(c, h, now);
        }
        c.fix(
            "if the acquisition log has it, add DATE-OBS (UTC, ISO 8601 with the time of day) or MJD-OBS to a copy of \
             the file. A date must not be guessed: it decides which Solar System objects were where",
        );
        c.limit("a missing date is not repaired or replaced by the date of the file");
        return c
            .measured(json!({"keywords": []}))
            .say(Status::Fail, "no date: neither DATE-OBS (with a time of day) nor MJD-OBS is in the header");
    }
    for w in &found {
        c.saw(match &w.problem {
            None if w.legacy => format!(
                "{} = {:?} is the old form dd/mm/yy, which FITS 4.0 (4.4.2.2) allows only for the years 1900 to 1999: \
                 read as {} as the header writes it",
                w.key,
                w.text,
                w.when.map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
            ),
            None => format!("{} = {:?} is read as {}", w.key, w.text, w.when.map_or(String::new(), |t| t.to_rfc3339())),
            Some(p) => format!("{} = {:?} cannot be used: {p}", w.key, w.text),
        });
    }
    let listed = json!(
        found
            .iter()
            .map(|w| json!({"keyword": w.key, "value": w.text, "usable": w.problem.is_none(),
        "problem": w.problem, "utc": w.when.map(|t| t.to_rfc3339()),
        "form": if w.legacy { "dd/mm/yy (FITS 4.0 4.4.2.2: 1900-1999)" } else { "as written" }}))
            .collect::<Vec<_>>()
    );
    let measured = |used: Option<&DateTime<Utc>>, key: Option<&str>| json!({"keywords": listed, "used_utc": used.map(|t| t.to_rfc3339()), "used_keyword": key});
    // A date that is there and cannot be read is a different failure from one that is not there.
    if let Some(w) = found.iter().find(|w| w.problem.as_deref().is_some_and(|p| !p.contains("without a time"))) {
        c.fix(format!(
            "correct {} in a copy of the file to a real UTC date in the form YYYY-MM-DDThh:mm:ss; if the true date \
             is not known, leave it out rather than invent it",
            w.key
        ));
        let why = w.problem.clone().unwrap_or_default();
        return c
            .measured(measured(None, None))
            .say(Status::Fail, format!("the date in {} is invalid: {} ({why})", w.key, w.text));
    }
    let used = crate::fits::date(h).ok().flatten();
    if used.is_none()
        && let Some(w) = found.iter().find(|w| w.legacy && w.when.is_some())
        && let Some(written) = w.when
    {
        // The calendar and the hour are what the header says. What the standard does not say stays unknown: whether it is the
        // start, the middle or the end of the exposure, and the time scale. So nothing is added to it, and nothing is used.
        let exposure = h.float("EXPTIME").ok().flatten().or(h.float("EXPOSURE").ok().flatten());
        let shown = written.format("%Y-%m-%d %H:%M:%S").to_string();
        c.saw(format!("the header says {shown}, with no time scale given by TIMESYS and no word of the standard on which instant of the exposure it is"));
        if let Some(e) = exposure {
            c.saw(format!(
                "the exposure is {e:.1} s: the instant of the exposure that it names is uncertain by up to that"
            ));
        }
        if t_year_implausible(written, now) {
            c.fix("check DATE-OBS against the acquisition log: it is not a plausible date for an image");
            return c.measured(measured(None, None)).say(
                Status::Fail,
                format!("the date {shown} is not plausible (before {OLDEST_YEAR} or in the future)"),
            );
        }
        c.fix(
            "if the instrument documentation or the archive says which instant it is and the time scale, give the date \
             of the exposure to the commands that need it (--date) or add DATE-OBS as YYYY-MM-DDThh:mm:ss in a copy",
        );
        c.limit("a date in the old form gives no start, middle or end of the exposure, and no time scale: nothing is added to it and it is not used as the date of the exposure");
        return c.measured(measured(None, None)).say(
            Status::Warning,
            format!("the header date is {shown} (old form dd/mm/yy, 1900-1999), but the instant of the exposure and the time scale are not given: it is not used"),
        );
    }
    let Some(t) = used else {
        c.fix("add the time of day: DATE-OBS as YYYY-MM-DDThh:mm:ss (UTC), or a TIME-OBS keyword with it, or MJD-OBS");
        c.limit("astrocrab treats a day without a time of day as no date at all");
        return c.measured(measured(None, None)).say(
            Status::Warning,
            "the date has no time of day: only the day is known, so it cannot place the exposure in the night",
        );
    };
    let key = crate::fits::date_key(h);
    c.saw(format!("the middle of the exposure is {} (from {})", t.to_rfc3339(), key.unwrap_or("?")));
    let m = measured(Some(&t), key);
    if t.year() < OLDEST_YEAR || t > now + TimeDelta::days(1) {
        c.fix(format!(
            "check {} against the acquisition log: it is {} than any real image",
            key.unwrap_or("the date"),
            if t.year() < OLDEST_YEAR { "older" } else { "later" }
        ));
        return c.measured(m).say(
            Status::Fail,
            format!("the date {} is not plausible (before {OLDEST_YEAR} or in the future)", t.to_rfc3339()),
        );
    }
    // Two dates that say different things
    if let (Some(a), Some(b)) =
        (found.iter().find(|w| w.key.contains("MJD")), found.iter().find(|w| w.key == "DATE-OBS"))
        && let (Some(x), Some(y)) = (a.when, b.when)
    {
        let exposure = h.float("EXPTIME").ok().flatten().or(h.float("EXPOSURE").ok().flatten()).unwrap_or(0.0);
        let gap = (x - y).num_milliseconds().abs() as f64 / 1000.0;
        c.saw(format!("{} and DATE-OBS differ by {gap:.1} s (exposure {exposure:.1} s)", a.key));
        if gap > exposure.max(0.0) + 2.0 {
            c.fix("find out which of the two dates is right; they should agree to within the exposure time");
            return c.measured(m).say(
                Status::Warning,
                format!("{} and DATE-OBS disagree by {gap:.0} s, more than the exposure", a.key),
            );
        }
    }
    c.limit("the file's own claim: a date in the header cannot be checked against the sky here");
    c.measured(m).say(Status::Ok, format!("the exposure was at {} (UTC)", t.to_rfc3339()))
}

/// What the WCS check learned and later checks use.
pub struct WcsInfo {
    pub sky: Sky,
    /// Arcseconds per pixel where the image is centred
    pub scale: f64,
}

pub fn wcs(h: &Header, width: f64, height: f64, sky: Result<Sky, Error>) -> (Check, Option<WcsInfo>) {
    let mut c = Check::new("wcs", "Coordinates (WCS)");
    let any = ["CTYPE1", "CRVAL1", "CD1_1", "CDELT1", "PC1_1"].iter().any(|k| h.has(k));
    let sky = match sky {
        Ok(s) => s,
        Err(_) if !any => {
            c.fix(
                "solve the image against a catalogue, for instance with a plate solver such as Astrometry.net or ASTAP, \
                 which writes a WCS into a copy",
            );
            c.limit("the only way to know the coordinates of an image that does not carry them is to solve it");
            return (c.say(Status::Fail, "the image has no WCS: nothing says where it points"), None);
        }
        Err(e) => {
            // The library says if the file is wrong or only uses something it does not read.
            if matches!(e, Error::Unsupported(_)) {
                c.limit(
                    "the WCS may be right: this program only reads TAN, TAN-SIP, TPV, SIN and SIN-SIP in ICRS or J2000",
                );
                return (
                    c.say(Status::NotEvaluable, format!("the WCS uses something that is not read here: {e}")),
                    None,
                );
            }
            c.fix(
                "if the keywords were edited by hand, restore them; otherwise solve the image again to write a \
                 complete WCS into a copy",
            );
            return (c.say(Status::Fail, format!("the WCS is incomplete or inconsistent: {e}")), None);
        }
    };
    let (cx, cy) = ((width + 1.0) / 2.0, (height + 1.0) / 2.0);
    let at = |x: f64, y: f64| {
        let (ra, dec) = sky.to_sky(x, y);
        Position { ra, dec }
    };
    // 1. The transform must come back to where it started, at the centre and the corners
    let points = [(cx, cy), (1.0, 1.0), (width, 1.0), (1.0, height), (width, height)];
    let mut worst = 0.0f64;
    let mut lost = false;
    for (x, y) in points {
        let (ra, dec) = sky.to_sky(x, y);
        match sky.to_pixel(ra, dec).filter(|_| ra.is_finite() && dec.is_finite()) {
            Some((a, b)) => worst = worst.max((a - x).hypot(b - y)),
            None => lost = true,
        }
    }
    if lost || worst > 1e-3 {
        c.fix("solve the image again: a WCS that does not come back to its pixels cannot be used to place anything");
        return (
            c.measured(json!({"roundtrip_pixels": worst})).say(
                Status::Fail,
                format!("the WCS does not invert (worst round trip {worst:.2e} pixels, or a point has no place)"),
            ),
            None,
        );
    }
    c.saw(format!("pixel to sky and back returns within {worst:.1e} pixels at the centre and the four corners"));
    // 2. Scale and shape of the pixel
    let (o, east, north) = (at(cx, cy), at(cx + 1.0, cy), at(cx, cy + 1.0));
    let (sx, sy) = (o.separation(&east), o.separation(&north));
    let area = crate::identify::scale(&sky, cx, cy);
    let turn = |d: f64| d.rem_euclid(360.0);
    let corner = (o.separation(&at(1.0, 1.0)) + o.separation(&at(width, height))) / 2.0;
    let skew = ((turn(o.direction(&north) - o.direction(&east)) % 180.0) - 90.0).abs();
    let anisotropy = (sx / sy - 1.0).abs();
    c.saw(format!(
        "pixel {sx:.4}\" along x and {sy:.4}\" along y at the centre; the axes are {skew:.2} degrees from square"
    ));
    let mut problems: Vec<String> = vec![];
    if !(0.01..=100.0).contains(&area) {
        problems.push(format!("a pixel of {area:.4}\" is outside what cameras and surveys give (0.01 to 100)"));
    }
    if anisotropy > 0.01 {
        problems.push(format!("the pixel is {:.1}% longer along one axis than the other", anisotropy * 100.0));
    }
    if skew > 0.5 {
        problems.push(format!("the pixel axes are {skew:.2} degrees away from square"));
    }
    // 3. Keywords that contradict each other
    let number = |k: &str| h.float(k).ok().flatten();
    if h.has("CD1_1") && (h.has("CDELT1") || h.has("PC1_1")) {
        let cdelt = [number("CDELT1"), number("CDELT2")];
        if let (Some(a), Some(b)) = (cdelt[0], cdelt[1]) {
            let (p11, p22) = (number("PC1_1").unwrap_or(1.0), number("PC2_2").unwrap_or(1.0));
            let (cd11, cd22) = (number("CD1_1").unwrap_or(0.0), number("CD2_2").unwrap_or(0.0));
            if (a * p11 - cd11).abs() > 0.01 * cd11.abs().max(1e-12)
                || (b * p22 - cd22).abs() > 0.01 * cd22.abs().max(1e-12)
            {
                problems.push("the header has a CD matrix and also CDELT/PC values that do not agree with it".into());
            }
        }
    }
    let distortion = h.has("A_ORDER") || h.has("B_ORDER");
    let ctype = h.text("CTYPE1").unwrap_or_default();
    if distortion && !ctype.ends_with("-SIP") {
        problems
            .push("SIP distortion terms are in the header but CTYPE1 is not -SIP: other programs ignore them".into());
    }
    if ctype.ends_with("-SIP") && !distortion {
        problems.push("CTYPE1 says -SIP but there are no SIP terms: other programs may refuse the WCS".into());
    }
    // 4. The pointing the telescope wrote, against the WCS: a cross-check, not a confirmation
    let mut pointing = serde_json::Value::Null;
    let field = o.separation(&at(1.0, 1.0)).max(o.separation(&at(width, height)));
    for (ra, dec) in [("RA", "DEC"), ("OBJCTRA", "OBJCTDEC")] {
        let (Some(r), Some(d)) = (h.text(ra), h.text(dec)) else { continue };
        let sexa = r.contains([':', ' ', 'h']);
        let candidates: Vec<Position> = if sexa {
            Position::parse(&r, &d).into_iter().collect()
        } else {
            // A number may be degrees or hours: the better one is taken, and it is said
            let (rr, dd) = (r.trim().parse::<f64>().ok(), d.trim().parse::<f64>().ok());
            match (rr, dd) {
                (Some(rr), Some(dd)) => [rr, rr * 15.0].iter().filter_map(|v| Position::new(*v, dd).ok()).collect(),
                _ => vec![],
            }
        };
        let Some(best) = candidates.iter().map(|p| o.separation(p)).min_by(f64::total_cmp) else { continue };
        pointing = json!({"keywords": [ra, dec], "separation_arcsec": best, "field_radius_arcsec": field});
        c.saw(format!(
            "{ra}/{dec} of the header are {:.2} arcmin from the WCS centre; the field radius is {:.2} arcmin (header against header: it does not confirm the WCS)",
            best / 60.0,
            field / 60.0
        ));
        if best > field {
            problems.push(format!(
                "the pointing in {ra}/{dec} is {:.1} arcmin from the centre of the WCS, farther than the field is wide: one of them is wrong",
                best / 60.0
            ));
        }
        break;
    }
    let m = json!({"arcsec_per_pixel": area, "x_arcsec_per_pixel": sx, "y_arcsec_per_pixel": sy,
        "skew_degrees": skew, "corner_radius_arcsec": corner, "roundtrip_pixels": worst,
        "centre": {"ra": o.ra, "dec": o.dec}, "pointing_keywords": pointing});
    c.limit("this check measures internal header consistency. The astrometry check compares measured sources with catalogue positions");
    let info = WcsInfo { sky, scale: area };
    if problems.is_empty() {
        return (
            c.measured(m)
                .say(Status::Ok, format!("a usable WCS: {area:.4}\" per pixel, centre {:.5} {:+.5}", o.ra, o.dec)),
            Some(info),
        );
    }
    c.fix("if the values were not edited on purpose, solve the image again and compare; do not use this WCS meanwhile");
    (c.measured(m).say(Status::Warning, problems.join("; ")), Some(info))
}

fn first(h: &Header, keys: &[&str]) -> Option<(String, f64)> {
    keys.iter().find_map(|k| h.float(k).ok().flatten().map(|v| (k.to_string(), v)))
}

/// Scale: what the WCS says, what the optics in the header would give, and what the stars say.
pub fn scale(h: &Header, wcs: Option<&WcsInfo>, stars: Option<&Fit>) -> Check {
    let mut c = Check::new("scale", "Pixel scale");
    let wcs_scale = wcs.map(|w| w.scale);
    let pixel = first(h, &["XPIXSZ", "PIXSIZE1", "PIXSIZE"]);
    let pixel_y = first(h, &["YPIXSZ", "PIXSIZE2"]);
    let focal = first(h, &["FOCALLEN", "FOCAL"]);
    let bin = first(h, &["XBINNING", "CCDXBIN", "XBIN"]).map(|(k, v)| (k, v.round()));
    let bin_y = first(h, &["YBINNING", "CCDYBIN", "YBIN"]).map(|(k, v)| (k, v.round()));
    // The optics are only used when every number is there and plausible
    let mut optics_missing: Vec<&str> = vec![];
    if pixel.is_none() {
        optics_missing.push("the pixel size (XPIXSZ or PIXSIZE1)");
    }
    if focal.is_none() {
        optics_missing.push("the focal length (FOCALLEN)");
    }
    let mut unreliable: Vec<String> = vec![];
    if let Some((k, v)) = &pixel
        && !(0.5..=50.0).contains(v)
    {
        unreliable.push(format!("{k} = {v} micrometres is not a pixel size"));
    }
    if let (Some((_, a)), Some((_, b))) = (&pixel, &pixel_y)
        && (a / b - 1.0).abs() > 0.01
    {
        unreliable.push("the pixel is not square in the header".into());
    }
    if let Some((k, v)) = &focal
        && !(10.0..=30_000.0).contains(v)
    {
        unreliable.push(format!("{k} = {v} mm is not a focal length"));
    }
    for (k, v) in bin.iter().chain(bin_y.iter()) {
        if !(1.0..=16.0).contains(v) {
            unreliable.push(format!("{k} = {v} is not a binning"));
        }
    }
    if let (Some((_, a)), Some((_, b))) = (&bin, &bin_y)
        && a != b
    {
        unreliable.push("the binning is different along the two axes".into());
    }
    let optics = if optics_missing.is_empty() && unreliable.is_empty() {
        let (p, f) = (pixel.as_ref().map_or(0.0, |x| x.1), focal.as_ref().map_or(0.0, |x| x.1));
        Some(206.264806 * p / f)
    } else {
        None
    };
    let binning = bin.as_ref().map_or(1.0, |b| b.1);
    // What the stars say, if they were compared
    let from_stars =
        stars.and_then(|f| f.model.scale_ratio.map(|r| (r, f.model.scale_ratio_error.unwrap_or(f64::NAN))));
    let m = json!({
        "wcs_arcsec_per_pixel": wcs_scale,
        "optics": {"pixel_um": pixel.as_ref().map(|p| p.1), "focal_mm": focal.as_ref().map(|p| p.1),
            "binning": bin.as_ref().map(|p| p.1), "expected_arcsec_per_pixel": optics,
            "expected_with_binning_arcsec_per_pixel": optics.filter(|_| binning > 1.0).map(|e| e * binning),
            "missing": optics_missing, "unreliable": unreliable},
        "stars": from_stars.map(|(r, e)| json!({"true_over_wcs_scale": r, "uncertainty": e})),
    });
    let Some(w) = wcs_scale else {
        return match optics {
            Some(e) => {
                c.saw(format!(
                    "the optics in the header (pixel size, focal length, binning) would give {e:.3}\" per pixel"
                ));
                c.fix("solve the image to write a WCS, which carries the scale; the optical keywords are only a guess of it");
                c.measured(m)
                    .say(Status::Warning, "the WCS has no scale to check; only the optics of the header suggest one")
            }
            None => {
                c.fix("solve the image to write a WCS, or add the pixel size (XPIXSZ), focal length (FOCALLEN) and binning from the acquisition log");
                c.limit(format!("what is missing for an optical estimate: {}", optics_missing.join(", ")));
                c.measured(m)
                    .say(Status::Fail, "no scale: neither a usable WCS nor the optics of the camera are in the header")
            }
        };
    };
    c.saw(format!("the WCS scale is {w:.4}\" per pixel"));
    let mut bad: Vec<String> = vec![];
    let mut warn: Vec<String> = vec![];
    match optics {
        Some(e) => {
            // XPIXSZ is the binned size in some programs and the size of the sensor pixel in others
            let candidates = [(e, "pixel size as written"), (e * binning, "pixel size times the binning")];
            let near = candidates
                .iter()
                .filter(|(x, _)| (w / x - 1.0).abs() <= 0.10)
                .min_by(|a, b| (w / a.0 - 1.0).abs().total_cmp(&(w / b.0 - 1.0).abs()));
            match near {
                Some((x, how)) => c.saw(format!(
                    "the optics agree with the WCS to {:.1}%: {x:.3}\" per pixel ({how}; the limit is 10% because FOCALLEN is a nominal value)",
                    (w / x - 1.0).abs() * 100.0
                )),
                None => {
                    let n = (w / e).round();
                    if bin.as_ref().is_none_or(|b| b.1 == 1.0) && (2.0..=4.0).contains(&n) && (w / (e * n) - 1.0).abs() <= 0.10 {
                        warn.push(format!("the WCS scale is {n} times the optical one: it looks like {n}x{n} binning, which the header does not state"));
                    } else {
                        bad.push(format!(
                            "the WCS scale ({w:.3}\") and the optics of the header ({e:.3}\" per pixel{}) differ by {:.0}%",
                            if binning > 1.0 { format!(", {:.3}\" with the binning", e * binning) } else { String::new() },
                            (w / e - 1.0).abs() * 100.0
                        ));
                    }
                }
            }
        }
        None if !optics_missing.is_empty() => {
            c.limit(format!(
                "compatibility with the optics is not evaluable: the header lacks {}",
                optics_missing.join(", ")
            ));
        }
        None => c.limit(format!("compatibility with the optics is not evaluable: {}", unreliable.join("; "))),
    }
    match from_stars {
        Some((r, e)) if (r - 1.0).abs() > (3.0 * e).max(0.005) => {
            let objects = if stars.is_some_and(|s| s.position_only_associations > 0) {
                "catalogue positions"
            } else {
                "catalogued stars"
            };
            bad.push(format!(
                "the {objects} say the true scale is {:.4} times the WCS one (uncertainty {e:.4}): {:.4}\" per pixel",
                r,
                w * r
            ));
        }
        Some((r, e)) => {
            c.saw(format!(
                "the catalogue positions agree with the WCS scale with a scale ratio of {r:.4} (uncertainty {e:.4})"
            ));
            if !bad.is_empty() {
                c.saw("the catalogue positions support the WCS, so if the scales differ the suspect is the optics in the header");
            }
        }
        None => {
            c.limit("no catalogue positions were compared, so the scale was not confirmed independently of the header")
        }
    }
    if let Some(Fit { model, .. }) = stars
        && model.scale_ratio.is_none()
    {
        c.limit("too few associations to fit a scale from catalogue positions");
    }
    if !bad.is_empty() {
        c.fix(
            "decide which one is wrong: the focal length and binning in the header describe the setup the acquisition \
             program thought it had, the WCS describes what a solver measured. If the positions agree with the WCS, correct \
             the optical keywords; if not, solve the image again",
        );
        return c.measured(m).say(Status::Fail, bad.join("; "));
    }
    if !warn.is_empty() {
        c.fix("add the real binning to the header, or check which pixel size XPIXSZ holds (binned or not)");
        return c.measured(m).say(Status::Warning, warn.join("; "));
    }
    let how = match (optics.is_some(), from_stars.is_some()) {
        (true, true) => "the optics in the header and the catalogue positions agree with it",
        (true, false) => "the optics in the header agree with it. No catalogue positions were compared",
        (false, true) => "the catalogue positions agree with it. The header lacks optical parameters",
        (false, false) => "present, but neither the optics nor catalogue positions were available to confirm it",
    };
    c.measured(m).say(Status::Ok, format!("{w:.4}\" per pixel: {how}"))
}
