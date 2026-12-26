//! The words of the report: text, JSON, the CSV of candidates, and the call that makes the animation.
use super::animate::{self, Marker};
use super::frames::{Det, Exposure, Fate};
use super::geometry::position_angle;
use super::known::{self, Answer, Contrast, Observer, Seen};
use super::{Candidate, Options, Run, utc_text};
use crate::engine::{Engine, Question};
use crate::geo::{Observatory, Position};
use crate::model::clean;
use crate::sources::{self, Protocol};
use serde_json::{Value, json};
use std::process::ExitCode;
use std::sync::Arc;

const SCHEMA: &str = "astrocrab.moving";

fn r(v: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (v * k).round() / k
}

pub fn ask_online(
    o: &Options,
    ex: &[Exposure],
    all: &[Det],
    cands: &mut [Candidate],
    observer: &Observer,
    tol: f64,
    incomplete: &mut Vec<String>,
) -> Result<Vec<String>, String> {
    let observatory = match observer {
        Observer::Geocentre => Observatory::EARTH_CENTRE,
        Observer::Mpc(c) => c.parse::<Observatory>()?,
        other => {
            return Err(format!(
                "the services were not asked: the observer is {}. They take an observatory code, so give --observatory (C51 is WISE); a position on the ground is not enough, and the centre of the Earth is never assumed",
                other.describe()
            ));
        }
    };
    let mut sources: Vec<_> =
        sources::load()?.into_iter().filter(|s| matches!(s.protocol, Protocol::Skybot | Protocol::Jpl)).collect();
    let mut notes = vec![];
    if *observer == Observer::Geocentre {
        sources.retain(|s| s.protocol != Protocol::Jpl);
        notes.push(
            "JPL Small-Body Identification needs a topocentric code (never 500), so it was not asked".to_string(),
        );
    }
    if sources.is_empty() {
        return Err("no Solar System service is available to ask".into());
    }
    let limit = o.online_candidates as usize;
    let mut asked: Vec<(usize, usize)> = vec![]; // (candidate, member index)
    let mut questions = vec![];
    for (ci, c) in cands.iter().enumerate() {
        if ci >= limit {
            notes.push(format!(
                "candidate {} was not asked about: --online-candidates is {limit}, to spare the services",
                c.id
            ));
            continue;
        }
        let n = c.members.len();
        let want = (o.online_epochs as usize).min(n);
        let mut picks: Vec<usize> = (0..want).map(|k| if want == 1 { 0 } else { k * (n - 1) / (want - 1) }).collect();
        picks.dedup();
        for mi in picks {
            let d = &all[c.members[mi]];
            let Some(t) = ex[d.frame].time.as_ref() else { continue };
            asked.push((ci, mi));
            questions.push(Question { pos: Position { ra: d.ra, dec: d.dec }, error: tol, date: t.utc, observatory });
        }
    }
    if questions.is_empty() {
        return Ok(notes);
    }
    let engine = Arc::new(Engine::new(false)?);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let ids: Vec<String> = sources.iter().map(|s| s.id.clone()).collect();
    let reports = runtime.block_on(async {
        engine.recall_down();
        let got = engine.clone().look(sources, questions.clone(), None, |_| {}).await;
        engine.save_down();
        got
    });
    for (ci, c) in cands.iter_mut().enumerate() {
        let mut by_source: Vec<(String, Vec<Answer>)> = ids.iter().map(|i| (i.clone(), vec![])).collect();
        for (qi, (cj, mi)) in asked.iter().enumerate().filter(|(_, (cj, _))| *cj == ci) {
            let _ = cj;
            let frame = all[c.members[*mi]].frame;
            for rep in reports.get(qi).map(|v| v.as_slice()).unwrap_or(&[]) {
                let rows = rep.matches.iter().map(|m| (m.name.clone(), m.class.clone(), m.position)).collect();
                if let Some((_, v)) = by_source.iter_mut().find(|(s, _)| *s == rep.source) {
                    v.push(Answer { frame, status: rep.status, detail: rep.detail.clone(), rows });
                }
            }
        }
        let seen: Vec<Seen> = c
            .members
            .iter()
            .map(|m| {
                let d = &all[*m];
                Seen {
                    frame: d.frame,
                    ms: ex[d.frame].time.as_ref().map(|t| t.utc.timestamp_millis()).unwrap_or(0),
                    ra: d.ra,
                    dec: d.dec,
                }
            })
            .collect();
        for (source, answers) in by_source.iter().filter(|(_, a)| !a.is_empty()) {
            for a in answers {
                let near = a
                    .rows
                    .iter()
                    .filter(|(_, _, p)| {
                        seen.iter()
                            .find(|s| s.frame == a.frame)
                            .is_some_and(|s| p.separation(&Position { ra: s.ra, dec: s.dec }) <= tol)
                    })
                    .count();
                c.service_log.push((source.clone(), a.frame, format!("{:?}", a.status), a.detail.clone(), near));
            }
            let refs: Vec<&Answer> = answers.iter().collect();
            c.contrasts.extend(known::from_service(source, &seen, &refs, tol));
        }
    }
    // A question that was not answered is a gap in what was consulted, and the run says so
    let mut gaps: std::collections::BTreeMap<(String, String), usize> = Default::default();
    for c in cands.iter() {
        for (source, _, status, detail, _) in &c.service_log {
            if status != "Match" && status != "Empty" {
                let why = detail.as_deref().map(clean).unwrap_or_else(|| status.clone());
                *gaps.entry((source.clone(), why)).or_default() += 1;
            }
        }
    }
    for ((source, why), n) in gaps {
        incomplete.push(format!("{source} did not answer {n} of the questions about the candidates: {why}"));
    }
    Ok(notes)
}

