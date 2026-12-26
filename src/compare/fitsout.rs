//! Writing FITS images: a primary image and image extensions, with the WCS of the science image copied over. The file is
//! written whole under another name and then renamed, so a failure never leaves half a file or touches an existing one.
use crabfits::Header;
use std::path::Path;

#[derive(Debug, Clone)]
pub enum Value {
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

#[derive(Debug, Clone)]
pub struct Card {
    pub key: String,
    pub value: Option<Value>,
    pub comment: String,
}

pub fn card(key: &str, value: Value, comment: &str) -> Card {
    Card { key: key.into(), value: Some(value), comment: comment.into() }
}

pub fn text(key: &str, v: &str, comment: &str) -> Card {
    card(key, Value::Text(v.into()), comment)
}
pub fn float(key: &str, v: f64, comment: &str) -> Card {
    card(key, Value::Float(v), comment)
}
pub fn int(key: &str, v: i64, comment: &str) -> Card {
    card(key, Value::Int(v), comment)
}
pub fn history(v: &str) -> Vec<Card> {
    v.as_bytes()
        .chunks(70)
        .map(|c| Card { key: "HISTORY".into(), value: None, comment: String::from_utf8_lossy(c).into_owned() })
        .collect()
}

pub enum Data<'a> {
    F32(&'a [f32]),
    U8(&'a [u8]),
}

pub struct Hdu<'a> {
    pub name: &'a str,
    pub w: usize,
    pub h: usize,
    pub cards: Vec<Card>,
    pub data: Data<'a>,
}

fn ascii(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c } else { '?' }).collect()
}

fn format_card(c: &Card) -> String {
    let key = ascii(&c.key);
    let line = match &c.value {
        None => format!("{:<8}{}", key, ascii(&c.comment)),
        Some(v) => {
            let value = match v {
                Value::Text(t) => {
                    let t: String = ascii(t).chars().take(66).collect::<String>().replace('\'', "''");
                    format!("{:<20}", format!("'{:<8}'", t))
                }
                Value::Int(i) => format!("{i:>20}"),
                Value::Float(f) => format!("{:>20}", format!("{f:.12e}").replace('e', "E")),
                Value::Bool(b) => format!("{:>20}", if *b { "T" } else { "F" }),
            };
            let mut l = format!("{key:<8}= {value}");
            if !c.comment.is_empty() {
                l.push_str(" / ");
                l.push_str(&ascii(&c.comment));
            }
            l
        }
    };
    let mut line: String = line.chars().take(80).collect();
    while line.len() < 80 {
        line.push(' ');
    }
    line
}

fn block(cards: &[Card]) -> Vec<u8> {
    let mut out: Vec<u8> = cards.iter().flat_map(|c| format_card(c).into_bytes()).collect();
    out.extend(format!("{:<80}", "END").into_bytes());
    out.resize(out.len().div_ceil(2880) * 2880, b' ');
    out
}

/// The WCS keywords of a header, with the reference pixel moved by `(dx, dy)` pixels (what a cutout needs).
pub fn wcs_cards(h: &Header, dx: f64, dy: f64) -> Vec<Card> {
    let mut out = vec![];
    for c in h.cards().filter(|c| c.valued) {
        let k = c.key;
        let numeric =
            (k.starts_with("CRVAL") || k.starts_with("CDELT") || k.starts_with("PV") || k.starts_with("CRPIX"))
                || (k.len() == 6 && (k.starts_with("CD") || k.starts_with("PC")) && k.as_bytes()[3] == b'_')
                || ["LONPOLE", "LATPOLE", "EQUINOX", "A_ORDER", "B_ORDER", "AP_ORDER", "BP_ORDER", "A_DMAX", "B_DMAX"]
                    .contains(&k)
                || ["A_", "B_", "AP_", "BP_"]
                    .iter()
                    .any(|p| k.starts_with(p) && k[p.len()..].chars().all(|c| c.is_ascii_digit() || c == '_'));
        let texty = k.starts_with("CTYPE") || k.starts_with("CUNIT") || k == "RADESYS";
        if numeric {
            if let Ok(Some(v)) = h.float(k) {
                let v = match k {
                    "CRPIX1" => v - dx,
                    "CRPIX2" => v - dy,
                    _ => v,
                };
                if k.contains("ORDER") {
                    out.push(int(k, v as i64, ""));
                } else {
                    out.push(float(k, v, ""));
                }
            }
        } else if texty && let Some(t) = h.text(k) {
            out.push(text(k, &t, ""));
        }
    }
    out
}

/// Writes the HDUs to `path`. Without `overwrite`, an existing file is an error.
pub fn write(path: &Path, hdus: &[Hdu], overwrite: bool) -> Result<(), String> {
    if path.exists() && !overwrite {
        return Err(format!(
            "{}: exists already; use --overwrite to replace the files of an earlier run",
            path.display()
        ));
    }
    let mut bytes = vec![];
    for (n, hdu) in hdus.iter().enumerate() {
        let bitpix = match hdu.data {
            Data::F32(_) => -32,
            Data::U8(_) => 8,
        };
        let mut cards = vec![];
        if n == 0 {
            cards.push(card("SIMPLE", Value::Bool(true), "conforms to FITS standard"));
        } else {
            cards.push(text("XTENSION", "IMAGE", "image extension"));
        }
        cards.push(int("BITPIX", bitpix, ""));
        cards.push(int("NAXIS", 2, ""));
        cards.push(int("NAXIS1", hdu.w as i64, ""));
        cards.push(int("NAXIS2", hdu.h as i64, ""));
        if n == 0 {
            if hdus.len() > 1 {
                cards.push(card("EXTEND", Value::Bool(true), ""));
            }
        } else {
            cards.push(int("PCOUNT", 0, ""));
            cards.push(int("GCOUNT", 1, ""));
        }
        cards.push(text("EXTNAME", hdu.name, ""));
        cards.extend(hdu.cards.iter().cloned());
        bytes.extend(block(&cards));
        match hdu.data {
            Data::F32(d) => {
                if d.len() != hdu.w * hdu.h {
                    return Err("internal error: the data do not fill the image".into());
                }
                bytes.extend(d.iter().flat_map(|v| v.to_be_bytes()));
            }
            Data::U8(d) => bytes.extend_from_slice(d),
        }
        bytes.resize(bytes.len().div_ceil(2880) * 2880, 0);
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}
