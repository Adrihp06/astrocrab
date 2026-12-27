//! Relate repeated sky positions, motion, detector structure and catalogue coverage.
//! A candidate is a place for review. No network and no automatic discoveries.
mod coverage;

use crate::compare::assoc;
use crate::geo::Position;
use crate::moving::{
    frames::{Det, Fate},
    geometry::Plane,
    link,
};
use crate::observations::{self, Inputs, Output, Series};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    input: Inputs,
    /// Inspect a particular position in degrees or sexagesimal, even if it is empty
    #[arg(long,num_args=2,allow_hyphen_values=true,value_names=["RA","DEC"],conflicts_with_all=["unknown","selection"])]
    sky: Option<Vec<String>>,
    /// Inspect a target saved by the native viewer. Requires a matching input
    #[arg(long, value_name = "JSON", conflicts_with = "unknown")]
    selection: Option<PathBuf>,
    /// Examine unresolved or doubtful positions from a complete unknown --json run
    #[arg(long, value_name = "JSONL")]
    unknown: Option<PathBuf>,
    /// Local catalogue in an annotate format. Repeat for more. A file cannot certify survey depth
    #[arg(long, value_name = "FILE")]
    catalogue: Vec<PathBuf>,
    /// Match radius in arcseconds. Default is 1.5 times the median pixel scale
    #[arg(long, value_name = "ARCSEC")]
    radius: Option<f64>,
    /// Minimum detection signal to noise in each exposure
    #[arg(long, default_value_t = 5.)]
    threshold: f32,
    /// Maximum speed screened on a linear track of at least three exposures
    #[arg(long, default_value_t = 1800., value_name = "ARCSEC/H")]
    max_rate: f64,
    /// Dated detections for a linear track. Default is four when possible, otherwise three
    #[arg(long,value_parser=clap::value_parser!(u16).range(3..))]
    track_frames: Option<u16>,
    /// Minimum number of independent clean detections at distinct dates
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u16).range(2..))]
    min_frames: u16,
    /// Show only clean repeats without catalogue counterparts in the text and CSV. The JSON retains all evidence
    #[arg(long)]
    review: bool,
    #[command(flatten)]
    output: Output,
}

struct Target {
    pos: Position,
    saved: Option<Value>,
    seed: Option<usize>,
}
fn pos(d: &Det) -> Position {
    Position { ra: d.ra, dec: d.dec }
}

struct Field {
    input: Series<()>,
    all: Vec<Det>,
    by: Vec<Vec<usize>>,
    tracks: Vec<Value>,
    defects: Vec<Value>,
    motion: &'static str,
    track_frames: usize,
}