fn detection_json(run: &Run, c: &Candidate, id: usize) -> Value {
    let d = &run.all[id];
    let e = &run.exposures[d.frame];
    let (fx, fy) = c.fit.at(e.t);
    json!({
        "exposure": d.frame + 1, "file": clean(&e.file), "utc": e.time.as_ref().map(|t| utc_text(t.utc)),
        "x": r(d.x, 3), "y": r(d.y, 3), "ra_deg": r(d.ra, 8), "dec_deg": r(d.dec, 8),
        "residual_arcsec": r((d.xi - fx).hypot(d.eta - fy), 3), "position_error_arcsec": r(d.error_arcsec, 3),
        "snr": r(d.snr, 1), "flux": d.flux, "fwhm_px": r(d.fwhm_px, 2), "ellipticity": r(d.ellipticity, 3),
        "flags": d.flags,
    })
}

fn contrast_json(c: &Contrast) -> Value {
    serde_json::to_value(c).unwrap_or(Value::Null)
}

fn candidate_json(run: &Run, c: &Candidate) -> Value {
    let f = &c.fit;
    let first = c.members.first().map(|m| run.exposures[run.all[*m].frame].t).unwrap_or(0.0);
    let last = c.members.last().map(|m| run.exposures[run.all[*m].frame].t).unwrap_or(0.0);
    let (rate, pa) = (f.rate() * 3600.0, position_angle(f.v.0, f.v.1));
    let sigma_rate = f.sigma_v * 3600.0;
    let sigma_pa = if f.rate() > 0.0 { (f.sigma_v / f.rate()).atan().to_degrees().min(180.0) } else { 180.0 };
    let at = |t: f64| {
        let (xi, eta) = f.at(t);
        let (ra, dec) = run.plane.deproject(xi, eta);
        json!({"ra_deg": r(ra, 8), "dec_deg": r(dec, 8)})
    };
    // The shape of the sources against the motion, where the sources are long enough to tell
    let trail: Vec<Value> = c
        .members
        .iter()
        .filter_map(|m| {
            let d = &run.all[*m];
            let e = &run.exposures[d.frame];
            let exposure = e.time.as_ref()?.exposure_s?;
            let expected = f.rate() * exposure / e.scale;
            let (x0, y0) = e.image.sky().to_pixel(d.ra, d.dec)?;
            let (ra, dec) = run.plane.deproject(d.xi + f.v.0 * 10.0, d.eta + f.v.1 * 10.0);
            let (x1, y1) = e.image.sky().to_pixel(ra, dec)?;
            let along = (y1 - y0).atan2(x1 - x0).to_degrees();
            let diff = ((d.angle - along).rem_euclid(180.0)).min(180.0 - (d.angle - along).rem_euclid(180.0));
            Some(
                json!({"exposure": d.frame + 1, "expected_trail_px": r(expected, 2), "ellipticity": r(d.ellipticity, 3),
                "long_axis_to_motion_deg": (d.ellipticity >= 0.25).then(|| r(diff, 1))}),
            )
        })
        .collect();
    json!({
        "id": c.id, "status": "pending_review",
        "meaning": "a source that changes place along a line between exposures. It is a measurement from these images, not an identification and not a discovery",
        "exposures_in_track": c.members.len(), "exposures_total": run.exposures.len(),
        "motion": {
            "rate_arcsec_per_hour": r(rate, 3), "rate_sigma_arcsec_per_hour": r(sigma_rate, 3),
            "rate_arcsec_per_minute": r(rate / 60.0, 4),
            "position_angle_deg": r(pa, 2), "position_angle_sigma_deg": r(sigma_pa, 2),
            "position_angle_meaning": "direction of motion, degrees from north towards east",
            "mu_alpha_cos_delta_arcsec_per_hour": r(f.v.0 * 3600.0, 3), "mu_delta_arcsec_per_hour": r(f.v.1 * 3600.0, 3),
            "from": run.exposures[run.all[c.members[0]].frame].time.as_ref().map(|t| utc_text(t.utc)),
            "to": run.exposures[run.all[*c.members.last().unwrap_or(&c.members[0])].frame].time.as_ref().map(|t| utc_text(t.utc)),
            "duration_s": r(last - first, 1), "displacement_arcsec": r(f.rate() * (last - first), 2),
            "start": at(first), "end": at(last),
            "model": "straight line at a steady rate on the tangent plane",
        },
        "fit": {"rms_arcsec": r(f.rms, 3), "position_sigma_arcsec": r(f.sigma_pos, 3), "tolerance_arcsec": run.params.tol},
        "detections": c.members.iter().map(|m| detection_json(run, c, *m)).collect::<Vec<_>>(),
        "missing": c.missing.iter().map(|(e, w)| json!({"exposure": e + 1, "file": clean(&run.exposures[*e].file), "why": w})).collect::<Vec<_>>(),
        "ambiguity": {
            "ambiguous": c.ambiguous,
            "rival_tracks": c.track.competing.iter().map(|(n, rms)| json!({"exposures": n, "rms_arcsec": r(*rms, 3)})).collect::<Vec<_>>(),
            "crowded_exposures": c.track.crowded.iter().map(|(s, n)| json!({"exposure": run.dated[*s] + 1, "sources_within_tolerance": n})).collect::<Vec<_>>(),
        },
        "trail_evidence": trail,
        "known_data": {"contrasts": c.contrasts.iter().map(contrast_json).collect::<Vec<_>>(),
            "service_answers": c.service_log.iter().map(|(s, f, st, d, n)| json!({"source": s, "exposure": f + 1, "status": st, "detail": d.as_deref().map(clean), "objects_within_tolerance": n})).collect::<Vec<_>>()},
        "identity": {"status": c.identity.status, "text": c.identity.text, "citations": c.identity.citations},
    })
}

