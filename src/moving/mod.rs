//! `astrocrab moving`: what moves between exposures of the same sky, and what the data that exist say about it.
//! The method and its limits are in docs/moving.md. The exposures are only read.
mod animate;
pub(crate) mod frames;
pub(crate) mod geometry;
mod gif;
mod known;
pub(crate) mod link;
mod report;

use crate::geo::Observatory;
use chrono::{DateTime, Utc};
use frames::{Det, Exposure, Fate, Load, Supplied};
use geometry::Plane;
use known::{Contrast, Ephemeris, Identity, Observer, Seen};
use link::{Fit, Params, Point};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Options {
    /// FITS images of the same sky taken at different times (.fits, .fits.fz or .fits.gz), each with a WCS and a date. At
    /// least three with a date are needed to say anything about a motion. They are only read, never written
    #[arg(required = true, value_name = "FITS")]
    files: Vec<String>,
    /// CSV with the columns file and utc (and exposure_s) that gives the time of an exposure: for files that have none, or
    /// to simulate a sequence. The time is taken as the middle of the exposure and the report says it was supplied
    #[arg(long, value_name = "CSV")]
    times: Option<PathBuf>,
    /// Ephemeris to compare the tracks with (CSV, see docs/moving.md): minor bodies or artificial satellites as seen from a
    /// stated observer. Can be repeated. A satellite is only compared if the observer is the same as the image's
    #[arg(long, value_name = "CSV")]
    ephemeris: Vec<PathBuf>,
    /// Also ask SkyBoT and JPL Small-Body Identification about the candidates at several epochs (needs the network and an
    /// observatory code). A service that does not answer is said, never taken for an empty sky
    #[arg(long)]
    online: bool,
    /// Where the camera was: IAU/MPC observatory code, space telescopes included (C51 is WISE). Without it the code comes from
    /// the header (OBSCODE, MPCCODE); a telescope in space with no code is never taken for one on the ground
    #[arg(long)]
    observatory: Option<Observatory>,
    /// Where the camera was on the ground: LATITUDE,LONGITUDE,HEIGHT_M (degrees, east positive, WGS84 metres)
    #[arg(long, value_name = "LAT,LON,H", conflicts_with = "observatory", allow_hyphen_values = true)]
    site: Option<String>,
    /// How far a source may be from the line of a track, in arcseconds [default: 2 pixels]
    #[arg(long, value_name = "ARCSEC", value_parser = tolerance)]
    tolerance: Option<f64>,
    /// How far a candidate must move over the whole set to count as a motion, in arcseconds [default: 3 times the tolerance]
    #[arg(long, value_name = "ARCSEC", value_parser = tolerance)]
    min_motion: Option<f64>,
    /// Fastest motion looked for, in arcseconds per hour
    #[arg(long, default_value_t = 1800.0, value_name = "ARCSEC/H", value_parser = rate)]
    max_rate: f64,
    /// Fewest exposures of a track. With three exposures, no exposure can be missing
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(3..))]
    min_frames: Option<u16>,
    /// Distance on the sensor, in pixels, at which two sources are the same pixel
    #[arg(long, default_value_t = 1.0, value_name = "PIXELS", value_parser = pixels)]
    pixel_tolerance: f64,
    /// How far an ephemeris or a service may be from the track at an epoch to agree, in arcseconds [default: 2 times the
    /// tolerance, and at least 3]
    #[arg(long, value_name = "ARCSEC", value_parser = tolerance)]
    match_tolerance: Option<f64>,
    /// With --online: most candidates to ask the services about, and epochs of each (the services are shared and slow)
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u16).range(1..=50))]
    online_candidates: u16,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u16).range(2..=5))]
    online_epochs: u16,
    /// Least signal to noise of a source
    #[arg(long, default_value_t = 5.0, value_parser = sigmas)]
    threshold: f32,
    /// Fewest connected pixels of a source
    #[arg(long, default_value_t = 3, value_name = "PIXELS", value_parser = clap::value_parser!(u32).range(1..))]
    min_size: u32,
    /// Times that the whole search is run again on the same sources moved at random, to count the tracks that chance makes. 0 skips it
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u16).range(0..=20))]
    control_trials: u16,
    /// Threads to use. By default, all there are
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Write the report as JSON (schema astrocrab.moving) on the standard output instead of text
    #[arg(long)]
    json: bool,
    /// Also write the JSON report to this file
    #[arg(long, value_name = "JSON")]
    report: Option<PathBuf>,
    /// Write the pending candidates to a CSV: one row for each exposure, with its date and position
    #[arg(long, value_name = "CSV")]
    candidates: Option<PathBuf>,
    /// Write the check animation (.gif): the exposures on one patch of the sky, north up, with the candidates marked.
    /// It is made from the pixels of the FITS files only
    #[arg(long, value_name = "GIF")]
    animation: Option<PathBuf>,
    /// Cut the animation around this candidate (its number, from 1) instead of the whole field
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
    animation_candidate: Option<u16>,
    /// Longest side of the animation, in pixels
    #[arg(long, default_value_t = 640, value_name = "PIXELS", value_parser = clap::value_parser!(u16).range(64..=4096))]
    animation_size: u16,
    /// Time that each exposure stays on the screen, in milliseconds
    #[arg(long, default_value_t = 900, value_name = "MS", value_parser = clap::value_parser!(u16).range(20..=10_000))]
    animation_delay: u16,
}

