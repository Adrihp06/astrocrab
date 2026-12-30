use super::{
    Format, Options, Report,
    catalogue::{Catalogue, Record},
    matching::{Association, Detection},
    stars,
};
use crate::model::clean;
use serde::Serialize;
use std::io::{BufWriter, Write};
use std::path::Path;

pub(super) fn preflight(o: &Options) -> Result<(), String> {
    let mut paths = std::collections::BTreeSet::new();
    for p in [&o.report, &o.save_catalogue, &o.save_stars, &o.csv].into_iter().flatten() {
        let name = p.file_name().ok_or("expected an output file name")?;
        let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
        if !dir.is_dir() || p.symlink_metadata().is_ok() || !paths.insert(dir.join(name)) {
            return Err(format!("{}: every output must be a different new file", p.display()));
        }
    }
    Ok(())
}

fn file(path: &Path, write: impl FnOnce(&mut dyn Write) -> Result<(), String>) -> Result<(), String> {
    let f = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buf = BufWriter::new(f);
    write(&mut buf).and_then(|_| buf.flush().map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", path.display()))
}

fn json(out: &mut dyn Write, value: &impl Serialize) -> Result<(), String> {
    serde_json::to_writer(&mut *out, value).map_err(|e| e.to_string())?;
    writeln!(out).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct Saved<'a> {
    schema: &'static str,
    version: usize,
    astrocrab_version: &'static str,
    generated_utc: &'a str,
    field: super::Cone,
    image: &'a serde_json::Value,
    units: &'a serde_json::Value,
    catalogue: &'a Catalogue,
}

pub(super) fn write(o: &Options, r: &Report) -> Result<(), String> {
    let save = |path: &Path, catalogue: &Catalogue| {
        file(path, |w| {
            json(
                w,
                &Saved {
                    schema: "astrocrab.field.catalogue",
                    version: 1,
                    astrocrab_version: r.astrocrab_version,
                    generated_utc: &r.generated_utc,
                    field: r.field,
                    image: &r.image,
                    units: &r.units,
                    catalogue,
                },
            )
        })
    };
    if let Some(path) = &o.report {
        file(path, |w| json(w, r))?
    }
    if let Some(path) = &o.save_catalogue {
        save(path, &r.catalogue)?
    }
    if let Some(path) = &o.save_stars {
        let stars = stars::select(r, o.reserve_check);
        save(path, &stars)?;
        eprintln!("Reference candidates saved {}. Validate the solution independently.", stars.objects.len());
    }
    if let Some(path) = &o.csv {
        file(path, |w| csv(w, r))?
    }
    let mut out = std::io::stdout().lock();
    match o.format {
        Format::Table => table(&mut out, r, o.limit, o.discover).map_err(|e| e.to_string()),
        Format::Json => json(&mut out, r),
        Format::Csv => csv(&mut out, r),
    }
}

fn table(w: &mut dyn Write, r: &Report, limit: usize, discover: bool) -> std::io::Result<()> {
    let c = &r.counts;
    writeln!(
        w,
        "Detections {}   matched {}   ambiguous {}   unmatched {}   unobserved {}",
        c["detections"], c["matched"], c["ambiguous"], c["unmatched"], c["unobserved"]
    )?;
    writeln!(
        w,
        "Catalogue responses {}   records {}   pairs {}   incomplete streams {}",
        c["responses"], c["records"], c["pairs"], c["incomplete_services"]
    )?;
    if let Some(c) = &r.plate_check {
        writeln!(w, "Astrometry  {}", c["summary"].as_str().unwrap_or_default())?;
        for entry in c["checks"].as_array().into_iter().flatten() {
            writeln!(
                w,
                "  {}  {}",
                clean(entry["title"].as_str().unwrap_or_default()),
                entry["summary"].as_str().unwrap_or_default()
            )?;
        }
    }
    for s in &r.catalogue.services {
        let title =
            if s.title == s.source { clean(&s.title) } else { format!("{} ({})", clean(&s.title), clean(&s.source)) };
        writeln!(
            w,
            "  {}  {:?}  records {}  coverage {}{}",
            title,
            s.status,
            s.records,
            s.coverage,
            s.reason.as_ref().map(|why| format!("  {}", clean(why))).unwrap_or_default()
        )?;
    }
    if !r.catalogue.complete {
        writeln!(w, "Coverage incomplete or unknown. Absence of a match does not establish a discovery.")?;
    }
    if c["extrapolated"] != 0 {
        writeln!(w, "Outside the fit stars: {}. Sky positions are extrapolated.", c["extrapolated"])?;
    }
    if discover {
        let ids = r.discover["review_ids"].as_array().unwrap();
        writeln!(
            w,
            "Discover · {} for review · {} held. {}",
            ids.len(),
            r.discover["held"],
            r.discover["summary"].as_str().unwrap_or("")
        )?;
        for id in ids.iter().take(limit) {
            let d = &r.detections[id.as_u64().unwrap() as usize - 1];
            writeln!(
                w,
                "{}  {}  X {:.3} Y {:.3}  RA {:.7} Dec {:.7}  S/N {:.1}",
                d.discovery.rank.unwrap(),
                d.name,
                d.x,
                d.y,
                d.pos.ra,
                d.pos.dec,
                d.measured["snr"].as_f64().unwrap_or(0.)
            )?;
        }
        return Ok(());
    }
    for d in r.detections.iter().take(limit) {
        writeln!(
            w,
            "{}  {:.3} {:.3}  {}  sources {}  groups {}{}",
            d.name,
            d.x,
            d.y,
            d.status,
            d.source_count,
            d.groups,
            if d.extrapolated == Some(true) { "  extrapolated" } else { "" }
        )?;
        for m in &d.matches {
            let record = &r.catalogue.objects[m.record_id - 1];
            writeln!(
                w,
                "  {}  {}  {}  {:.4} arcsec  group {}{}{}{}{}",
                record.id,
                clean(&record.source),
                clean(&record.cat.name),
                m.offset_arcsec,
                m.group,
                if m.shared { "  shared" } else { "" },
                record.cat.class.as_ref().map(|v| format!("  {}", clean(v))).unwrap_or_default(),
                record
                    .cat
                    .magnitude
                    .map(|mag| format!("  mag {mag} {}", record.cat.band.as_deref().unwrap_or("")))
                    .unwrap_or_default(),
                record.cat.redshift.map(|z| format!("  z {z}")).unwrap_or_default(),
            )?;
        }
    }
    Ok(())
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|a| a.to_string()).unwrap_or_default()
}