fn exposure_json(e: &Exposure) -> Value {
    json!({
        "exposure": e.index + 1, "file": clean(&e.file), "sha256": e.sha256, "part": e.image.part,
        "width": e.image.width, "height": e.image.height, "arcsec_per_pixel": r(e.scale, 4),
        "centre": {"ra_deg": r(e.centre.0, 6), "dec_deg": r(e.centre.1, 6)},
        "time": e.time.as_ref().map(|t| json!({"utc": utc_text(t.utc), "meaning": "middle of the exposure", "source": t.source,
            "supplied_by_user": t.supplied, "exposure_s": t.exposure_s, "how": t.how})),
        "no_time_because": e.time_problem, "seconds_after_first": e.time.as_ref().map(|_| r(e.t, 3)),
        "sky_level": e.sky_level, "noise": e.noise, "fwhm_px": r(e.fwhm_px, 2),
    })
}

fn limits() -> Vec<&'static str> {
    vec![
        "motion is fitted as a straight line at a steady rate on the sky: a long arc, a close approach or a fast mover curves, and then the fit is poor or the track is lost",
        "a source can only be a mover if it is detected in at least 3 exposures above the threshold; a faint or crowded one is not found, and that says nothing about the sky",
        "a source that crosses a fixed star may be removed with it for that exposure; an object that moves less than the tolerance over the whole set is treated as fixed",
        "sensor defects are told from sky objects only if the pointing changes between exposures; in aligned exposures they are fixed sources of the sky, and cannot be told apart from stars",
        "a track agrees with an ephemeris or a service only when two or more epochs agree and the observer is the same (satellites) or stated (minor bodies); a service that lists nothing only says that it lists nothing",
        "no machine learning and no classification of what a source is: tracks are geometry, and the comparison is with data that others published",
    ]
}