fn sigmas(s: &str) -> Result<f32, String> {
    s.parse().ok().filter(|x| (2.0..=1000.0).contains(x)).ok_or("expected a number from 2 to 1000".into())
}
fn tolerance(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (0.01..=3600.0).contains(x)).ok_or("expected arcseconds from 0.01 to 3600".into())
}
fn rate(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|x| (1.0..=3_600_000.0).contains(x))
        .ok_or("expected arcseconds per hour from 1 to 3600000".into())
}
fn pixels(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (0.1..=20.0).contains(x)).ok_or("expected a number of pixels from 0.1 to 20".into())
}

/// A line that sources follow, and what is known of it.
pub struct Candidate {
    pub id: usize,
    /// Sources of the track, by time
    pub members: Vec<usize>,
    pub fit: Fit,
    pub track: link::Track,
    pub missing: Vec<(usize, String)>,
    pub contrasts: Vec<Contrast>,
    pub identity: Identity,
    pub ambiguous: bool,
    /// What the services said, for the report: (source, exposure, status, detail, objects near the track)
    pub service_log: Vec<(String, usize, String, Option<String>, usize)>,
}

/// Everything that a run found.
pub struct Run {
    pub exposures: Vec<Exposure>,
    pub unusable: Vec<(String, String)>,
    pub all: Vec<Det>,
    pub plane: Plane,
    pub params: Params,
    pub match_tolerance: f64,
    pub observer: Observer,
    pub observer_from: String,
    pub dated: Vec<usize>,
    pub statics: usize,
    pub defects: link::Defects,
    pub search: Option<link::Search>,
    pub candidates: Vec<Candidate>,
    pub control: Option<Vec<usize>>,
    pub ephemerides: Vec<(String, usize, usize, Option<String>, Observer)>,
    pub services: Vec<String>,
    pub notes: Vec<String>,
    pub incomplete: Vec<String>,
    pub elapsed: std::time::Duration,
    pub steps: Vec<(&'static str, std::time::Duration)>,
}

fn refuse_outputs(o: &Options) -> Result<(), String> {
    let outs: Vec<(&str, &PathBuf)> =
        [("report", &o.report), ("candidates", &o.candidates), ("animation", &o.animation)]
            .into_iter()
            .filter_map(|(w, p)| p.as_ref().map(|p| (w, p)))
            .collect();
    for (what, p) in &outs {
        if p.as_os_str().is_empty() || p.is_dir() {
            return Err(format!("--{what}: {} is not a file name", p.display()));
        }
        if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty())
            && !dir.is_dir()
        {
            return Err(format!("--{what}: the folder {} does not exist", dir.display()));
        }
        for input in
            o.files.iter().chain(o.times.iter().map(|t| t.to_string_lossy().into_owned()).collect::<Vec<_>>().iter())
        {
            crate::fits::refuse_over_image(what, input, p)?;
        }
        for e in &o.ephemeris {
            same_file(what, &e.to_string_lossy(), p)?;
        }
        if let Some(t) = &o.times {
            same_file(what, &t.to_string_lossy(), p)?;
        }
        for (w2, p2) in &outs {
            if w2 != what && p == p2 {
                return Err(format!("--{what} and --{w2} are the same file"));
            }
        }
    }
    Ok(())
}

