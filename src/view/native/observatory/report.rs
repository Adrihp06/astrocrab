//! Offline, printable report of one position. Escape all text supplied by
//! the user, the FITS headers and the catalogues, including the JSON block.
use super::*;
use crate::view::page::escape;
use std::fmt::Write as _;

pub(super) fn save(s: &Survey, index: usize, bytes: &[u8]) -> Result<String, String> {
    for serial in 0..1000 {
        let suffix = if serial > 0 { format!("-{serial}") } else { String::new() };
        let name = format!("astrocrab-{}-object-{}{suffix}.html", &s.key[..12], index + 1);
        match ledger::write_new(Path::new(&name), bytes) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Too many reports for this object".into())
}

fn field(v: &Value) -> String {
    escape(text(v))
}

fn table(html: &mut String, columns: &[&str]) {
    html.push_str("<div class=scroll><table><thead><tr>");
    for name in columns {
        let _ = write!(html, "<th scope=col>{name}</th>");
    }
    html.push_str("</tr></thead><tbody>");
}

fn cells(html: &mut String, values: &[String]) {
    html.push_str("<tr>");
    for v in values {
        let _ = write!(html, "<td>{}</td>", escape(v));
    }
    html.push_str("</tr>");
}

fn end(html: &mut String) {
    html.push_str("</tbody></table></div>");
}

fn source(html: &mut String, file: &Input) {
    let _ = write!(html, "<p>{} · SHA-256<br><code>{}</code></p>", escape(&basename(&file.path)), escape(&file.hash));
}

pub(super) fn html(
    s: &Survey,
    index: usize,
    decision: &ledger::Decision,
    saved: bool,
    evidence: &Evidence,
) -> Result<Vec<u8>, String> {
    let d = &s.doc;
    let row = &s.rows()[index];
    let track = s.track(row);
    let id = number(&row["id"]);
    let controls = &d["controls"];
    let mut html = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Object {id} · Astrocrab Observatory</title><style>{}</style></head>
<body><main><header><img src="data:image/png;base64,{}" alt=""><b>astrocrab</b>Observatory · {}</header>
<h1>Object {id} <span>· {}</span></h1>
<p>Seed position &nbsp; RA {}° &nbsp; Dec {}° &nbsp; ICRS</p>
<p>Observer classification · {}</p>"#,
        include_str!("report.css"),
        crate::annotate::draw::base64(super::super::LOGO),
        chrono::Utc::now().format("%Y-%m-%d %H:%M UTC"),
        decision.label(),
        fmt(&row["ra"], 8),
        fmt(&row["dec"], 8),
        if saved { "saved decision" } else { "unsaved at export" }
    );
    if !decision.note.is_empty() {
        let _ = write!(html, "<p class=note>{}</p>", decision.note.lines().map(escape).collect::<Vec<_>>().join("\n"));
    }
    if evidence.pair.is_none() {
        finders(&mut html, s, row, track)?;
    }
    let _ = write!(
        html,
        r#"<h2>Search evidence</h2>
<p><strong>{}</strong> · {} clean measurements at the seed in {} covered exposures · {} masked positions</p>
<p>Catalogue result · {}. Next step · {}.</p>
<p>{}</p>
<p>HDU {} · plane {} · detection S/N ≥ {} · at least 3 connected pixels · matching radius {}″ · {} independent detections required for a repeat. Detector positions must shift by more than 3 pixels.</p>"#,
        escape(&words(&row["state"])),
        number(&row["counted"]),
        number(&row["covered"]),
        number(&row["masked_positions"]),
        escape(&words(&row["catalogue"])),
        escape(&words(&row["action"])),
        field(&d["caution"]),
        s.slice.part,
        s.slice.plane,
        fmt(&controls["threshold"], 2),
        fmt(&controls["radius_arcsec"], 4),
        number(&controls["min_frames"])
    );
    if let Some(cat) = &s.catalogue {
        source(&mut html, cat);
    }
    for v in list(&d["catalogues"]["notes"]) {
        let _ = write!(html, "<p>{}</p>", field(v));
    }
    if !list(&row["neighbours"]).is_empty() {
        table(&mut html, &["Entry", "Kind", "RA °", "Dec °", "Separation ″", "Within extent"]);
        for v in list(&row["neighbours"]) {
            cells(
                &mut html,
                &[
                    text(&v["name"]).into(),
                    text(&v["kind"]).into(),
                    fmt(&v["ra"], 7),
                    fmt(&v["dec"], 7),
                    fmt(&v["separation_arcsec"], 3),
                    v["inside_published_extent"].to_string(),
                ],
            );
        }
        end(&mut html);
    }
    table(&mut html, &["Frame", "Status", "X px", "Y px", "S/N", "FWHM px", "Centroid σ ″", "Flags"]);
    for r in list(&row["records"]) {
        let n = number(&r["frame"]);
        let hits = list(&r["detections"]);
        for h in hits.iter().chain(hits.is_empty().then_some(&Value::Null)) {
            cells(
                &mut html,
                &[
                    n.to_string(),
                    words(&r["state"]),
                    fmt(&h["x"], 3),
                    fmt(&h["y"], 3),
                    fmt(&h["snr"], 2),
                    fmt(&h["fwhm_px"], 2),
                    fmt(&h["centroid_error_arcsec"], 4),
                    strings(&h["flags"]),
                ],
            );
        }
    }
    end(&mut html);
    let _ = write!(
        html,
        "<h2>Motion</h2><p>{} · linear tracks with at least {} detections up to {}″/h. The positions depend on the input WCS. A short arc or a slow mover can escape this screen.</p>",
        escape(&words(&d["motion_screen"])),
        number(&controls["track_frames"]),
        fmt(&controls["max_rate_arcsec_h"], 1)
    );
    if let Some(t) = track {
        let _ = write!(
            html,
            "<p>Track {} · {}″/h · RMS {}″ · {}. A link does not identify a body.</p>",
            number(&t["id"]),
            fmt(&t["speed_arcsec_h"], 3),
            fmt(&t["rms_arcsec"], 4),
            if t["ambiguous"] == true { "ambiguous" } else { "no competing link flagged" }
        );
        table(&mut html, &["Frame", "UTC", "RA °", "Dec °", "X px", "Y px", "S/N", "Flags"]);
        for m in list(&t["detections"]) {
            let n = number(&m["frame"]);
            cells(
                &mut html,
                &[
                    n.to_string(),
                    text(&s.frame(n)["utc"]).into(),
                    fmt(&m["ra"], 8),
                    fmt(&m["dec"], 8),
                    fmt(&m["x"], 3),
                    fmt(&m["y"], 3),
                    fmt(&m["snr"], 2),
                    strings(&m["flags"]),
                ],
            );
        }
        end(&mut html);
    } else if !Survey::track_ids(row).is_empty() {
        let _ = write!(
            html,
            "<p>Ambiguous motion association. Nearby track IDs {:?}. The marker stays on the seed position.</p>",
            Survey::track_ids(row)
        );
    } else {
        html.push_str("<p>No linked track at the seed position.</p>");
    }
    if let Some(curve) = &evidence.curve {
        if evidence.previous_curve {
            html.push_str("<p>Previous light curve retained after an incomplete retry.</p>");
        }
        light(&mut html, curve);
    }
    if let Some(pair) = &evidence.pair {
        if evidence.previous_pair {
            html.push_str("<p>Previous comparison retained after an incomplete retry.</p>");
        }
        comparison(&mut html, pair, s.target(index)?)?;
    }
    let _ = write!(
        html,
        "<h2>Exposure log</h2><p>{} eligible of {} readable · {} skipped</p>",
        number(&d["eligible"]),
        s.indices.len(),
        list(&d["skipped"]).len()
    );
    table(&mut html, &["Frame", "File", "UTC", "Seconds", "Band", "Exclusion"]);
    let mut frames = list(&d["frames"]).to_vec();
    for frame in &mut frames {
        let n = number(&frame["frame"]);
        frame["file"] = json!(s.name(n));
        cells(
            &mut html,
            &[
                n.to_string(),
                s.name(n),
                text(&frame["utc"]).into(),
                fmt(&frame["exposure_s"], 3),
                text(&frame["provenance"]["filter"]).into(),
                strings(&frame["provenance"]["excluded"]),
            ],
        );
    }
    end(&mut html);
    let mut skipped = Vec::new();
    for f in list(&d["skipped"]) {
        let file = text(&f["file"]);
        let name = basename(file);
        let reason = text(&f["reason"]).replace(file, &name);
        skipped.push(json!({"file":name,"reason":reason}));
        let _ = write!(html, "<p>Skipped {} · {}</p>", escape(&name), escape(&reason));
    }
    let mut data = json!({
        "schema":"astrocrab.view.object","version":1,"astrocrab":env!("CARGO_PKG_VERSION"),"scan_sha256":s.key,
        "controls":controls,"inputs":s.files.iter().map(Input::describe).collect::<Vec<_>>(),
        "frames":frames,"skipped":skipped,"catalogue":s.catalogue.as_ref().map(Input::describe),"catalogue_notes":d["catalogues"]["notes"],
        "incomplete":d["incomplete"],"position":row,"motion_screen":d["motion_screen"],"track":track,"nearby_track_ids":Survey::track_ids(row),
        "decision":{"classification":decision.label(),"note":decision.note,"saved":saved}
    });
    if let Some(c) = &evidence.curve {
        data["photometry"] = json!({"previous_result":evidence.previous_curve,"radius_px":c.doc["radius_px"],"comparison_stars":c.doc["comparison_stars"],
            "references":c.stars.as_ref().map(Input::describe),"groups":c.doc["groups"],"points":c.doc["points"],"incomplete":c.doc["incomplete"]});
    }
    if let Some(p) = &evidence.pair {
        let d = &p.doc;
        data["comparison"] = json!({"previous_result":evidence.previous_pair,"science":d["science"],"reference":d["reference"]["image"],"status":d["status"],
            "registration":d["registration"],"adequacy":d["adequacy"],"band":d["band"],"rejected":d["rejected"],
            "warnings":d["warnings"],"threshold_sigma":d["residuals"]["threshold_sigma"],
            "radius_arcsec":p.radius,"nearby":p.nearby(s.target(index)?)});
    }
    for &index in &s.indices {
        source(&mut html, &s.files[index]);
    }
    let _ = write!(
        html,
        "<details><summary>Object data · JSON</summary><pre>{}</pre></details><footer>Astrocrab {} · local analysis<br>Scan SHA-256 <code>{}</code></footer></main></body></html>",
        escape(&data.to_string()),
        env!("CARGO_PKG_VERSION"),
        escape(&s.key)
    );
    Ok(html.into_bytes())
}

