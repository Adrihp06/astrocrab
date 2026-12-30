//! The same marks as a table: CSV, the CSV that Siril reads, DS9 regions, JSON and text. All are written from the records
//! that the picture was drawn from.
use super::layout::Box2;
use super::marks::{Class, Glyph};
use serde_json::{Map, Value, json};
use std::fmt::Write;

/// One mark as every export has it. A value that is not known is `None` and is never written as a number.
#[derive(Debug, Clone)]
pub struct Record {
    pub id: usize,
    pub class: Class,
    pub name: String,
    /// What the label says, when it has one
    pub label: String,
    pub kind: Option<String>,
    pub class_text: Option<String>,
    pub x: f64,
    pub y: f64,
    pub ra: f64,
    pub dec: f64,
    /// `measured` for a detection, `catalogue` for what a catalogue lists
    pub basis: &'static str,
    pub error_arcsec: Option<f64>,
    pub snr: Option<f64>,
    pub flux: Option<f64>,
    pub flux_error: Option<f64>,
    pub fwhm_pixels: Option<f64>,
    pub ellipticity: Option<f64>,
    pub angle_deg: Option<f64>,
    pub mag: Option<f64>,
    pub mag_error: Option<f64>,
    pub catalogue_band: Option<String>,
    pub catalogue_mag_source: Option<String>,
    pub mag_from: Option<String>,
    pub redshift: Option<f64>,
    pub redshift_source: Option<String>,
    pub diameter_arcmin: Option<f64>,
    pub axis_ratio: Option<f64>,
    pub position_angle: Option<f64>,
    pub sources: Vec<String>,
    pub matched: Option<Matched>,
    pub origin: super::saved::Origin,
    pub group: Option<usize>,
    pub group_rows: usize,
    pub group_positions: usize,
    pub members: Vec<String>,
    pub flags: Vec<String>,
    pub glyph: Glyph,
    /// Where the size and shape of the mark come from
    pub mark_basis: &'static str,
    pub canvas: (f64, f64),
    pub label_box: Option<Box2>,
    pub label_missing: Option<&'static str>,
    pub notes: Vec<String>,
}

/// The one catalogue object that lies near a detection, as a coincidence of positions.
#[derive(Debug, Clone)]
pub struct Matched {
    pub ra: f64,
    pub dec: f64,
    pub error_arcsec: Option<f64>,
    pub redshift_source: Option<String>,
    pub name: String,
    pub sources: Vec<String>,
    pub kind: Option<String>,
    pub class: Option<String>,
    pub diameter_arcmin: Option<f64>,
    pub redshift: Option<f64>,
    pub magnitude: Option<f64>,
    pub band: Option<String>,
    /// The service or file that gave the magnitude
    pub magnitude_source: Option<String>,
    pub separation_arcsec: f64,
    pub separation_pixels: f64,
    pub sigma: Option<f64>,
    pub chance: Option<f64>,
    pub confidence: &'static str,
}

fn f(v: Option<f64>, decimals: usize) -> String {
    v.map_or(String::new(), |v| format!("{v:.decimals$}"))
}

fn g(v: Option<f64>) -> String {
    v.map_or(String::new(), |v| format!("{v}"))
}

pub const CSV_HEAD: &[&str] = &[
    "id",
    "class",
    "name",
    "label",
    "kind",
    "catalogue_class",
    "x",
    "y",
    "ra",
    "dec",
    "position_basis",
    "error_arcsec",
    "snr",
    "flux",
    "flux_error",
    "fwhm_pixels",
    "ellipticity",
    "angle_deg",
    "mag",
    "mag_error",
    "mag_from",
    "redshift",
    "redshift_source",
    "diameter_arcmin",
    "axis_ratio",
    "position_angle_deg",
    "catalogue_sources",
    "match_name",
    "match_kind",
    "match_class",
    "match_redshift",
    "match_mag",
    "match_band",
    "match_separation_arcsec",
    "match_separation_pixels",
    "match_sigma",
    "match_chance",
    "match_confidence",
    "group",
    "group_members",
    "flags",
    "mark_shape",
    "mark_basis",
    "mark_a_pixels",
    "mark_b_pixels",
    "mark_angle_deg",
    "picture_x",
    "picture_y",
    "label_x",
    "label_y",
    "label_width",
    "label_height",
    "label_missing",
    "notes",
    "match_mag_source",
    "match_sources",
    "match_redshift_source",
    "match_ra",
    "match_dec",
    "match_error_arcsec",
    "field_record_id",
    "field_service_id",
    "field_row",
    "classification_reliable",
    "group_catalogue_rows",
    "group_catalogue_positions",
    "catalogue_band",
    "catalogue_mag_source",
];