impl Field {
    fn build(mut input: Series<()>, radius: f64, max_rate: f64, want: Option<u16>) -> Result<Self, String> {
        let dates = input.dated();
        let mut all = Vec::new();
        let mut by = Vec::new();
        let mut good = Vec::new();
        let centres: Vec<_> = input.frames.iter().map(|f| f.centre).collect();
        let plane = Plane::around(&centres).ok_or("images must cover the same field")?;
        for i in 0..input.frames.len() {
            let usable = input.eligible(i);
            let f = &mut input.frames[i];
            if Position::new(f.centre.0, f.centre.1)?.separation(&Position::new(centres[0].0, centres[0].1)?)
                > 20. * 3600.
            {
                return Err("choose exposures within 20 degrees of one field".into());
            }
            let mut ids = Vec::new();
            for mut d in std::mem::take(&mut f.dets) {
                let Some((x, y)) = plane.project(d.ra, d.dec) else { continue };
                if !x.is_finite() || !y.is_finite() {
                    continue;
                }
                (d.xi, d.eta) = (x, y);
                ids.push(all.len());
                all.push(d);
            }
            good.push(if usable { ids.clone() } else { vec![] });
            ids.sort_by(|&a, &b| all[a].dec.total_cmp(&all[b].dec));
            by.push(ids);
        }
        let track_frames = want.map_or(dates.len().clamp(3, 4), usize::from);
        let params = link::Params {
            tol: radius,
            pix_tol: 1.,
            min_motion: 3. * radius,
            max_rate: max_rate / 3600.,
            min_frames: track_frames,
            budget: 20_000_000,
        };
        let mut tracks = vec![];
        let mut defects = vec![];
        let mut motion = "insufficient_epochs";
        if dates.len() >= 3 {
            let flagged = link::mark_defects(&input.frames, &mut all, &good, &params);
            for item in flagged.items {
                defects.push(json!({"kind":item.kind,"reason":item.evidence,"detections":item.ids.iter().map(|i|i+1).collect::<Vec<_>>()}))
            }
        }
        if dates.len() >= track_frames {
            link::mark_static_in(&input.frames, &mut all, &good, &params, |i| input.eligible(i));
            let times: Vec<_> = dates.iter().map(|i| input.frames[*i].t).collect();
            let mut points = vec![];
            for (slot, i) in dates.iter().enumerate() {
                for &id in &good[*i] {
                    let d = &all[id];
                    if d.fate == Fate::Free {
                        points.push(link::Point { id, slot, xi: d.xi, eta: d.eta, err: d.error_arcsec });
                    }
                }
            }
            let found = link::search(&points, &times, &params);
            motion = if found.complete { "screened" } else { "pair_budget_exhausted" };
            for (k, t) in found.tracks.iter().enumerate() {
                let members: Vec<_> = t
                    .members
                    .iter()
                    .map(|m| {
                        let id = points[*m].id;
                        let d = &mut all[id];
                        d.fate = Fate::Track(k + 1);
                        json!({"detection":id+1,"frame":d.frame+1,"ra":d.ra,"dec":d.dec,"flags":d.flags,"snr":d.snr,"x":d.x,"y":d.y})
                    })
                    .collect();
                tracks.push(json!({"id":k+1,"detections":members,"speed_arcsec_h":t.fit.rate()*3600.,
                    "rms_arcsec":t.fit.rms,"ambiguous":!t.competing.is_empty() || !t.crowded.is_empty()}));
            }
        }
        Ok(Self { all, by, input, tracks, defects, motion, track_frames })
    }

    fn near(&self, i: usize, p: Position, r: f64) -> Vec<usize> {
        let ids = &self.by[i];
        let dr = r / 3600. + 1e-10;
        let lo = ids.partition_point(|&k| self.all[k].dec < p.dec - dr);
        let hi = ids.partition_point(|&k| self.all[k].dec <= p.dec + dr);
        ids[lo..hi].iter().copied().filter(|&k| pos(&self.all[k]).separation(&p) <= r).collect()
    }

    fn targets(&self, o: &Options, r: f64) -> Result<Vec<Target>, String> {
        let one = |pos| Ok(vec![Target { pos, saved: None, seed: None }]);
        if let Some(s) = &o.sky {
            return one(Position::parse(&s[0], &s[1])?);
        }
        if let Some(path) = &o.selection {
            return one(observations::selection(path, &self.input.frames)?);
        }
        if let Some(path) = &o.unknown {
            return coverage::saved(path, self);
        }
        // A later exposure can introduce a candidate missing from the first.
        // Do not collapse neighbours within the same frame or chain a series
        // of small offsets into an arbitrarily large matching radius.
        let mut seen = vec![false; self.all.len()];
        let mut order: Vec<_> = (0..self.input.frames.len()).collect();
        order.sort_by_key(|i| !self.input.eligible(*i));
        let mut targets = vec![];
        let mut seen_tracks = std::collections::HashSet::new();
        for (k, &i) in order.iter().enumerate() {
            for &id in &self.by[i] {
                if seen[id] {
                    continue;
                }
                if let Fate::Track(n) = self.all[id].fate
                    && !seen_tracks.insert(n)
                {
                    continue;
                }
                let p = pos(&self.all[id]);
                targets.push(Target { pos: p, saved: None, seed: Some(id) });
                for &j in &order[k + 1..] {
                    for found in self.near(j, p, r) {
                        seen[found] = true
                    }
                }
            }
        }
        Ok(targets)
    }
}

