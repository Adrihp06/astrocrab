//! The marks as tables that other programs read natively: a VOTable (TOPCAT, Aladin, Astropy, STILTS), an ECSV (Astropy)
//! and a Gnuastro text table (`asttable`). All three are written from the same typed columns, so units, UCDs and null
//! values mean the same in each. Positions are ICRS decimal degrees; pixels are FITS pixels (the centre of the first one
//! is 1,1, y grows upwards). A value that is not known is written as the null of its type, never as 0.
use super::export::Record;
use crate::model::clean;
use serde_json::json;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Int,
    Float,
    Text,
}

pub struct Col {
    pub name: &'static str,
    pub kind: Kind,
    pub unit: &'static str,
    pub ucd: &'static str,
    pub about: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
}

/// What is told about the image the marks belong to.
pub struct Origin<'a> {
    pub file: &'a str,
    pub part: usize,
    pub width: usize,
    pub height: usize,
}

const NULL_INT: i64 = -1;

macro_rules! col {
    ($name:expr, $kind:ident, $unit:expr, $ucd:expr, $about:expr) => {
        Col { name: $name, kind: Kind::$kind, unit: $unit, ucd: $ucd, about: $about }
    };
}

pub const COLUMNS: &[Col] = &[
    col!("id", Int, "", "meta.record", "Number of the mark in the picture and in the other exports"),
    col!("name", Text, "", "meta.id;meta.main", "Name of the detection (d1, d2, ...) or of the catalogue object"),
    col!("label", Text, "", "meta.id", "Text of the label of the mark"),
    col!(
        "mark",
        Text,
        "",
        "meta.code.class",
        "detection (measured in the image), catalogue (listed by a catalogue, nothing detected) or ambiguous"
    ),
    col!(
        "kind",
        Text,
        "",
        "src.class",
        "Kind that the catalogues publish for the object, filed by astrocrab; not a classification of its own"
    ),
    col!("catalogue_class", Text, "", "src.class", "Class as the catalogue wrote it"),
    col!("ra", Float, "deg", "pos.eq.ra;meta.main", "Right ascension, ICRS, decimal degrees"),
    col!("dec", Float, "deg", "pos.eq.dec;meta.main", "Declination, ICRS, decimal degrees"),
    col!("x", Float, "pix", "pos.cartesian.x", "FITS pixel x: the centre of the first pixel is 1"),
    col!("y", Float, "pix", "pos.cartesian.y", "FITS pixel y: the centre of the first pixel is 1, y grows upwards"),
    col!(
        "position_basis",
        Text,
        "",
        "meta.note",
        "measured (centre fitted in the image) or catalogue (position as published)"
    ),
    col!("error_arcsec", Float, "arcsec", "stat.error;pos.eq", "1 sigma error of the position, measured or published"),
    col!("snr", Float, "", "stat.snr", "Signal to noise of the detection"),
    col!("flux", Float, "", "phot.flux", "Flux measured in the image, in the units of its pixels"),
    col!("flux_error", Float, "", "stat.error;phot.flux", "1 sigma error of the flux"),
    col!("fwhm_pixels", Float, "pix", "phys.size;instr.det.psf", "Width of the detection at half height, measured"),
    col!("ellipticity", Float, "", "src.ellipticity", "Ellipticity of the detection, measured"),
    col!("angle_deg", Float, "deg", "pos.posAng", "Angle of the detection in the image, measured"),
    col!(
        "mag",
        Float,
        "mag",
        "phot.mag",
        "Magnitude: the catalogue's for a catalogue object, measured with a zero point for a detection"
    ),
    col!("mag_error", Float, "mag", "stat.error;phot.mag", "Error of the magnitude"),
    col!("mag_from", Text, "", "meta.ref", "Where the magnitude comes from"),
    col!("redshift", Float, "", "src.redshift", "Redshift as published"),
    col!("diameter_arcmin", Float, "arcmin", "phys.angSize", "Diameter as published"),
    col!("axis_ratio", Float, "", "phys.size.axisRatio", "Axis ratio as published"),
    col!("position_angle_deg", Float, "deg", "pos.posAng", "Position angle as published, from north to east"),
    col!(
        "catalogue_sources",
        Text,
        "",
        "meta.ref",
        "Services or files for the entry or its unique match, separated by semicolons"
    ),
    col!("match_name", Text, "", "meta.id", "Name of the one catalogue object near a detection"),
    col!("match_kind", Text, "", "src.class", "Kind of that object"),
    col!(
        "match_separation_arcsec",
        Float,
        "arcsec",
        "pos.angDistance",
        "Separation between the detection and that object"
    ),
    col!(
        "match_confidence",
        Text,
        "",
        "meta.note",
        "high, moderate or low: arithmetic on the separation and the density, not a classifier"
    ),
    col!("group", Int, "", "meta.id.assoc", "Number of the ambiguity group, if the mark is in one"),
    col!("flags", Text, "", "meta.code.qual", "Warnings about the mark, separated by spaces"),
];