/// An output must not be an input of any kind, even by another name.
fn same_file(what: &str, input: &str, out: &Path) -> Result<(), String> {
    if crate::fits::same_file(input, out) {
        return Err(format!(
            "--{what}: {} is an input of this command ({input}), which never writes over its inputs",
            out.display()
        ));
    }
    Ok(())
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let started = std::time::Instant::now();
    refuse_outputs(o)?;
    let threads = o.threads.map_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()), usize::from);
    for f in &o.files {
        if std::fs::metadata(f).is_err() {
            return Err(format!("{f}: cannot read the file"));
        }
    }
    {
        let mut seen = std::collections::HashSet::new();
        for f in &o.files {
            let key = std::fs::canonicalize(f).map_err(|e| format!("{f}: {e}"))?;
            if !seen.insert(key) {
                return Err(format!("{f} is given twice: an exposure counts once"));
            }
        }
    }
    let supplied = o.times.as_deref().map(Supplied::read).transpose()?;
    if let Some(s) = &supplied {
        let unused = s.unused(&o.files);
        if !unused.is_empty() {
            return Err(format!("--times: {} do not match any input file", unused.join(", ")));
        }
    }
    let ephemerides: Vec<Ephemeris> = o.ephemeris.iter().map(|p| Ephemeris::read(p)).collect::<Result<_, _>>()?;
    let mut steps = vec![];
    let mut clock = std::time::Instant::now();
    let mut step = |name: &'static str, steps: &mut Vec<_>| {
        steps.push((name, clock.elapsed()));
        clock = std::time::Instant::now();
    };

    // 1. Exposures
    let load = Load {
        threshold: o.threshold,
        min_size: o.min_size as usize,
        threads,
        part: None,
        supplied: supplied.as_ref(),
        spare: Default::default(),
    };
    let (mut exposures, mut unusable) = (vec![], vec![]);
    for f in &o.files {
        match frames::load(f, exposures.len(), &load) {
            Ok(e) => exposures.push(e),
            Err(why) => unusable.push((f.clone(), why)),
        }
    }
    // The pixels kept for the next exposure are not needed any more: free them before linking, queries and the animation.
    drop(load);
    step("exposures and sources", &mut steps);
    let mut notes: Vec<String> = vec![];
    let mut incomplete: Vec<String> = vec![];
    for (f, why) in &unusable {
        incomplete.push(format!("{f} was not used: {why}"));
    }
    if exposures.is_empty() {
        return Err(format!(
            "no exposure could be used: {}",
            unusable.first().map(|u| u.1.clone()).unwrap_or_default()
        ));
    }
    for e in &exposures {
        if let Some(p) = &e.time_problem {
            incomplete.push(format!("{} has no usable date, so it takes no part in a track: {p}", e.file));
        }
        notes.extend(e.notes.iter().map(|n| format!("{}: {n}", e.file)));
    }
    // Time: seconds after the earliest dated exposure, exposures in order of time
    let mut dated: Vec<usize> = exposures.iter().filter(|e| e.time.is_some()).map(|e| e.index).collect();
    dated.sort_by_key(|i| exposures[*i].time.as_ref().map(|t| t.utc));
    if let Some(&first) = dated.first() {
        let t0 = exposures[first].time.as_ref().map(|t| t.utc).unwrap_or_default();
        for &i in &dated {
            let t = exposures[i].time.as_ref().map(|t| t.utc).unwrap_or(t0);
            exposures[i].t = (t - t0).num_microseconds().unwrap_or(0) as f64 / 1e6;
        }
    }
    // Observer
    let (observer, observer_from) = Observer::of_image(o.observatory, o.site.as_deref(), &exposures[0].image.header)?;
    // 2. One plane for all
    let centres: Vec<(f64, f64)> = exposures.iter().map(|e| e.centre).collect();
    let plane = Plane::around(&centres).ok_or("the exposures do not point at the same part of the sky")?;
    let field = exposures.iter().map(|e| crate::geo::Position { ra: e.centre.0, dec: e.centre.1 }).collect::<Vec<_>>();
    let widest = field.iter().flat_map(|a| field.iter().map(|b| a.separation(b))).fold(0.0, f64::max);
    if widest > 20.0 * 3600.0 {
        return Err(format!("the exposures point {:.0} degrees apart: they are not the same sky", widest / 3600.0));
    }
    let mut all: Vec<Det> = vec![];
    let mut by: Vec<Vec<usize>> = vec![];
    for e in &mut exposures {
        let mut ids = vec![];
        for mut d in std::mem::take(&mut e.dets) {
            let Some((xi, eta)) = plane.project(d.ra, d.dec) else { continue };
            (d.xi, d.eta) = (xi, eta);
            ids.push(all.len());
            all.push(d);
        }
        by.push(ids);
    }
    let scales: Vec<f64> = {
        let mut s: Vec<f64> = exposures.iter().map(|e| e.scale).collect();
        s.sort_by(f64::total_cmp);
        s
    };
    let scale = scales[scales.len() / 2].max(1e-3);
    let tol = o.tolerance.unwrap_or(2.0 * scale);
    let min_frames = o.min_frames.map_or_else(|| 3usize.max(dated.len().div_ceil(2)), usize::from);
    let params = Params {
        tol,
        pix_tol: o.pixel_tolerance,
        min_motion: o.min_motion.unwrap_or(3.0 * tol),
        max_rate: o.max_rate / 3600.0,
        min_frames,
        budget: 300_000_000,
    };
    let match_tolerance = o.match_tolerance.unwrap_or((2.0 * tol).max(3.0));

    // 3. What is fixed
    let defects = link::mark_defects(&exposures, &mut all, &by, &params);
    let statics = link::mark_static(&exposures, &mut all, &by, &params);
    step("fixed sources and sensor defects", &mut steps);

    // 4. Tracks
    let mut search = None;
    let mut candidates = vec![];
    let mut control = None;
    if dated.len() >= 3 {
        let slot_of: std::collections::HashMap<usize, usize> = dated.iter().enumerate().map(|(s, e)| (*e, s)).collect();
        let times: Vec<f64> = dated.iter().map(|i| exposures[*i].t).collect();
        let points: Vec<Point> = by
            .iter()
            .enumerate()
            .flat_map(|(f, ids)| ids.iter().map(move |i| (f, *i)))
            .filter(|(f, i)| slot_of.contains_key(f) && all[*i].fate == Fate::Free)
            .map(|(f, i)| Point { id: i, slot: slot_of[&f], xi: all[i].xi, eta: all[i].eta, err: all[i].error_arcsec })
            .collect();
        let found = link::search(&points, &times, &params);
        if !found.complete {
            incomplete.push(format!(
                "the search stopped after {} pairs of sources (the limit): tracks may be missing. Raise --threshold or lower --max-rate",
                found.pairs
            ));
        }
        let mut tracks: Vec<link::Track> = found.tracks.clone();
        // The most exposures first, then the brightest: the first ones are the least likely to be chance
        let median_snr = |t: &link::Track| {
            let mut v: Vec<f64> = t.members.iter().map(|m| all[points[*m].id].snr).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        tracks.sort_by(|a, b| b.members.len().cmp(&a.members.len()).then(median_snr(b).total_cmp(&median_snr(a))));
        for (n, t) in tracks.into_iter().enumerate() {
            let mut members: Vec<usize> = t.members.iter().map(|m| points[*m].id).collect();
            members.sort_by(|a, b| exposures[all[*a].frame].t.total_cmp(&exposures[all[*b].frame].t));
            for m in &members {
                all[*m].fate = Fate::Track(n + 1);
            }
            let ambiguous = !t.competing.is_empty() || !t.crowded.is_empty();
            candidates.push(Candidate {
                id: n + 1,
                members,
                fit: t.fit.clone(),
                track: t,
                missing: vec![],
                contrasts: vec![],
                identity: Identity { status: "not_evaluated", text: String::new(), citations: vec![] },
                ambiguous,
                service_log: vec![],
            });
        }
        // Why each exposure is not in a track
        for c in &mut candidates {
            for e in &exposures {
                if c.members.iter().any(|m| all[*m].frame == e.index) {
                    continue;
                }
                let why = if e.time.is_none() {
                    "it has no date, so the line cannot be placed in it".to_string()
                } else {
                    let (xi, eta) = c.fit.at(e.t);
                    let (ra, dec) = plane.deproject(xi, eta);
                    match e.image.sky().to_pixel(ra, dec) {
                        Some((x, y)) if e.covers(ra, dec, 0.0) => {
                            let edge = x.min(y).min(e.image.width + 1.0 - x).min(e.image.height + 1.0 - y);
                            let near = if edge < 5.0 { " (within 5 pixels of the edge)" } else { "" };
                            // A source that was detected but was not taken for this track is said, with what became of it
                            let (pxi, peta) = c.fit.at(e.t);
                            let nearest = all
                                .iter()
                                .filter(|d| d.frame == e.index)
                                .map(|d| ((d.xi - pxi).hypot(d.eta - peta), d))
                                .min_by(|a, b| a.0.total_cmp(&b.0));
                            match nearest {
                                Some((r, d)) if r <= 4.0 * params.tol => format!(
                                    "the predicted pixel is ({x:.1}, {y:.1}){near}; the nearest detected source is {r:.1} arcsec away (S/N {:.0}{}), {} the {:.1} arcsec tolerance; it was {}, so it was not taken for this object",
                                    d.snr,
                                    if d.flags.is_empty() {
                                        String::new()
                                    } else {
                                        format!(", {}", d.flags.join(", "))
                                    },
                                    if r <= params.tol { "within" } else { "beyond" },
                                    params.tol,
                                    match d.fate {
                                        Fate::Static => "taken for a source fixed in the sky".to_string(),
                                        Fate::Defect(k) => format!("taken for a sensor defect ({k})"),
                                        Fate::Track(_) => "part of another track".to_string(),
                                        Fate::Free => "left free".to_string(),
                                    }
                                ),
                                _ => format!(
                                    "no source within {:.1} arcsec of the predicted pixel ({x:.1}, {y:.1}){near}: not detected at S/N {}, which does not mean that nothing is there",
                                    params.tol, o.threshold
                                ),
                            }
                        }
                        _ => format!(
                            "the predicted position ({ra:.5}, {dec:.5}) is outside this exposure: it was not covered"
                        ),
                    }
                };
                c.missing.push((e.index, why));
            }
        }
        // Chance: the same search on sources moved at random
        if o.control_trials > 0 && points.len() <= 300_000 {
            let mut counts = vec![];
            let mut s = 0x9E37_79B9_7F4A_7C15u64;
            let mut rand = move || {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 11) as f64 / (1u64 << 53) as f64
            };
            let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for p in &points {
                (x0, x1, y0, y1) = (x0.min(p.xi), x1.max(p.xi), y0.min(p.eta), y1.max(p.eta));
            }
            let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
            for _ in 0..o.control_trials {
                let shifts: Vec<(f64, f64)> =
                    (0..times.len()).map(|_| (w * (0.2 + 0.6 * rand()), h * (0.2 + 0.6 * rand()))).collect();
                let moved: Vec<Point> = points
                    .iter()
                    .map(|p| {
                        let (dx, dy) = shifts[p.slot];
                        Point {
                            xi: x0 + (p.xi - x0 + dx).rem_euclid(w),
                            eta: y0 + (p.eta - y0 + dy).rem_euclid(h),
                            ..*p
                        }
                    })
                    .collect();
                counts.push(link::search(&moved, &times, &params).tracks.len());
            }
            let mean = counts.iter().sum::<usize>() as f64 / counts.len().max(1) as f64;
            if mean >= 0.5 * found.tracks.len() as f64 && mean >= 1.0 {
                notes.push(format!(
                    "chance alone makes about {mean:.0} tracks like these (the control found {counts:?}) against {} in the images: most of the candidates are expected by chance. Restrict --max-rate to the motions that matter, raise --threshold, or give --min-frames",
                    found.tracks.len()
                ));
            }
            control = Some(counts);
        }
        search = Some(found);
    } else {
        incomplete.push(format!(
            "{} exposures have a usable date: at least 3 are needed to say that something moves",
            dated.len()
        ));
    }
    step("tracks", &mut steps);

    // 5. What is known
    let mut services_note = vec![];
    let mut eph_info = vec![];
    for c in &mut candidates {
        let seen: Vec<Seen> = c
            .members
            .iter()
            .map(|m| {
                let d = &all[*m];
                let utc = exposures[d.frame].time.as_ref().map(|t| t.utc).unwrap_or_default();
                Seen { frame: d.frame, ms: utc.timestamp_millis(), ra: d.ra, dec: d.dec }
            })
            .collect();
        let rule = known::Rule { tolerance: match_tolerance, v: c.fit.v, sigma_v: c.fit.sigma_v };
        for e in &ephemerides {
            let (found, _) = known::against_file(e, &seen, &observer, &rule);
            c.contrasts.extend(found);
        }
    }
    for e in &ephemerides {
        eph_info.push((e.file.clone(), e.bodies.len(), e.rows, e.source.clone(), e.observer.clone()));
        if e.observer == Observer::Unknown {
            notes.push(format!("{}: the ephemeris does not say who observes it (add `# observer:`): satellites are not compared with it", e.file));
        }
    }
    if o.online {
        if candidates.is_empty() {
            services_note.push("no candidate, so no service was asked".to_string());
        } else {
            match report::ask_online(o, &exposures, &all, &mut candidates, &observer, match_tolerance, &mut incomplete)
            {
                Ok(n) => services_note.extend(n),
                Err(why) => {
                    services_note.push(why.clone());
                    incomplete.push(format!("the Solar System services were not used: {why}"));
                }
            }
        }
    }
    for c in &mut candidates {
        c.identity = known::conclude(c.ambiguous, &c.contrasts);
    }
    step("comparison with known data", &mut steps);
    let run = Run {
        exposures,
        unusable,
        all,
        plane,
        params,
        match_tolerance,
        observer,
        observer_from,
        dated,
        statics,
        defects,
        search,
        candidates,
        control,
        ephemerides: eph_info,
        services: services_note,
        notes,
        incomplete,
        elapsed: started.elapsed(),
        steps,
    };
    report::finish(o, run, verbose, threads)
}

pub(crate) fn utc_text(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