fn light(html: &mut String, c: &Curve) {
    let d = &c.doc;
    let _ = write!(
        html,
        "<h2>Aperture light curve</h2><p>Fixed at the seed position · radius {} px · clipped median sky · original image units. A moving source may leave this aperture. Exposure length and transparency can affect raw flux.</p><p>{}</p>",
        fmt(&d["radius_px"], 2),
        field(&d["error_model"])
    );
    if let Some(stars) = &c.stars {
        html.push_str("<p>Relative flux divides by the comparison sum and then by the median ratio within a set.</p>");
        source(html, stars);
    }
    for g in list(&d["groups"]) {
        let group = number(&g["group"]);
        let _ = write!(
            html,
            "<h3>Set {group} · {} · {} · {}</h3>",
            field(&g["instrument"]),
            field(&g["band"]),
            field(&g["bunit"])
        );
        if c.stars.is_some() {
            let _ = write!(
                html,
                "<p>Retained {} of {} comparison stars.</p>",
                list(&g["used_comparisons"]).len(),
                list(&d["comparison_stars"]).len()
            );
        }
        for relative in [false, true] {
            if let Some(p) = plot::Plot::new(c, group, relative) {
                let quantity = if relative { "Relative flux" } else { "Aperture flux" };
                let _ = write!(
                    html,
                    "<figure><figcaption>{quantity} · elapsed from {} · eligible exposures only · orange indicates flags</figcaption>{}</figure>",
                    escape(&p.start),
                    p.svg()
                );
            }
        }
    }
    table(html, &["Frame", "Set", "UTC", "Sky", "Flux", "σ", "Relative", "σ", "Flags"]);
    for p in list(&d["points"]) {
        let n = number(&p["frame"]);
        let a = &p["target"]["aperture"];
        let show = |v: &Value| v.as_f64().map_or_else(|| "—".into(), plot::brief);
        cells(
            html,
            &[
                n.to_string(),
                number(&p["group"]).to_string(),
                text(&p["utc"]).into(),
                show(&a["sky"]),
                show(&a["flux"]),
                show(&a["flux_error"]),
                show(&p["relative_flux"]),
                show(&p["relative_flux_error"]),
                analysis::flags(p),
            ],
        );
    }
    end(html);
}