fn json_report(run: &Run, exit: u8) -> Value {
    let span = run.dated.first().zip(run.dated.last()).map(|(a, z)| {
        let (a, z) = (&run.exposures[*a], &run.exposures[*z]);
        json!({"first_utc": a.time.as_ref().map(|t| utc_text(t.utc)), "last_utc": z.time.as_ref().map(|t| utc_text(t.utc)), "seconds": r(z.t - a.t, 1)})
    });
    let defect_items: Vec<Value> = run
        .defects
        .items
        .iter()
        .map(|i| {
            json!({"kind": i.kind, "evidence": i.evidence, "sources": i.ids.iter().map(|id| {
                let d = &run.all[*id];
                json!({"exposure": d.frame + 1, "x": r(d.x, 2), "y": r(d.y, 2), "ra_deg": r(d.ra, 7), "dec_deg": r(d.dec, 7), "snr": r(d.snr, 1)})
            }).collect::<Vec<_>>()})
        })
        .collect();
    let chance = run.control.as_ref().map(|c| {
        let mean = c.iter().sum::<usize>() as f64 / c.len().max(1) as f64;
        json!({"trials": c.len(), "tracks_per_trial": c, "mean_tracks": r(mean, 2),
            "meaning": "the same search on the same sources, each exposure moved by a random shift: tracks found there are made by chance. Compare with the tracks of the real run"})
    });
    json!({
        "schema": SCHEMA, "version": 1,
        "generated": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "separation_of_claims": {
            "observations": "exposures, their dates and the sources measured in them",
            "measurements": "tracks: rate and direction fitted to the sources, with their uncertainty",
            "comparison_with_known_data": "what the ephemerides and services given say about each track, with who says it",
            "candidates": "every track is pending review; none is an identification or a discovery",
            "not_covered": "an exposure where the track was predicted and nothing was found is not an absence of the object",
        },
        "exposures": run.exposures.iter().map(exposure_json).collect::<Vec<_>>(),
        "not_used": run.unusable.iter().map(|(f, w)| json!({"file": clean(f), "why": w})).collect::<Vec<_>>(),
        "time_span": span,
        "observer": {"observer": run.observer.to_json(), "described": run.observer.describe(), "from": run.observer_from},
        "settings": {"tolerance_arcsec": r(run.params.tol, 3), "pixel_tolerance": run.params.pix_tol, "min_motion_arcsec": r(run.params.min_motion, 2),
            "max_rate_arcsec_per_hour": r(run.params.max_rate * 3600.0, 1), "min_exposures": run.params.min_frames,
            "match_tolerance_arcsec": r(run.match_tolerance, 2)},
        "sources": {"measured": run.all.len(), "fixed_in_sky": run.statics, "sensor_defects": run.all.iter().filter(|d| matches!(d.fate, Fate::Defect(_))).count(),
            "in_tracks": run.all.iter().filter(|d| matches!(d.fate, Fate::Track(_))).count(),
            "per_exposure": run.exposures.iter().map(|e| run.all.iter().filter(|d| d.frame == e.index).count()).collect::<Vec<_>>()},
        "sensor_defects": {"evaluated": run.defects.evaluated, "reason": run.defects.reason, "pairs_of_exposures_apart": run.defects.pairs_apart, "pairs_of_exposures": run.defects.pairs_total, "largest_pointing_difference_px": run.defects.largest_shift_px, "items": defect_items},
        "search": run.search.as_ref().map(|s| json!({"complete": s.complete, "pairs_examined": s.pairs, "tracks": s.tracks.len()})),
        "chance_control": chance,
        "candidates": run.candidates.iter().map(|c| candidate_json(run, c)).collect::<Vec<_>>(),
        "known_data": {
            "ephemerides": run.ephemerides.iter().map(|(f, b, rows, s, o)| json!({"file": f, "bodies": b, "rows": rows, "source": s, "observer": o.to_json()})).collect::<Vec<_>>(),
            "services": run.services,
        },
        "incomplete": run.incomplete, "notes": run.notes, "limits": limits(),
        "exit_code": exit, "elapsed_ms": run.elapsed.as_millis() as u64,
        "steps_ms": run.steps.iter().map(|(n, d)| json!({"step": n, "ms": d.as_millis() as u64})).collect::<Vec<_>>(),
    })
}