#[derive(Serialize)]
struct Record {
    frame: usize,
    state: &'static str,
    detections: Vec<Hit>,
}
#[derive(Serialize)]
struct Hit {
    id: usize,
    ra: f64,
    dec: f64,
    x: f64,
    y: f64,
    separation_arcsec: f64,
    centroid_error_arcsec: f64,
    flux: f64,
    snr: f64,
    fwhm_px: f64,
    flags: Vec<&'static str>,
    track: Option<usize>,
    defect: Option<&'static str>,
}
#[derive(Serialize)]
struct ResultRow {
    id: usize,
    ra: f64,
    dec: f64,
    state: &'static str,
    counted: usize,
    masked_positions: usize,
    covered: usize,
    distinct_sensor_positions: bool,
    catalogue: &'static str,
    review: bool,
    action: &'static str,
    records: Vec<Record>,
    neighbours: Vec<Value>,
    saved_lookup: Option<Value>,
}

impl Field {
    fn evaluate(&self, n: usize, t: Target, r: f64, min: usize, c: &coverage::Local) -> ResultRow {
        let (catalogue, neighbours) = c.at(t.pos, r, t.saved.as_ref());
        let mut records = vec![];
        let mut counted = Vec::<usize>::new();
        let mut masked = Vec::new();
        let mut covered = 0;
        let (mut defect, mut track, mut ambiguous, mut artefact, mut found) = (false, false, false, false, false);
        for f in &self.input.frames {
            let i = f.index;
            let ids = self.near(i, t.pos, r);
            let eligible = self.input.eligible(i);
            let inside = f.covers(t.pos.ra, t.pos.dec, 0.);
            let clean_area = f.covers(t.pos.ra, t.pos.dec, 2.);
            if clean_area && eligible {
                covered += 1
            }
            let mut state = if !inside {
                "outside_field"
            } else if !clean_area {
                "edge"
            } else {
                "no_detection"
            };
            let mut hits = vec![];
            for &id in &ids {
                let d = &self.all[id];
                let kind = if let Fate::Defect(k) = d.fate { Some(k) } else { None };
                let motion = if let Fate::Track(k) = d.fate { Some(k) } else { None };
                hits.push(Hit {
                    id: id + 1,
                    ra: d.ra,
                    dec: d.dec,
                    x: d.x,
                    y: d.y,
                    separation_arcsec: t.pos.separation(&pos(d)),
                    centroid_error_arcsec: d.error_arcsec,
                    flux: d.flux,
                    snr: d.snr,
                    fwhm_px: d.fwhm_px,
                    flags: d.flags.clone(),
                    track: motion,
                    defect: kind,
                });
                if !eligible {
                    state = "excluded_exposure";
                    continue;
                }
                found = true;
                let another = t.seed.is_some_and(|j| self.near(self.all[j].frame, pos(d), r).len() != 1);
                state = if ids.len() != 1 || another {
                    ambiguous = true;
                    "ambiguous"
                } else if kind.is_some() {
                    defect = true;
                    "sensor_pattern"
                } else if motion.is_some() {
                    track = true;
                    "motion"
                } else if clean_area
                    && d.flags.contains(&"bad_pixels")
                    && d.flags.iter().all(|v| matches!(*v, "bad_pixels" | "extended"))
                    && d.snr.is_finite()
                    && d.snr >= 7.0
                    && d.flux.is_finite()
                    && d.flux > 0.
                {
                    // A missing pixel can spoil flux and bias the centroid.
                    // Preserve positional evidence separately, never as a clean vote.
                    artefact = true;
                    masked.push(id);
                    "masked_position"
                } else if !clean_area || d.flags.iter().any(|s| *s != "extended") || !d.flux.is_finite() || d.flux <= 0.
                {
                    artefact = true;
                    "flagged"
                } else {
                    counted.push(id);
                    "measured"
                };
            }
            records.push(Record { frame: i + 1, state, detections: hits });
        }
        // Images registered on identical sensor coordinates do not test for a fixed pixel.
        let shifted = |ids: &[usize]| {
            ids.iter().enumerate().any(|(k, &i)| {
                ids[k + 1..].iter().any(|&j| {
                    let (a, b) = (&self.all[i], &self.all[j]);
                    let (fa, fb) = (&self.input.frames[a.frame], &self.input.frames[b.frame]);
                    fb.image.sky().to_pixel(a.ra, a.dec).is_some_and(|(x, y)| (x - a.x).hypot(y - a.y) > 3.)
                        && fa.image.sky().to_pixel(b.ra, b.dec).is_some_and(|(x, y)| (x - b.x).hypot(y - b.y) > 3.)
                })
            })
        };
        let dither = shifted(&counted);
        let masked_count = masked.len();
        let positional = if !masked.is_empty() && counted.len() < min && counted.len() + masked.len() >= min {
            masked.extend_from_slice(&counted);
            shifted(&masked)
        } else {
            false
        };
        let state = if ambiguous || (track && (!counted.is_empty() || artefact || defect)) {
            "ambiguous"
        } else if defect {
            "sensor_pattern"
        } else if track {
            "motion"
        } else if counted.len() >= min && !dither {
            "sensor_not_tested"
        } else if counted.len() >= min {
            "repeated"
        } else if positional {
            "masked_repeat"
        } else if artefact {
            "flagged"
        } else if !counted.is_empty() {
            "insufficient_repeats"
        } else if !found && covered == 0 {
            "unassessed"
        } else {
            "not_detected"
        };
        let partial = matches!(catalogue, "incomplete_catalogues" | "unverified_lookup_position_or_time");
        let listed = matches!(catalogue, "near_catalogue_entry" | "ambiguous_catalogues");
        let review = state == "repeated"
            && !partial
            && !listed
            && catalogue != "not_asked"
            && self.motion != "pair_budget_exhausted";
        let action = match state {
            "motion" => "check_ephemerides",
            "sensor_pattern" | "flagged" => "inspect_pixels",
            "masked_repeat" => "inspect_masks",
            "ambiguous" => "resolve_neighbours",
            "sensor_not_tested" => "obtain_dither",
            "repeated" if listed => "inspect_catalogue_context",
            "repeated" if partial => "repeat_lookup",
            "repeated" if catalogue == "not_asked" => "check_catalogues",
            "repeated" if !review => "check_motion",
            "repeated" => "review_images",
            _ => "obtain_exposures",
        };
        ResultRow {
            id: n,
            ra: t.pos.ra,
            dec: t.pos.dec,
            state,
            counted: counted.len(),
            masked_positions: masked_count,
            covered,
            distinct_sensor_positions: dither,
            catalogue,
            review,
            action,
            records,
            neighbours,
            saved_lookup: t.saved,
        }
    }
}

pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    o.output.check(&o.input.files[0])?;
    if !(0.001..=1e7).contains(&o.max_rate) {
        return Err("invalid --max-rate".into());
    }
    let input = observations::read_series(&o.input, o.threshold, verbose, |_, _| ())?;
    let mut scales: Vec<_> = input.frames.iter().map(|e| e.scale).collect();
    let radius = o.radius.unwrap_or_else(|| 1.5 * crate::aperture::median(&mut scales));
    if !(0.001..=3600.).contains(&radius) {
        return Err("use a radius between 0.001 and 3600 arcsec".into());
    }
    let field = Field::build(input, radius, o.max_rate, o.track_frames)?;
    let c = coverage::Local::new(assoc::load(&o.catalogue, None, o.input.threads())?, &field);
    let targets = field.targets(o, radius)?;
    let n = field.input.frames.len();
    let eligible = field.input.dated().len();
    if targets.len().saturating_mul(n) > 3_000_000 {
        return Err("over three million target-frame pairs. Split the target list or raise --threshold".into());
    }
    let mut results = Vec::with_capacity(targets.len());
    let mut counts = BTreeMap::new();
    let mut problems = eligible < n
        || !field.input.skipped.is_empty()
        || field.motion == "pair_budget_exhausted"
        || eligible < o.min_frames as usize
        || !c.c.notes.is_empty();
    for (i, t) in targets.into_iter().enumerate() {
        let row = field.evaluate(i + 1, t, radius, o.min_frames as usize, &c);
        *counts.entry(row.state).or_insert(0_u64) += 1;
        problems |= matches!(row.catalogue, "incomplete_catalogues" | "unverified_lookup_position_or_time");
        results.push(row);
    }
    let mut csv = csv::Writer::from_writer(Vec::new());
    csv.write_record([
        "id",
        "ra",
        "dec",
        "state",
        "clean_repeats",
        "masked_positions",
        "covered",
        "catalogue",
        "review",
        "action",
    ])
    .map_err(|e| e.to_string())?;
    let for_review = results.iter().filter(|r| r.review).count();
    let mut text = format!(
        "{eligible} of {} eligible, {} skipped. Motion: {}. Search radius {radius:.3} arcsec.\n{}, {for_review} for visual review. Catalogue absence alone cannot establish novelty.\n",
        observations::count(n, "exposure"),
        field.input.skipped.len(),
        field.motion,
        observations::count(results.len(), "position")
    );
    for line in &field.input.skipped {
        let _ = writeln!(text, "Skipped {}: {}", line["file"], line["reason"]);
    }
    for (i, p) in field.input.provenance.iter().enumerate().filter(|(_, p)| !p.excluded.is_empty()) {
        let _ = writeln!(text, "Exposure {} excluded: {}", i + 1, p.excluded.join(", "));
    }
    for (state, k) in &counts {
        let _ = writeln!(text, "{k:6}  {state}");
    }
    let _ = writeln!(
        text,
        "    ID   RA (deg)    Dec (deg)   clean/covered  image evidence      catalogue                 next"
    );
    for r in results.iter().filter(|r| !o.review || r.review) {
        let _ = writeln!(
            text,
            "{:6} {:11.6} {:+11.6}  {:4}/{:<4}      {:<19} {:<25} {}",
            r.id, r.ra, r.dec, r.counted, r.covered, r.state, r.catalogue, r.action
        );
        csv.serialize((
            r.id,
            r.ra,
            r.dec,
            r.state,
            r.counted,
            r.masked_positions,
            r.covered,
            r.catalogue,
            r.review,
            r.action,
        ))
        .map_err(|e| e.to_string())?;
    }
    let doc = json!({
        "schema":"astrocrab.investigate","version":1,"astrocrab":env!("CARGO_PKG_VERSION"),
        "controls":{"threshold":o.threshold,"radius_arcsec":radius,"min_frames":o.min_frames,"max_rate_arcsec_h":o.max_rate,"track_frames":field.track_frames},
        "frames":field.input.describe(),"skipped":field.input.skipped,"eligible":eligible,
        "catalogues":{"local":c.c.from,"notes":c.c.notes,"network":false},
        "motion_screen":field.motion,"tracks":field.tracks,"sensor_patterns":field.defects,
        "counts":counts,"for_review":for_review,"positions":results,
        "caution":"Matches are positional. Review does not establish a discovery. Coverage, depth and shared exposures may be incomplete.",
        "incomplete":problems
    });
    o.output.finish(&doc, csv, &text)?;
    Ok(ExitCode::from(if problems { 2 } else { 0 }))
}