fn float(v: Option<f64>) -> Cell {
    v.filter(|v| v.is_finite()).map_or(Cell::Null, Cell::Float)
}

fn text(v: Option<&str>) -> Cell {
    match v {
        Some(s) if !s.is_empty() => Cell::Text(clean(s)),
        _ => Cell::Null,
    }
}

pub fn rows(records: &[Record]) -> Vec<Vec<Cell>> {
    records
        .iter()
        .map(|r| {
            let m = r.matched.as_ref();
            let sources = r.matched.as_ref().map_or(&r.sources, |m| &m.sources).join(";");
            vec![
                Cell::Int(r.id as i64),
                text(Some(&r.name)),
                text(Some(&r.label)),
                Cell::Text(r.class.word().into()),
                text(r.kind.as_deref()),
                text(r.class_text.as_deref()),
                float(Some(r.ra)),
                float(Some(r.dec)),
                float(Some(r.x)),
                float(Some(r.y)),
                Cell::Text(r.basis.into()),
                float(r.error_arcsec),
                float(r.snr),
                float(r.flux),
                float(r.flux_error),
                float(r.fwhm_pixels),
                float(r.ellipticity),
                float(r.angle_deg),
                float(r.mag),
                float(r.mag_error),
                text(r.mag_from.as_deref()),
                float(r.redshift),
                float(r.diameter_arcmin),
                float(r.axis_ratio),
                float(r.position_angle),
                text(Some(&sources)),
                text(m.map(|m| m.name.as_str())),
                text(m.and_then(|m| m.kind.as_deref())),
                float(m.map(|m| m.separation_arcsec)),
                text(m.map(|m| m.confidence)),
                r.group.map_or(Cell::Null, |g| Cell::Int(g as i64)),
                text(Some(&r.flags.join(" "))),
            ]
        })
        .collect()
}

/// The text that XML allows: no control characters other than tab, line feed and carriage return, then escaped.
fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 || c == '\u{7f}' || ('\u{fffe}'..='\u{ffff}').contains(&c) => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn software() -> String {
    format!("astrocrab {}", env!("CARGO_PKG_VERSION"))
}

const CONVENTION: &str = "ra and dec: ICRS degrees. x and y: FITS pixels, the centre of the first pixel is 1,1 and y grows upwards. \
    A detection is a measurement in this image; a catalogue row is a position that a catalogue publishes; a match is a \
    coincidence of positions, not an identity. Nothing here says that an object is new.";

