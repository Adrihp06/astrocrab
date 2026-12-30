//! Strict VOTable reader (TABLEDATA, BINARY and BINARY2). When in doubt, an error: never "zero rows".
use crate::model::Error;
use roxmltree::{Document, Node, ParsingOptions};

/// Old services announce an external DTD, which is never fetched. One that declares entities
/// inside is left as it is, and the parser refuses it.
fn without_doctype(body: &str) -> std::borrow::Cow<'_, str> {
    if let Some(start) = body.find("<!DOCTYPE")
        && body[..start].len() < 1000
        && let Some(len) = body[start..].find('>')
        && !body[start..start + len].contains('[')
    {
        return format!("{}{}", &body[..start], &body[start + len + 1..]).into();
    }
    body.into()
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub unit: String,
    pub ucd: String,
    datatype: String,
    /// `None`: variable length.
    len: Option<usize>,
}

#[derive(Debug)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn column(&self, name: &str) -> Result<usize, Error> {
        self.columns.iter().position(|c| c.name == name).ok_or_else(|| bad(format!("missing column {name}")))
    }
}

fn bad(m: impl Into<String>) -> Error {
    Error::Contract(m.into())
}
/// What the source says about itself. A busy server is an outage, not a change of format.
fn refusal(text: String) -> Error {
    if text.is_empty() {
        return Error::Outage("the source reported an error without explaining it".into());
    }
    let t = text.to_lowercase();
    if ["overloaded", "timed out", "try again later", "not currently reachable", "temporarily", "interrupted"]
        .iter()
        .any(|x| t.contains(x))
    {
        return Error::Outage(text);
    }
    bad(text)
}
fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

/// A cut answer is an error.
pub fn read(body: &str, needs_status: bool) -> Result<Table, Error> {
    whole(read_even_cut(body, needs_status)?)
}

fn whole<T>((t, cut): (T, bool)) -> Result<T, Error> {
    if cut { Err(Error::Truncated("the source hit its row limit".into())) } else { Ok(t) }
}

/// Every table of an answer, with its name.
pub fn read_all(body: &str) -> Result<Vec<(String, Table)>, Error> {
    whole(tables(body, false)?)
}

/// Also tells whether the source cut the answer: what came is good, what is missing proves nothing.
pub fn read_even_cut(body: &str, needs_status: bool) -> Result<(Table, bool), Error> {
    read_for(body, needs_status, None)
}

/// VizieR identifies a requested catalogue with TABLE@name. A different
/// table can have exactly the requested columns and plausible positions.
pub(crate) fn read_for(body: &str, needs_status: bool, expected: Option<&str>) -> Result<(Table, bool), Error> {
    let (mut all, cut) = tables(body, needs_status)?;
    match (all.pop(), all.is_empty()) {
        (Some((name, t)), true) => {
            if let Some(id) = expected
                && id != name
            {
                return Err(bad(format!("expected VizieR table {id:?}, received {:?}", crate::model::clean(&name))));
            }
            Ok((t, cut))
        }
        (None, _) => Err(bad("no table")),
        _ => Err(bad("more than one table")),
    }
}

fn tables(body: &str, needs_status: bool) -> Result<(Vec<(String, Table)>, bool), Error> {
    if body.trim().is_empty() {
        return Err(bad("empty body"));
    }
    let body = without_doctype(body.trim_start());
    let doc = Document::parse_with_options(&body, ParsingOptions { allow_dtd: false, ..Default::default() })
        .map_err(|e| bad(format!("unreadable or cut XML: {e}")))?;
    if !is(&doc.root_element(), "VOTABLE") {
        return Err(bad("not a VOTable"));
    }
    let (mut ok, mut cut) = (false, false);
    for i in doc.descendants().filter(|n| is(n, "INFO") || is(n, "PARAM")) {
        let value = i.attribute("value").unwrap_or("");
        let text = || format!("{value} {}", i.text().unwrap_or("")).trim().to_string();
        match i.attribute("name").unwrap_or("").to_ascii_uppercase().as_str() {
            "QUERY_STATUS" => match value.to_ascii_uppercase().as_str() {
                "OK" => ok = true,
                "OVERFLOW" => (ok, cut) = (true, true),
                _ => return Err(refusal(text())),
            },
            "ERROR" => return Err(refusal(text())),
            _ => {}
        }
    }
    if needs_status && !ok {
        return Err(bad("missing QUERY_STATUS"));
    }
    let named = |n: Node| Ok((n.attribute("name").unwrap_or("").to_string(), one_table(&n)?));
    let all: Result<_, Error> = doc.descendants().filter(|n| is(n, "TABLE")).map(named).collect();
    Ok((all?, cut))
}