fn comparison(html: &mut String, p: &Pair, target: Position) -> Result<(), String> {
    let d = &p.doc;
    let _ = write!(
        html,
        "<h2>Reference comparison</h2><p>{} · {} · science minus reference at the seed position</p><div class=pair>",
        p.timing(),
        field(&d["status"])
    );
    let images = [&d["science"], &d["reference"]["image"]];
    for ((img, desc), role) in p.images.iter().zip(images).zip(["Science", "Reference"]) {
        let _ = write!(
            html,
            "<figure><img alt=\"{role} finder chart\" src=\"data:image/png;base64,{}\"><figcaption>{role} · {} · HDU {} · plane {}<br>{} · {}</figcaption></figure>",
            img.png()?,
            field(&desc["name"]),
            number(&desc["part"]),
            number(&desc["plane"]),
            field(&desc["date_utc"]),
            field(&desc["filter"])
        );
    }
    let _ = write!(
        html,
        "</div><p>Finder charts centred on the seed · 65 × 65 pixels at {:.4}″/px · north up, east left · nearest pixels through header WCS · separate display stretches.</p>",
        p.scale
    );
    source(html, &p.reference);
    if let Some(reason) = d["rejected"]["cause"].as_str() {
        let _ = write!(html, "<p>Subtraction rejected. {}</p>", escape(reason));
    } else {
        let r = &d["registration"];
        let residuals = &d["residuals"];
        let _ = write!(
            html,
            "<p>{} alignment stars · RMS {} science pixels · reference adequacy {} · {} positive and {} negative peaks at ≥ {}σ. Search within {:.3}″ of the seed.</p>",
            number(&r["stars_used"]),
            fmt(&r["scatter_after_fit_science_pixels"], 4),
            field(&d["adequacy"]["level"]),
            number(&residuals["positive"]),
            number(&residuals["negative"]),
            fmt(&residuals["threshold_sigma"], 2),
            p.radius
        );
        let hits = p.nearby(target);
        if hits.is_empty() {
            html.push_str("<p>No listed residual in this radius. Check field overlap, masks and depth.</p>");
        } else {
            table(html, &["Sign", "Separation ″", "Significance σ", "Flux", "Error", "Flags"]);
            for h in hits {
                cells(
                    html,
                    &[
                        text(&h["sign"]).into(),
                        fmt(&h["separation_arcsec"], 3),
                        fmt(&h["significance"], 3),
                        fmt(&h["flux"], 3),
                        fmt(&h["flux_error"], 3),
                        strings(&h["flags"]),
                    ],
                );
            }
            end(html);
        }
        html.push_str("<p>Positive residuals indicate brighter science pixels. Noise, registration and PSF mismatch can mimic change.</p>");
    }
    for note in list(&d["warnings"]) {
        let _ = write!(html, "<p>{}</p>", field(&note["text"]));
    }
    Ok(())
}