/// The full table, one row for each mark, with the geometry that the picture was drawn with.
pub fn csv(records: &[Record]) -> Result<String, String> {
    let mut w = csv::WriterBuilder::new().from_writer(vec![]);
    w.write_record(CSV_HEAD).map_err(|e| e.to_string())?;
    for r in records {
        let m = r.matched.as_ref();
        let (a, b, angle) = match &r.glyph {
            Glyph::Circle { r } => (*r, *r, None),
            Glyph::Ellipse { a, b, angle } => (*a, *b, Some(*angle)),
            Glyph::Square { half } | Glyph::Diamond { half } => (*half, *half, None),
        };
        let lb = r.label_box.as_ref();
        let row = [
            r.id.to_string(),
            r.class.word().into(),
            r.name.clone(),
            r.label.clone(),
            r.kind.clone().unwrap_or_default(),
            r.class_text.clone().unwrap_or_default(),
            format!("{:.3}", r.x),
            format!("{:.3}", r.y),
            format!("{:.7}", r.ra),
            format!("{:+.7}", r.dec),
            r.basis.into(),
            f(r.error_arcsec, 4),
            f(r.snr, 2),
            g(r.flux),
            g(r.flux_error),
            f(r.fwhm_pixels, 2),
            f(r.ellipticity, 3),
            f(r.angle_deg, 1),
            f(r.mag, 4),
            f(r.mag_error, 4),
            r.mag_from.clone().unwrap_or_default(),
            g(r.redshift),
            r.redshift_source.clone().unwrap_or_default(),
            f(r.diameter_arcmin, 4),
            f(r.axis_ratio, 3),
            f(r.position_angle, 1),
            r.sources.join(";"),
            m.map(|m| m.name.clone()).unwrap_or_default(),
            m.and_then(|m| m.kind.clone()).unwrap_or_default(),
            m.and_then(|m| m.class.clone()).unwrap_or_default(),
            g(m.and_then(|m| m.redshift)),
            f(m.and_then(|m| m.magnitude), 4),
            m.and_then(|m| m.band.clone()).unwrap_or_default(),
            f(m.map(|m| m.separation_arcsec), 3),
            f(m.map(|m| m.separation_pixels), 3),
            f(m.and_then(|m| m.sigma), 2),
            f(m.and_then(|m| m.chance), 4),
            m.map(|m| m.confidence.to_string()).unwrap_or_default(),
            r.group.map(|g| g.to_string()).unwrap_or_default(),
            r.members.join("|"),
            r.flags.join(" "),
            r.glyph.word().into(),
            r.mark_basis.into(),
            format!("{a:.3}"),
            format!("{b:.3}"),
            f(angle, 2),
            format!("{:.3}", r.canvas.0),
            format!("{:.3}", r.canvas.1),
            f(lb.map(|b| b.x), 1),
            f(lb.map(|b| b.y), 1),
            f(lb.map(|b| b.w), 1),
            f(lb.map(|b| b.h), 1),
            r.label_missing.unwrap_or("").into(),
            r.notes.join(" | "),
            m.and_then(|m| m.magnitude_source.clone()).unwrap_or_default(),
            m.map(|m| m.sources.join(";")).unwrap_or_default(),
            m.and_then(|m| m.redshift_source.clone()).unwrap_or_default(),
            g(m.map(|m| m.ra)),
            g(m.map(|m| m.dec)),
            g(m.and_then(|m| m.error_arcsec)),
            r.origin.record.map(|i| i.to_string()).unwrap_or_default(),
            r.origin.service.map(|i| i.to_string()).unwrap_or_default(),
            r.origin.row.map(|i| i.to_string()).unwrap_or_default(),
            r.origin.reliable.map(|v| v.to_string()).unwrap_or_default(),
            r.group.map(|_| r.group_rows.to_string()).unwrap_or_default(),
            r.group.map(|_| r.group_positions.to_string()).unwrap_or_default(),
            r.catalogue_band.clone().unwrap_or_default(),
            r.catalogue_mag_source.clone().unwrap_or_default(),
        ];
        w.write_record(row).map_err(|e| e.to_string())?;
    }
    String::from_utf8(w.into_inner().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Siril splits a line at every comma and does not read CSV quoting: a quoted comma ("Foo, bar") makes it refuse the **whole**
/// list ("Malformed line found", Siril 1.4.6 run in its GUI). Quotes it removes by itself, so both are written as characters
/// that stay: `,` as `;` and `"` as `'`. Accents, other scripts, `=`, `;`, `#`, brackets and `{}` arrive unchanged.
fn siril_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ',' => ';',
            '"' => '\'',
            c => c,
        })
        .collect()
}