fn one_table(table: &Node) -> Result<Table, Error> {
    let columns: Vec<Column> = table.children().filter(|n| is(n, "FIELD")).map(|n| column(&n)).collect();
    if columns.is_empty() {
        return Err(bad("the table declares no columns"));
    }
    let mut rows = vec![];
    if let Some(data) = table.children().find(|n| is(n, "DATA")) {
        let body = data.children().find(Node::is_element).ok_or_else(|| bad("empty DATA"))?;
        rows = match body.tag_name().name() {
            "TABLEDATA" => tabledata(&body, columns.len())?,
            k @ ("BINARY" | "BINARY2") => {
                let s = body.children().find(|n| is(n, "STREAM")).ok_or_else(|| bad("missing STREAM"))?;
                if s.attribute("href").is_some() || s.attribute("encoding") != Some("base64") {
                    return Err(bad("unsupported stream encoding"));
                }
                binary(&base64(s.text().unwrap_or(""))?, &columns, k == "BINARY2")?
            }
            k => return Err(bad(format!("unsupported serialisation {k}"))),
        };
    }
    Ok(Table { columns, rows })
}

fn column(n: &Node) -> Column {
    let a = |k: &str| n.attribute(k).unwrap_or("").to_string();
    let size = a("arraysize");
    let len = if size.is_empty() {
        Some(1)
    } else {
        size.split('x').map(|p| p.parse::<usize>().ok()).try_fold(1usize, |x, y| x.checked_mul(y?))
    };
    Column { name: a("name"), unit: a("unit"), ucd: a("ucd").to_lowercase(), datatype: a("datatype"), len }
}

fn tabledata(n: &Node, width: usize) -> Result<Vec<Vec<String>>, Error> {
    let mut rows = vec![];
    for tr in n.children().filter(|n| is(n, "TR")) {
        let r: Vec<String> = tr
            .children()
            .filter(|n| is(n, "TD"))
            .map(|td| td.descendants().filter_map(|x| if x.is_text() { x.text() } else { None }).collect::<String>())
            .map(|s| s.trim().to_string())
            .collect();
        if r.len() != width {
            return Err(bad("row with a different number of cells"));
        }
        rows.push(r);
    }
    Ok(rows)
}

fn base64(s: &str) -> Result<Vec<u8>, Error> {
    let (mut out, mut acc, mut bits, mut n, mut pad) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0, 0usize, 0);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace()) {
        n += 1;
        if b == b'=' {
            pad += 1;
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(bad("invalid base64")),
        };
        if pad > 0 {
            return Err(bad("invalid base64"));
        }
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if n % 4 != 0 || pad > 2 { Err(bad("cut base64")) } else { Ok(out) }
}

struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if n > self.0.len() {
            return Err(bad("cut binary data"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| bad("cut binary data"))
    }
}

fn binary(data: &[u8], columns: &[Column], flags: bool) -> Result<Vec<Vec<String>>, Error> {
    let mut b = Bytes(data);
    let mut rows = vec![];
    while !b.0.is_empty() {
        let nulls = if flags { b.take(columns.len().div_ceil(8))? } else { &[] };
        let mut row = Vec::with_capacity(columns.len());
        for (i, c) in columns.iter().enumerate() {
            let n = match c.len {
                Some(n) => n,
                None => u32::from_be_bytes(b.array()?) as usize,
            };
            let v = cell(&mut b, &c.datatype, n)?;
            let null = nulls.get(i / 8).is_some_and(|x| x & (128 >> (i % 8)) != 0);
            row.push(if null { String::new() } else { v });
        }
        rows.push(row);
    }
    Ok(rows)
}

fn cell(b: &mut Bytes, datatype: &str, n: usize) -> Result<String, Error> {
    let text = |s: String| s.trim_end_matches('\0').trim().to_string();
    match datatype {
        "char" => return Ok(text(String::from_utf8_lossy(b.take(n)?).into_owned())),
        "unicodeChar" => {
            let raw = b.take(n.checked_mul(2).ok_or_else(|| bad("absurd length"))?)?;
            let u: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|x| u16::from_be_bytes(*x)).collect();
            return Ok(text(String::from_utf16_lossy(&u)));
        }
        "bit" => return b.take(n.div_ceil(8)).map(|_| String::new()),
        _ => {}
    }
    let mut v = vec![];
    for _ in 0..n {
        v.push(match datatype {
            "double" => real(f64::from_be_bytes(b.array()?)),
            "float" => {
                let x = f32::from_be_bytes(b.array()?);
                if x.is_nan() { String::new() } else { x.to_string() }
            }
            "long" => i64::from_be_bytes(b.array()?).to_string(),
            "int" => i32::from_be_bytes(b.array()?).to_string(),
            "short" => i16::from_be_bytes(b.array()?).to_string(),
            "unsignedByte" => b.take(1)?[0].to_string(),
            "boolean" => (b.take(1)?[0] as char).to_string(),
            "floatComplex" => b.take(8).map(|_| String::new())?,
            "doubleComplex" => b.take(16).map(|_| String::new())?,
            t => return Err(bad(format!("unknown data type {t:?}"))),
        });
    }
    Ok(v.join(" "))
}
fn real(x: f64) -> String {
    if x.is_nan() { String::new() } else { x.to_string() }
}