/// VOTable 1.4, TABLEDATA, one RESOURCE with one TABLE. `FIELD`s carry datatype, unit and UCD; nulls are NaN for numbers
/// with decimals and -1 for the integers, and `arraysize="*"` text is empty.
pub fn votable(rows: &[Vec<Cell>], o: &Origin) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<VOTABLE version=\"1.4\" xmlns=\"http://www.ivoa.net/xml/VOTable/v1.3\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://www.ivoa.net/xml/VOTable/v1.3 http://www.ivoa.net/xml/VOTable/VOTable-1.4.xsd\">\n");
    let _ = writeln!(s, " <DESCRIPTION>{}</DESCRIPTION>", xml(CONVENTION));
    s.push_str(" <COOSYS ID=\"icrs\" system=\"ICRS\"/>\n");
    s.push_str(" <RESOURCE name=\"astrocrab\" type=\"results\">\n");
    let _ = writeln!(s, "  <INFO name=\"QUERY_STATUS\" value=\"OK\"/>");
    let _ = writeln!(s, "  <INFO name=\"software\" value=\"{}\"/>", xml(&software()));
    let _ = writeln!(
        s,
        "  <PARAM name=\"image_file\" datatype=\"char\" arraysize=\"*\" ucd=\"meta.id;meta.dataset\" value=\"{}\"/>",
        xml(&clean(o.file))
    );
    let _ = writeln!(s, "  <PARAM name=\"image_part\" datatype=\"int\" value=\"{}\"/>", o.part);
    let _ = writeln!(s, "  <PARAM name=\"image_width\" datatype=\"int\" unit=\"pix\" value=\"{}\"/>", o.width);
    let _ = writeln!(s, "  <PARAM name=\"image_height\" datatype=\"int\" unit=\"pix\" value=\"{}\"/>", o.height);
    s.push_str("  <PARAM name=\"pixel_convention\" datatype=\"char\" arraysize=\"*\" value=\"FITS: the centre of the first pixel is 1,1; y grows upwards\"/>\n");
    s.push_str("  <TABLE name=\"marks\">\n");
    for c in COLUMNS {
        let datatype = match c.kind {
            Kind::Int => "int",
            Kind::Float => "double",
            Kind::Text => "char",
        };
        let mut f = format!("   <FIELD ID=\"{0}\" name=\"{0}\" datatype=\"{datatype}\"", c.name);
        if c.kind == Kind::Text {
            f.push_str(" arraysize=\"*\"");
        }
        if !c.unit.is_empty() {
            let _ = write!(f, " unit=\"{}\"", c.unit);
        }
        let _ = write!(f, " ucd=\"{}\"", c.ucd);
        if c.name == "ra" || c.name == "dec" {
            f.push_str(" ref=\"icrs\"");
        }
        f.push('>');
        let _ = write!(s, "{f}\n    <DESCRIPTION>{}</DESCRIPTION>\n", xml(c.about));
        if c.kind == Kind::Int {
            let _ = writeln!(s, "    <VALUES null=\"{NULL_INT}\"/>");
        }
        s.push_str("   </FIELD>\n");
    }
    s.push_str("   <DATA>\n    <TABLEDATA>\n");
    for row in rows {
        s.push_str("     <TR>");
        for (c, cell) in COLUMNS.iter().zip(row) {
            let v = match cell {
                Cell::Null => match c.kind {
                    Kind::Int => NULL_INT.to_string(),
                    Kind::Float => "NaN".into(),
                    Kind::Text => String::new(),
                },
                Cell::Int(i) => i.to_string(),
                Cell::Float(x) => format!("{x}"),
                Cell::Text(t) => xml(t),
            };
            let _ = write!(s, "<TD>{v}</TD>");
        }
        s.push_str("</TR>\n");
    }
    s.push_str("    </TABLEDATA>\n   </DATA>\n  </TABLE>\n </RESOURCE>\n</VOTABLE>\n");
    s
}

fn csv_cell(c: &Cell, kind: Kind) -> String {
    match c {
        Cell::Null => match kind {
            Kind::Int => NULL_INT.to_string(),
            Kind::Float => "nan".into(),
            Kind::Text => String::new(),
        },
        Cell::Int(i) => i.to_string(),
        Cell::Float(x) => format!("{x}"),
        Cell::Text(t) => t.clone(),
    }
}

