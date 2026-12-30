//! FITS primary images and extensions. The comparison writer renames a
//! completed file. New processing products use exclusive creation.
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
                    let mut t_out = String::new();
                    for c in ascii(t).chars() {
                        let escaped = c == '\'';
                        if t_out.len() + 1 + usize::from(escaped) > 68 {
                            break;
                        }
                        t_out.push(c);
                        if escaped {
                            t_out.push(c);
                        }
                    }
                    let t = t_out;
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

pub(crate) fn block(cards: &[Card]) -> Vec<u8> {
    let mut out: Vec<u8> = cards.iter().flat_map(|c| format_card(c).into_bytes()).collect();
    out.extend(format!("{:<80}", "END").into_bytes());
    out.resize(out.len().div_ceil(2880) * 2880, b' ');
    out
}

/// The WCS keywords of a header, with the reference pixel moved by `(dx, dy)` pixels (what a cutout needs).
pub fn wcs_cards(h: &Header, dx: f64, dy: f64) -> Vec<Card> {
    // Follow Sky::new's precedence and emit just one linear transform.
    // Once a cube plane is selected, higher axes have no place in this WCS.
    let mut out = vec![];
    let pairs = [("1_1", "PC001001"), ("1_2", "PC001002"), ("2_1", "PC002001"), ("2_2", "PC002002")];
    let cd = pairs.iter().any(|(ij, _)| h.has(&format!("CD{ij}")));
    let mut pc = false;
    for (ij, legacy) in pairs {
        let key = format!("{}{ij}", if cd { "CD" } else { "PC" });
        let src = if cd || h.has(&key) { &key } else { legacy };
        if let Ok(Some(v)) = h.float(src) {
            out.push(float(&key, v, ""));
            pc = !cd;
        }
    }
    if let Some(frame) = h.text("RADESYS").or_else(|| h.text("RADECSYS")) {
        out.push(text("RADESYS", &frame, ""));
    }
    if let Ok(Some(year)) = h.float(if h.has("EQUINOX") { "EQUINOX" } else { "EPOCH" }) {
        out.push(float("EQUINOX", year, ""));
    }
    for c in h.cards().filter(|c| c.valued) {
        let k = c.key;
        let numeric = matches!(
            k,
            "CRVAL1"
                | "CRVAL2"
                | "CRPIX1"
                | "CRPIX2"
                | "LONPOLE"
                | "LATPOLE"
                | "A_ORDER"
                | "B_ORDER"
                | "AP_ORDER"
                | "BP_ORDER"
                | "A_DMAX"
                | "B_DMAX"
        ) || (!cd && matches!(k, "CDELT1" | "CDELT2"))
            || (!cd && !pc && matches!(k, "CROTA1" | "CROTA2"))
            || ["PV1_", "PV2_", "A_", "B_", "AP_", "BP_"].iter().any(|p| {
                k.strip_prefix(p).is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit() || c == b'_'))
            });
        if numeric {
            if let Ok(Some(v)) = h.float(k) {
                let v = match k {
                    "CRPIX1" => v - dx,
                    "CRPIX2" => v - dy,
                    _ => v,
                };
                if k.ends_with("_ORDER") {
                    out.push(int(k, v as i64, ""));
                } else {
                    out.push(float(k, v, ""));
                }
            }
        } else if matches!(k, "CTYPE1" | "CTYPE2" | "CUNIT1" | "CUNIT2")
            && let Some(t) = h.text(k)
        {
            out.push(text(k, &t, ""));
        }
    }
    out
}

/// Serialize with bounded scratch space even for a stack and its coverage map.
fn encode(mut out: impl std::io::Write, hdus: &[Hdu<'_>]) -> std::io::Result<()> {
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
        out.write_all(&block(&cards))?;
        let size = hdu.w * hdu.h;

        let len = match hdu.data {
            Data::F32(d) if d.len() == size => {
                let mut bytes = vec![0u8; 64 * 1024];
                for chunk in d.chunks(16384) {
                    let buf = &mut bytes[..chunk.len() * 4];
                    for (dest, v) in buf.as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
                        dest.copy_from_slice(&v.to_be_bytes());
                    }
                    out.write_all(buf)?;
                }
                4 * size
            }
            Data::U8(d) if d.len() == size => {
                out.write_all(d)?;
                size
            }
            _ => return Err(std::io::Error::other("internal error: the data do not fill the image")),
        };
        out.write_all(&[0u8; 2880][..(2880 - len % 2880) % 2880])?;
    }
    out.flush()
}

/// A new product is never allowed to replace a name, even if a different
/// process created the destination after the initial checks.
pub(crate) fn create(path: &Path, hdus: &[Hdu<'_>]) -> Result<(), String> {
    let file = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    encode(std::io::BufWriter::new(file), hdus).map_err(|e| {
        let _ = std::fs::remove_file(path);
        format!("{}: {e}", path.display())
    })
}

/// Writes the HDUs to path. Without overwrite, an existing file is an error.
pub fn write(path: &Path, hdus: &[Hdu], overwrite: bool) -> Result<(), String> {
    if path.exists() && !overwrite {
        return Err(format!(
            "{}: exists already; use --overwrite to replace the files of an earlier run",
            path.display()
        ));
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    let mut buffer = std::fs::File::create_new(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let written = encode(&mut buffer, hdus);
    drop(buffer);
    written.and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// A sky-aligned classification map, opened exclusively. Higher axes of
/// a selected plane are absent from this two-dimensional product.
pub(crate) fn classification(
    path: &Path,
    size: (usize, usize),
    data: &[u8],
    header: Option<&Header>,
    labels: &[&str],
    threshold: f64,
) -> Result<(), String> {
    use std::io::Write;
    let (w, h) = size;
    if data.len() != w * h {
        return Err("invalid size of output mask".into());
    }
    let mut keys = vec![
        card("SIMPLE", Value::Bool(true), ""),
        int("BITPIX", 8, ""),
        int("NAXIS", 2, ""),
        int("NAXIS1", w as i64, ""),
        int("NAXIS2", h as i64, ""),
        text("EXTNAME", "DETECTIONS", ""),
        text("CREATOR", &format!("astrocrab {}", env!("CARGO_PKG_VERSION")), ""),
        float("THRESH", threshold, "selection score"),
    ];
    if let Some(h) = header {
        keys.extend(wcs_cards(h, 0., 0.));
    }
    for line in labels {
        keys.extend(history(line))
    }
    let mut f = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pad = (2880 - data.len() % 2880) % 2880;
    f.write_all(&block(&keys))
        .and_then(|_| f.write_all(data))
        .and_then(|_| f.write_all(&[0u8; 2880][..pad]))
        .and_then(|_| f.flush())
        .map_err(|e| format!("{}: {e}", path.display()))
}