/// What Siril's `show -list=` and its annotation dialog read: comma separated, a header with the names of the columns,
/// `ra` and `dec` in decimal degrees, and `name`, `diameter` (arcminutes), `mag` and `type` only where they apply.
/// https://siril.readthedocs.io/en/stable/astrometry/annotations.html
pub fn siril(records: &[Record]) -> Result<String, String> {
    let mut w = csv::WriterBuilder::new().from_writer(vec![]);
    w.write_record(["ra", "dec", "name", "diameter", "mag", "type"]).map_err(|e| e.to_string())?;
    for r in records {
        // What a row of Siril says about "the object": for a catalogue object, what its catalogue says. A detection that has one
        // catalogue object near it is still a detection at its measured position; the type says so ("detection ~ galaxy"), and the
        // diameter and the magnitude are those of the catalogue object, as a catalogue gave them. A detection alone has no
        // diameter (its width is a measurement of the image, not a size of an object) and has its own measured magnitude, if the
        // image has a zero point. The measured magnitude of a matched detection is never mixed with the catalogue's: see --csv.
        let (diameter, mag, kind) = match (r.class, &r.matched) {
            (Class::Detection, Some(m)) => (
                m.diameter_arcmin,
                m.magnitude,
                format!("detection ~ {} ({})", m.kind.as_deref().unwrap_or("catalogue object"), m.confidence),
            ),
            (Class::Detection, None) => (None, r.mag, "detection".to_string()),
            (Class::Ambiguous, _) => (None, None, "ambiguous".to_string()),
            (Class::Catalogue, _) => {
                (r.diameter_arcmin, r.mag, r.kind.as_ref().map_or("catalogue".into(), |k| format!("catalogue {k}")))
            }
        };
        w.write_record([
            format!("{:.7}", r.ra),
            format!("{:.7}", r.dec),
            siril_text(&r.label),
            f(diameter, 4),
            f(mag, 3),
            siril_text(&kind),
        ])
        .map_err(|e| e.to_string())?;
    }
    String::from_utf8(w.into_inner().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Text of a DS9 region: it cannot hold braces nor the delimiter.
fn ds9_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '{' => '(',
            '}' => ')',
            ';' => ',',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// Regions of DS9 (https://ds9.si.edu/doc/ref/region.html) in `image` coordinates: the centre of the first pixel is 1,1.
pub fn ds9(records: &[Record], file: &str, o: &super::interchange::Origin) -> String {
    let mut s = String::from("# Region file format: DS9 version 4.1\n");
    let _ = writeln!(s, "# Made by astrocrab annotate for {}", ds9_text(file));
    let _ = writeln!(
        s,
        "# Image: {} x {} pixels, part {} of the file. The coordinates are `image`: the centre of the first pixel is 1,1 \
         and y grows upwards, as DS9 shows them. Load it on the same image and the same part.",
        o.width, o.height, o.part
    );
    s.push_str(
        "global color=green dashlist=8 3 width=1 font=\"helvetica 10 normal roman\" select=1 highlite=1 dash=0 fixed=0 \
         edit=1 move=1 delete=1 include=1 source=1\nimage\n",
    );
    for r in records {
        let shape = match &r.glyph {
            Glyph::Circle { r: rad } => format!("circle({:.3},{:.3},{:.3})", r.x, r.y, rad),
            Glyph::Ellipse { a, b, angle } => format!("ellipse({:.3},{:.3},{:.3},{:.3},{:.2})", r.x, r.y, a, b, angle),
            Glyph::Square { half } => format!("box({:.3},{:.3},{:.3},{:.3},0)", r.x, r.y, 2.0 * half, 2.0 * half),
            Glyph::Diamond { half } => format!(
                "polygon({:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3})",
                r.x,
                r.y - half,
                r.x + half,
                r.y,
                r.x,
                r.y + half,
                r.x - half,
                r.y
            ),
        };
        let colour = super::draw::hex(super::draw::colour(r.class));
        let kind = r.matched.as_ref().and_then(|m| m.kind.clone()).or_else(|| r.kind.clone());
        let tags = kind.map_or(String::new(), |k| format!(" tag={{{}}}", ds9_text(&k)));
        let _ =
            writeln!(s, "{shape} # color={colour} text={{{}}} tag={{{}}}{tags}", ds9_text(&r.label), r.class.word());
    }
    s
}

fn put(o: &mut Map<String, Value>, k: &str, v: Option<Value>) {
    if let Some(v) = v {
        o.insert(k.into(), v);
    }
}

fn round(v: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (v * k).round() / k
}

/// A record as JSON: what is not known is not there.
pub fn json_of(r: &Record) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), json!(r.id));
    o.insert("class".into(), json!(r.class.word()));
    o.insert("name".into(), json!(r.name));
    o.insert("label".into(), json!(r.label));
    o.insert(
        "position".into(),
        json!({"x": round(r.x, 3), "y": round(r.y, 3), "ra": r.ra, "dec": r.dec, "basis": r.basis}),
    );
    put(&mut o, "kind", r.kind.clone().map(Value::from));
    put(&mut o, "catalogue_class", r.class_text.clone().map(Value::from));
    let mut measured = Map::new();
    put(&mut measured, "error_arcsec", r.error_arcsec.map(|v| json!(round(v, 4))));
    put(&mut measured, "snr", r.snr.map(Value::from));
    put(&mut measured, "flux", r.flux.map(Value::from));
    put(&mut measured, "flux_error", r.flux_error.map(Value::from));
    put(&mut measured, "fwhm_pixels", r.fwhm_pixels.map(Value::from));
    put(&mut measured, "ellipticity", r.ellipticity.map(Value::from));
    put(&mut measured, "angle_deg", r.angle_deg.map(Value::from));
    if r.basis == "measured" {
        o.insert("measured".into(), Value::Object(measured));
    }
    if let Some(m) = r.mag {
        let mut mag = json!({"value":m,"error":r.mag_error,"from":r.mag_from});
        if r.basis == "catalogue" {
            mag["band"] = json!(r.catalogue_band);
            mag["service"] = json!(r.catalogue_mag_source);
        }
        o.insert("magnitude".into(), mag);
    }
    put(&mut o, "redshift", r.redshift.map(|z| json!({"value": z, "source": r.redshift_source})));
    let mut shape = Map::new();
    put(&mut shape, "diameter_arcmin", r.diameter_arcmin.map(Value::from));
    put(&mut shape, "axis_ratio", r.axis_ratio.map(Value::from));
    put(&mut shape, "position_angle_deg", r.position_angle.map(Value::from));
    if !shape.is_empty() {
        o.insert("published_shape".into(), Value::Object(shape));
    }
    if !r.sources.is_empty() {
        o.insert("catalogue_sources".into(), json!(r.sources));
    }
    if let Some(m) = &r.matched {
        let mut v = Map::new();
        v.insert("name".into(), json!(m.name));
        v.insert("sources".into(), json!(m.sources));
        v.insert("ra".into(), json!(m.ra));
        v.insert("dec".into(), json!(m.dec));
        put(&mut v, "error_arcsec", m.error_arcsec.map(Value::from));
        put(&mut v, "redshift_source", m.redshift_source.clone().map(Value::from));
        put(&mut v, "kind", m.kind.clone().map(Value::from));
        put(&mut v, "class", m.class.clone().map(Value::from));
        put(&mut v, "redshift", m.redshift.map(Value::from));
        put(
            &mut v,
            "magnitude",
            m.magnitude
                .map(|x| json!({"value": x, "band": m.band, "service": m.magnitude_source, "from": "the catalogue object, not the measurement"})),
        );
        put(&mut v, "diameter_arcmin", m.diameter_arcmin.map(Value::from));
        v.insert("separation_arcsec".into(), json!(round(m.separation_arcsec, 3)));
        v.insert("separation_pixels".into(), json!(round(m.separation_pixels, 3)));
        put(&mut v, "sigma", m.sigma.map(|s| json!(round(s, 2))));
        put(&mut v, "chance_probability", m.chance.map(|p| json!(round(p, 5))));
        v.insert("confidence".into(), json!(m.confidence));
        v.insert(
            "meaning".into(),
            json!("positions coincide within the matching radius; this is not an identification"),
        );
        let mut matched = Value::Object(v);
        r.origin.attach(&mut matched);
        o.insert("catalogue_match".into(), matched);
    }
    if let Some(g) = r.group {
        o.insert("ambiguity".into(), json!({"group": g, "members": r.members,"catalogue_rows":r.group_rows,"catalogue_positions":r.group_positions}));
    }
    if !r.flags.is_empty() {
        o.insert("flags".into(), json!(r.flags));
    }
    let (a, b, angle) = match &r.glyph {
        Glyph::Circle { r } => (*r, *r, None),
        Glyph::Ellipse { a, b, angle } => (*a, *b, Some(*angle)),
        Glyph::Square { half } | Glyph::Diamond { half } => (*half, *half, None),
    };
    o.insert(
        "mark".into(),
        json!({"shape": r.glyph.word(), "basis": r.mark_basis, "a_pixels": round(a, 3), "b_pixels": round(b, 3), "angle_deg": angle.map(|a| round(a, 2)),
            "picture": {"x": round(r.canvas.0, 3), "y": round(r.canvas.1, 3)}}),
    );
    o.insert(
        "label_box".into(),
        match &r.label_box {
            Some(b) => json!({"x": b.x, "y": b.y, "width": b.w, "height": b.h}),
            None => json!({"missing": r.label_missing.unwrap_or("no label")}),
        },
    );
    if !r.notes.is_empty() {
        o.insert("notes".into(), json!(r.notes));
    }
    let mut result = Value::Object(o);
    if r.matched.is_none() {
        r.origin.attach(&mut result);
    }
    result
}