/// ECSV 1.0 (https://github.com/astropy/astropy-APEs/blob/main/APE6.rst), comma separated. Text is always quoted so that an
/// empty text is an empty text and not a missing value; `-1` is the null of the integers and `nan` that of the others.
pub fn ecsv(rows: &[Vec<Cell>], o: &Origin) -> Result<String, String> {
    let mut s = String::from("# %ECSV 1.0\n# ---\n# delimiter: ','\n# datatype:\n");
    for c in COLUMNS {
        let datatype = match c.kind {
            Kind::Int => "int64",
            Kind::Float => "float64",
            Kind::Text => "string",
        };
        let mut d = json!({"name": c.name, "datatype": datatype, "description": c.about});
        if !c.unit.is_empty() {
            d["unit"] = json!(c.unit);
        }
        d["meta"] = json!({"ucd": c.ucd});
        let _ = writeln!(s, "# - {}", serde_json::to_string(&d).map_err(|e| e.to_string())?);
    }
    let meta = json!({"software": software(), "image_file": clean(o.file), "image_part": o.part,
        "image_width": o.width, "image_height": o.height, "coordinates": "ra, dec: ICRS degrees",
        "pixels": "FITS: the centre of the first pixel is 1,1; y grows upwards", "nulls": "nan for numbers, -1 for the integers",
        "reading": CONVENTION});
    let _ = writeln!(s, "# meta: {}", serde_json::to_string(&meta).map_err(|e| e.to_string())?);
    s.push_str(&COLUMNS.iter().map(|c| c.name).collect::<Vec<_>>().join(","));
    s.push('\n');
    for row in rows {
        let line: Vec<String> = COLUMNS
            .iter()
            .zip(row)
            .map(|(c, v)| match c.kind {
                Kind::Text => format!("\"{}\"", csv_cell(v, c.kind).replace('"', "\"\"")),
                _ => csv_cell(v, c.kind),
            })
            .collect();
        s.push_str(&line.join(","));
        s.push('\n');
    }
    Ok(s)
}

/// Text that Gnuastro reads (`asttable`): `# Column N: NAME [unit, type, blank] comment`. Text columns have a fixed width
/// (the longest value, in bytes) and may hold spaces; characters beyond ASCII become `?` because Gnuastro counts bytes.
pub fn gnuastro(rows: &[Vec<Cell>], o: &Origin) -> String {
    let ascii = |t: &str| -> String {
        t.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c } else { '?' }).collect()
    };
    let widths: Vec<usize> = COLUMNS
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if c.kind == Kind::Text {
                rows.iter()
                    .map(|r| match &r[i] {
                        Cell::Text(t) => ascii(t).len(),
                        _ => 0,
                    })
                    .max()
                    .unwrap_or(0)
                    .max(1)
            } else {
                0
            }
        })
        .collect();
    let mut s = format!(
        "# Made by {} for {} (part {}, {} x {} pixels).\n# ra, dec: ICRS degrees. x, y: FITS pixels, the centre of the first pixel is 1,1.\n",
        software(),
        ascii(&clean(o.file)),
        o.part,
        o.width,
        o.height
    );
    for (i, c) in COLUMNS.iter().enumerate() {
        let (ty, blank) = match c.kind {
            Kind::Int => ("i64".to_string(), NULL_INT.to_string()),
            Kind::Float => ("f64".to_string(), "nan".to_string()),
            Kind::Text => (format!("str{}", widths[i]), "-".to_string()),
        };
        let unit = if c.unit.is_empty() { "---" } else { c.unit };
        let _ = writeln!(
            s,
            "# Column {}: {} [{}, {}, {}] {}",
            i + 1,
            c.name.to_uppercase(),
            unit,
            ty,
            blank,
            ascii(c.about)
        );
    }
    for row in rows {
        let mut line = String::new();
        for (i, (c, v)) in COLUMNS.iter().zip(row).enumerate() {
            if i > 0 {
                line.push(' ');
            }
            match (c.kind, v) {
                (Kind::Text, Cell::Text(t)) => {
                    let t = ascii(t);
                    let _ = write!(line, "{t:<w$}", w = widths[i]);
                }
                (Kind::Text, _) => {
                    let _ = write!(line, "{:<w$}", "-", w = widths[i]);
                }
                (_, v) => line.push_str(&csv_cell(v, c.kind)),
            }
        }
        s.push_str(line.trim_end());
        s.push('\n');
    }
    s
}