fn safe(s: &str) -> String {
    let s = clean(s);
    if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s }
}

fn candidates_csv(run: &Run) -> Result<String, String> {
    let mut w = csv::Writer::from_writer(vec![]);
    let err = |e: csv::Error| e.to_string();
    w.write_record([
        "candidate",
        "status",
        "exposure",
        "file",
        "utc",
        "exposure_s",
        "detected",
        "x",
        "y",
        "ra_deg",
        "dec_deg",
        "residual_arcsec",
        "snr",
        "rate_arcsec_per_hour",
        "position_angle_deg",
        "identity_status",
        "identity_text",
    ])
    .map_err(err)?;
    for c in &run.candidates {
        let f = &c.fit;
        let (rate, pa) = (r(f.rate() * 3600.0, 3).to_string(), r(position_angle(f.v.0, f.v.1), 2).to_string());
        let mut rows: Vec<(usize, Option<&Det>)> =
            c.members.iter().map(|m| (run.all[*m].frame, Some(&run.all[*m]))).collect();
        rows.extend(c.missing.iter().filter(|(e, _)| run.exposures[*e].time.is_some()).map(|(e, _)| (*e, None)));
        rows.sort_by(|a, b| run.exposures[a.0].t.total_cmp(&run.exposures[b.0].t));
        for (e, d) in rows {
            let ex = &run.exposures[e];
            let (fx, fy) = f.at(ex.t);
            let (pra, pdec) = run.plane.deproject(fx, fy);
            w.write_record([
                c.id.to_string(),
                "pending_review".into(),
                (e + 1).to_string(),
                safe(&ex.file),
                ex.time.as_ref().map(|t| utc_text(t.utc)).unwrap_or_default(),
                ex.time.as_ref().and_then(|t| t.exposure_s).map(|v| v.to_string()).unwrap_or_default(),
                d.is_some().to_string(),
                d.map(|d| format!("{:.3}", d.x)).unwrap_or_default(),
                d.map(|d| format!("{:.3}", d.y)).unwrap_or_default(),
                format!("{:.8}", d.map_or(pra, |d| d.ra)),
                format!("{:.8}", d.map_or(pdec, |d| d.dec)),
                d.map(|d| format!("{:.3}", (d.xi - fx).hypot(d.eta - fy))).unwrap_or_default(),
                d.map(|d| format!("{:.1}", d.snr)).unwrap_or_default(),
                rate.clone(),
                pa.clone(),
                c.identity.status.into(),
                safe(&c.identity.text),
            ])
            .map_err(err)?;
        }
    }
    String::from_utf8(w.into_inner().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn text(run: &Run, exit: u8) -> String {
    let mut s = String::new();
    let mut p = |l: String| {
        s.push_str(&l);
        s.push('\n');
    };
    let span = run.dated.first().zip(run.dated.last()).map(|(a, z)| {
        (
            run.exposures[*a].time.as_ref().map(|t| utc_text(t.utc)).unwrap_or_default(),
            run.exposures[*z].time.as_ref().map(|t| utc_text(t.utc)).unwrap_or_default(),
            run.exposures[*z].t - run.exposures[*a].t,
        )
    });
    p(format!("astrocrab moving: {} exposures read, {} with a date", run.exposures.len(), run.dated.len()));
    if let Some((a, z, t)) = span {
        p(format!("  from {a} to {z} UTC ({:.2} h)", t / 3600.0));
    }
    p(format!("  observer: {} (from {})", run.observer.describe(), run.observer_from));
    p("Exposures (times are the middle of each exposure, UTC):".into());
    for e in &run.exposures {
        let n = run.all.iter().filter(|d| d.frame == e.index).count();
        match &e.time {
            Some(t) => p(format!(
                "  {:>2}  {}  {}  exp {}  {:.3} arcsec/px  {n} sources  [{}{}]",
                e.index + 1,
                e.file,
                utc_text(t.utc),
                t.exposure_s.map_or("?".into(), |x| format!("{x} s")),
                e.scale,
                t.source,
                if t.supplied { ", supplied by the user" } else { "" }
            )),
            None => p(format!(
                "  {:>2}  {}  NO DATE ({})  {n} sources",
                e.index + 1,
                e.file,
                e.time_problem.as_deref().unwrap_or("?")
            )),
        }
    }
    for (f, w) in &run.unusable {
        p(format!("  not used: {f}: {w}"));
    }
    p(format!(
        "Sources: {} measured; {} fixed in the sky; {} on the sensor defects; {} in tracks",
        run.all.len(),
        run.statics,
        run.all.iter().filter(|d| matches!(d.fate, Fate::Defect(_))).count(),
        run.all.iter().filter(|d| matches!(d.fate, Fate::Track(_))).count()
    ));
    p(format!(
        "Sensor defects: {}",
        if run.defects.evaluated {
            format!("{} found. {}", run.defects.items.len(), run.defects.reason)
        } else {
            format!("not evaluable. {}", run.defects.reason)
        }
    ));
    for i in &run.defects.items {
        p(format!("  {}: {} ({} sources)", i.kind, i.evidence, i.ids.len()));
    }
    if let Some(c) = &run.control {
        p(format!(
            "Chance control: the same search on randomly moved sources found {c:?} tracks in {} trials",
            c.len()
        ));
    }
    p(format!("Candidates (pending review; none is an identification or a discovery): {}", run.candidates.len()));
    for c in &run.candidates {
        let f = &c.fit;
        let sigma_pa = if f.rate() > 0.0 { (f.sigma_v / f.rate()).atan().to_degrees().min(180.0) } else { 180.0 };
        p(format!(
            "  C{}: {:.2} +/- {:.2} arcsec/hour towards position angle {:.1} +/- {:.1} deg (from north to east), in {} of {} exposures, scatter {:.2} arcsec",
            c.id,
            f.rate() * 3600.0,
            f.sigma_v * 3600.0,
            position_angle(f.v.0, f.v.1),
            sigma_pa,
            c.members.len(),
            run.exposures.len(),
            f.rms
        ));
        for m in &c.members {
            let d = &run.all[*m];
            let e = &run.exposures[d.frame];
            p(format!(
                "      exposure {} {}  pixel ({:.1}, {:.1})  RA {:.6} Dec {:.6}  S/N {:.0}",
                d.frame + 1,
                e.time.as_ref().map(|t| utc_text(t.utc)).unwrap_or_default(),
                d.x,
                d.y,
                d.ra,
                d.dec,
                d.snr
            ));
        }
        for (e, w) in &c.missing {
            p(format!("      exposure {}: not in the track: {w}", e + 1));
        }
        if c.ambiguous {
            p(format!(
                "      AMBIGUOUS: {} rival tracks share sources with this one; {} exposures have several sources within tolerance",
                c.track.competing.len(),
                c.track.crowded.len()
            ));
        }
        for k in &c.contrasts {
            let class = match k.class {
                Some(known::Class::ArtificialSatellite) => "satellite",
                _ => "minor body",
            };
            let verdict = match k.verdict {
                known::Verdict::Agrees => "agrees",
                known::Verdict::OneEpoch => "agrees at one epoch only",
                known::Verdict::Disagrees => "does not agree",
                known::Verdict::NotEvaluable => "cannot be evaluated",
            };
            p(format!("      known data [{}] {} ({class}): {verdict}: {}", k.from, k.name, k.why));
        }
        p(format!("      identity: {}: {}", c.identity.status, c.identity.text));
    }
    if run.candidates.is_empty() && run.dated.len() >= 3 {
        p("  none. No track means no track in these sources, at this threshold and tolerance: not that nothing moves in the sky".into());
    }
    for n in &run.services {
        p(format!("Services: {n}"));
    }
    for n in &run.incomplete {
        p(format!("NOT COMPLETE: {n}"));
    }
    for n in &run.notes {
        p(format!("Note: {n}"));
    }
    p(format!("Exit {exit}. {} ms. Method and limits: docs/moving.md", run.elapsed.as_millis()));
    s
}

fn animation(o: &Options, run: &Run, threads: usize) -> Result<String, String> {
    let Some(path) = &o.animation else { return Ok(String::new()) };
    if run.dated.len() < 2 {
        return Err("--animation: fewer than 2 dated exposures: nothing to animate".into());
    }
    let order = &run.dated;
    let corners: Vec<(f64, f64)> = order
        .iter()
        .flat_map(|i| {
            let e = &run.exposures[*i];
            let (w, h) = (e.image.width, e.image.height);
            let mut pts = vec![];
            for k in 0..=8 {
                let (u, v) = (0.5 + w * k as f64 / 8.0, 0.5 + h * k as f64 / 8.0);
                pts.extend([(u, 0.5), (u, h + 0.5), (0.5, v), (w + 0.5, v)]);
            }
            pts.into_iter().filter_map(|(x, y)| {
                let (ra, dec) = e.image.sky().to_sky(x, y);
                run.plane.project(ra, dec)
            })
        })
        .collect();
    let finest = order.iter().map(|i| run.exposures[*i].scale).fold(f64::MAX, f64::min);
    let chosen = o.animation_candidate.map(|n| n as usize);
    let around: Option<Vec<(f64, f64)>> = match chosen {
        None => None,
        Some(n) => {
            let c =
                run.candidates.iter().find(|c| c.id == n).ok_or_else(|| {
                    format!("--animation-candidate {n}: there are {} candidates", run.candidates.len())
                })?;
            Some(order.iter().map(|i| c.fit.at(run.exposures[*i].t)).collect())
        }
    };
    let grid = match &around {
        Some(pts) => {
            let (mut a, mut b) = (f64::MAX, f64::MIN);
            for p in pts {
                a = a.min(p.0.min(p.1));
                b = b.max(p.0.max(p.1));
            }
            animate::grid_for(pts, finest, o.animation_size as usize, (0.3 * (b - a)).max(40.0 * finest), 8.0)
        }
        None => animate::grid_for(&corners, finest, o.animation_size as usize, 0.0, 1.0),
    }
    .ok_or("--animation: the exposures have no common sky to show")?;
    let mut markers: Vec<Marker> = run
        .candidates
        .iter()
        .filter(|c| chosen.is_none_or(|n| n == c.id))
        .enumerate()
        .map(|(k, c)| Marker {
            label: format!("C{}", c.id),
            colour: [animate::RED, animate::YELLOW, animate::CYAN, animate::GREEN][k % 4],
            at: order.iter().map(|i| Some(c.fit.at(run.exposures[*i].t))).collect(),
            measured: order.iter().map(|i| c.members.iter().any(|m| run.all[*m].frame == *i)).collect(),
        })
        .collect();
    for item in &run.defects.items {
        for id in &item.ids {
            let d = &run.all[*id];
            let mut at = vec![None; order.len()];
            if let Some(k) = order.iter().position(|i| *i == d.frame) {
                at[k] = Some((d.xi, d.eta));
            }
            markers.push(Marker {
                label: String::new(),
                colour: animate::MAGENTA,
                at,
                measured: vec![true; order.len()],
            });
        }
    }
    let mut shots = vec![];
    for (k, i) in order.iter().enumerate() {
        let e = &run.exposures[*i];
        let image = crate::detect::read_file(&e.file, Some(e.image.part), threads)
            .map_err(|w| format!("--animation: {}: {w}", e.file))?;
        let flat = animate::reproject(e, &image.pixels, &run.plane, &grid);
        let mut buf = animate::to_indices(&flat);
        let when = e.time.as_ref().map(|t| t.utc.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
        let title = format!("{}/{} {when} UTC", k + 1, order.len());
        animate::decorate(&mut buf, &grid, k, &markers, &title);
        let name = std::path::Path::new(&e.file).file_name().map(|n| clean(&n.to_string_lossy())).unwrap_or_default();
        let foot = format!("{name}  N up, E left, {:.2} arcsec/px", grid.scale);
        let y = grid.height.saturating_sub(16);
        for row in y..grid.height {
            for x in 0..(foot.chars().count() * 12 + 8).min(grid.width) {
                buf[row * grid.width + x] = 247;
            }
        }
        animate::text(&mut buf, grid.width, grid.height, 4, y + 2, &foot, animate::WHITE, 2);
        shots.push(buf);
    }
    let delay = (o.animation_delay as u32 / 10).max(2) as u16;
    let mut delays = vec![delay; shots.len()];
    if let Some(l) = delays.last_mut() {
        *l = delay * 2;
    }
    let bytes = super::gif::encode(grid.width, grid.height, &animate::palette(), &shots, &delays)?;
    std::fs::write(path, &bytes).map_err(|e| format!("--animation {}: {e}", path.display()))?;
    Ok(format!(
        "{} ({}x{} pixels, {} exposures, {:.2} arcsec/px)",
        path.display(),
        grid.width,
        grid.height,
        shots.len(),
        grid.scale
    ))
}

pub fn finish(o: &Options, mut run: Run, _verbose: bool, threads: usize) -> Result<ExitCode, String> {
    let exit: u8 = if run.dated.len() < 3 {
        4
    } else if !run.incomplete.is_empty() {
        2
    } else {
        0
    };
    // Outputs are written before the report, so that the report can say what was written
    let mut written = vec![];
    if let Some(p) = &o.candidates {
        let csv = candidates_csv(&run)?;
        std::fs::write(p, csv).map_err(|e| format!("--candidates {}: {e}", p.display()))?;
        written.push(format!("candidates: {}", p.display()));
    }
    match animation(o, &run, threads) {
        Ok(s) if !s.is_empty() => written.push(format!("animation: {s}")),
        Ok(_) => {}
        Err(e) => {
            run.incomplete.push(e);
        }
    }
    let exit = if exit == 0 && !run.incomplete.is_empty() { 2 } else { exit };
    let value = json_report(&run, exit);
    if let Some(p) = &o.report {
        let t = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())? + "\n";
        std::fs::write(p, t).map_err(|e| format!("--report {}: {e}", p.display()))?;
        written.push(format!("report: {}", p.display()));
    }
    if o.json {
        println!("{}", serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?);
    } else {
        print!("{}", text(&run, exit));
        for w in written {
            println!("Written {w}");
        }
    }
    Ok(ExitCode::from(exit))
}