/// A short table for the terminal: the first `limit` marks.
pub fn text(records: &[Record], limit: usize) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "{:>4} {:<9} {:<26} {:>9} {:>9} {:>11} {:>10} {:<10} {:>7} {:>8}  match / group / source",
        "id", "class", "name", "x", "y", "ra", "dec", "kind", "mag", "z"
    );
    for r in records.iter().take(limit) {
        let mut m = match (&r.matched, r.group) {
            (Some(m), _) => {
                format!(
                    "{} ({:.2}\", {})",
                    m.name.chars().take(26).collect::<String>(),
                    m.separation_arcsec,
                    m.confidence
                )
            }
            (None, Some(g)) => format!(
                "group {g} ({}, {} row{} at {} position{})",
                r.basis,
                r.group_rows,
                if r.group_rows == 1 { "" } else { "s" },
                r.group_positions,
                if r.group_positions == 1 { "" } else { "s" }
            ),
            _ => String::new(),
        };
        let sources = r.matched.as_ref().map_or(&r.sources, |m| &m.sources);
        if !sources.is_empty() {
            let _ = write!(m, " [{}]", sources.join(", "));
        }
        if let Some(id) = r.origin.record {
            let _ = write!(m, " record {id}");
        }
        if r.origin.reliable == Some(false) {
            m.push_str(" (uncertain classification)");
        }
        let _ = writeln!(
            s,
            "{:>4} {:<9} {:<26} {:>9.2} {:>9.2} {:>11.6} {:>+10.6} {:<10} {:>7} {:>8}  {m}",
            r.id,
            r.class.word(),
            r.name.chars().take(26).collect::<String>(),
            r.x,
            r.y,
            r.ra,
            r.dec,
            r.kind.as_deref().unwrap_or("-"),
            r.mag.map_or("-".into(), |v| match &r.catalogue_band {
                Some(band) => format!("{v:.2} {band}"),
                None => format!("{v:.2}"),
            }),
            r.redshift.map_or("-".into(), |v| format!("{v:.4}")),
        );
    }
    if records.len() > limit {
        let _ = writeln!(s, "... {} more: see --csv, --siril, --ds9 or --report", records.len() - limit);
    }
    s
}