fn csv(w: &mut dyn Write, r: &Report) -> Result<(), String> {
    let mut writer = csv::Writer::from_writer(w);
    writer
        .write_record([
            "detection_id",
            "detection",
            "x",
            "y",
            "ra",
            "dec",
            "status",
            "record_id",
            "source",
            "source_title",
            "source_status",
            "coverage",
            "row",
            "name",
            "catalogue_ra",
            "catalogue_dec",
            "match_ra",
            "match_dec",
            "kind",
            "class",
            "magnitude",
            "band",
            "redshift",
            "offset_arcsec",
            "group",
            "ambiguous",
            "nearest",
            "mutual",
            "shared",
            "url",
            "url_kind",
            "service_id",
            "input_sha256",
            "response_sha256",
            "field_sha256",
            "part",
            "plane",
            "source_reason",
            "extrapolated",
            "plate_check",
            "discovery_state",
            "review_rank",
            "hold_reasons",
        ])
        .map_err(|e| e.to_string())?;
    let mut row = |d: Option<&Detection>, m: Option<&Association>, record: Option<&Record>, index: Option<usize>| {
        let s = index.map(|i| &r.catalogue.services[i]);
        let cat = record.map(|x| &x.cat);
        let kind = cat
            .and_then(|x| x.kind)
            .and_then(|k| serde_json::to_value(k).ok())
            .and_then(|v| v.as_str().map(String::from));
        let status = s.and_then(|s| serde_json::to_value(s.status).ok()).and_then(|v| v.as_str().map(String::from));
        writer
            .write_record([
                opt(d.map(|d| d.id)),
                opt(d.map(|d| &d.name)),
                opt(d.map(|d| d.x)),
                opt(d.map(|d| d.y)),
                opt(d.map(|d| d.pos.ra)),
                opt(d.map(|d| d.pos.dec)),
                opt(d.map(|d| d.status)),
                opt(record.map(|r| r.id)),
                opt(s.map(|s| &s.source)),
                opt(s.map(|s| &s.title)),
                opt(status),
                opt(s.map(|s| &s.coverage)),
                opt(record.map(|r| r.row)),
                opt(cat.map(|c| &c.name)),
                opt(cat.map(|c| c.pos.ra)),
                opt(cat.map(|c| c.pos.dec)),
                opt(record.and_then(|r| r.match_ra)),
                opt(record.and_then(|r| r.match_dec)),
                opt(kind),
                opt(cat.and_then(|c| c.class.as_ref())),
                opt(cat.and_then(|c| c.magnitude)),
                opt(cat.and_then(|c| c.band.as_ref())),
                opt(cat.and_then(|c| c.redshift)),
                opt(m.map(|m| m.offset_arcsec)),
                opt(m.map(|m| m.group)),
                opt(m.map(|m| m.ambiguous)),
                opt(m.map(|m| m.nearest)),
                opt(m.map(|m| m.mutual)),
                opt(m.map(|m| m.shared)),
                opt(record.and_then(|r| r.url.as_ref())),
                opt(record.and_then(|r| r.url_kind.as_ref())),
                opt(s.map(|s| s.id)),
                opt(s.and_then(|s| s.inputs.last()).map(|i| &i.sha256)),
                opt(s.and_then(|s| s.response_sha256.as_ref())),
                opt(r.image["sha256"].as_str()),
                opt(r.image["part"].as_u64()),
                opt(r.image["plane"].as_u64()),
                opt(s.and_then(|s| s.reason.as_ref())),
                opt(d.and_then(|d| d.extrapolated)),
                opt(r.plate_check.as_ref().and_then(|c| c["status"].as_str())),
                opt(d.map(|d| d.discovery.state)),
                opt(d.and_then(|d| d.discovery.rank)),
                opt(d.map(|d| d.discovery.reasons.join("|"))),
            ])
            .map_err(|e| e.to_string())
    };
    for d in &r.detections {
        if d.matches.is_empty() {
            row(Some(d), None, None, None)?;
        }
        for m in &d.matches {
            let object = &r.catalogue.objects[m.record_id - 1];
            row(Some(d), Some(m), Some(object), Some(object.service_id - 1))?;
        }
    }
    for object in &r.catalogue.objects {
        if object.detection_ids.is_empty() {
            row(None, None, Some(object), Some(object.service_id - 1))?;
        }
    }
    for (i, s) in r.catalogue.services.iter().enumerate() {
        if s.records == 0 {
            row(None, None, None, Some(i))?;
        }
    }
    writer.flush().map_err(|e| e.to_string())
}