/// Preserve a view of the actual pixels even when no historical pair was
/// requested. For a track, each chart follows its own measured centroid.
fn finders(html: &mut String, s: &Survey, row: &Value, track: Option<&Value>) -> Result<(), String> {
    let mut targets = Vec::new();
    if let Some(t) = track {
        let detections = list(&t["detections"]);
        if detections.is_empty() {
            return Ok(());
        }
        for i in [0, detections.len() / 2, detections.len() - 1] {
            let d = &detections[i];
            targets.push((number(&d["frame"]), observations::field_pos(d)?));
        }
    } else if let Some(record) = list(&row["records"]).iter().find(|r| !list(&r["detections"]).is_empty()) {
        targets.push((number(&record["frame"]), observations::field_pos(row)?));
    }
    if targets.is_empty() {
        return Ok(());
    }
    html.push_str("<div class=pair>");
    for (n, pos) in targets {
        let frame = s.frame(n);
        let Some(scale) = frame["arcsec_per_pixel"].as_f64() else {
            continue;
        };
        let file = &s.files[s.indices[n - 1]];
        let slice = s.slice;
        let stamp = reference::stamp(file, slice.part, slice.plane, slice.threads, pos, scale);
        file.check()?;
        if let Ok(stamp) = stamp {
            let _ = write!(
                html,
                r#"<figure><img alt="Exposure {n} finder chart" src="data:image/png;base64,{}"><figcaption>Frame {n} · {scale:.3}″/px<br>{}</figcaption></figure>"#,
                stamp.png()?,
                field(&frame["utc"])
            );
        } else {
            let _ = write!(html, "<p>Finder chart unavailable for frame {n}.</p>");
        }
    }
    let centre = if track.is_some() { "each measured track position" } else { "the seed" };
    let _ = write!(
        html,
        "</div><small>65 × 65 pixels centred on {centre} · north up, east left · nearest pixels through header WCS · independent stretches.</small>"
    );
    Ok(())
}
