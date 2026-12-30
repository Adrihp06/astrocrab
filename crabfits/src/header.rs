use crate::error::{Error, Result, damaged};

const CARD: usize = 80;

/// The keywords of one part of the file. If a keyword is repeated, the first one counts.
#[derive(Debug, Clone, Default)]
pub struct Header {
    /// 80-character lines, all of them ASCII, without END.
    text: String,
}

/// One line of the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card<'a> {
    /// Keyword; for the HIERARCH convention, everything between that word and the `=`.
    pub key: &'a str,
    /// What follows, as written: value and comment, or free text.
    pub rest: &'a str,
    /// Whether it has a value (`=`), and is not a comment.
    pub valued: bool,
}

impl Header {
    /// From the bytes of the header, up to END. Characters that are not ASCII become `?`.
    pub(crate) fn new(bytes: &[u8]) -> Self {
        let text = bytes.iter().map(|b| if matches!(b, 32..=126) { *b as char } else { '?' }).collect();
        Self { text }
    }

    /// All the lines, in order.
    pub fn cards(&self) -> impl Iterator<Item = Card<'_>> {
        (0..self.text.len() / CARD).map(|i| self.card(i))
    }

    fn card(&self, i: usize) -> Card<'_> {
        let line = &self.text[i * CARD..(i + 1) * CARD];
        let key = line[..8].trim_end();
        if let Some(rest) = line[8..].strip_prefix("= ").or(line[8..].strip_prefix('=').filter(|_| key != "HIERARCH")) {
            return Card { key, rest, valued: !matches!(key, "" | "COMMENT" | "HISTORY") };
        }
        if key == "HIERARCH"
            && let Some((long, rest)) = line[8..].split_once('=')
        {
            return Card { key: long.trim(), rest, valued: true };
        }
        Card { key, rest: &line[8..], valued: false }
    }

    fn find(&self, key: &str) -> Option<usize> {
        // Most of the time is comparing eight letters; the slow way is only for HIERARCH.
        let lines = self.text.as_bytes().as_chunks::<CARD>().0;
        if key.len() <= 8 && !key.contains(' ') {
            let mut wanted = [b' '; 8];
            wanted[..key.len()].copy_from_slice(key.as_bytes());
            let plain = lines.iter().enumerate().find(|(i, l)| l[..8] == wanted && self.card(*i).valued);
            if let Some((i, _)) = plain {
                return Some(i);
            }
        }
        lines.iter().enumerate().find_map(|(i, l)| {
            let c = (l[..8] == *b"HIERARCH").then(|| self.card(i))?;
            (c.valued && c.key.eq_ignore_ascii_case(key)).then_some(i)
        })
    }

    /// Whether the keyword is there with a value.
    pub fn has(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    /// The value as text: strings without quotes and whole (`CONTINUE`), the rest as written.
    pub fn text(&self, key: &str) -> Option<String> {
        let mut i = self.find(key)?;
        let Some(mut value) = quoted(self.card(i).rest) else {
            return Some(bare(self.card(i).rest).to_string());
        };
        while value.ends_with('&') && (i + 1) * CARD < self.text.len() {
            let next = self.card(i + 1);
            let Some(more) = (next.key == "CONTINUE").then(|| quoted(next.rest)).flatten() else { break };
            value.pop();
            value += &more;
            i += 1;
        }
        value.truncate(value.trim_end().len());
        Some(value)
    }

    /// The value as a number. `None` if the keyword is not there or has no value.
    pub fn float(&self, key: &str) -> Result<Option<f64>> {
        let Some(i) = self.find(key) else { return Ok(None) };
        let written = bare(self.card(i).rest);
        // Old Fortran programs write exponents with a D, and some programs put quotes around numbers.
        let v = written.trim_matches(['\'', ' ']).replace(['D', 'd'], "E");
        match v.parse::<f64>() {
            _ if v.is_empty() => Ok(None),
            Ok(x) if x.is_finite() => Ok(Some(x)),
            _ => damaged(format!("{key} is not a number: {written}")),
        }
    }

    /// The value as a whole number.
    pub fn int(&self, key: &str) -> Result<Option<i64>> {
        let Some(i) = self.find(key) else { return Ok(None) };
        let v = bare(self.card(i).rest);
        if v.is_empty() {
            return Ok(None);
        }
        if let Ok(x) = v.parse() {
            return Ok(Some(x));
        }
        match self.float(key)? {
            Some(x) if x.fract() == 0.0 && x.abs() < 9e15 => Ok(Some(x as i64)),
            _ => damaged(format!("{key} is not a whole number: {v}")),
        }
    }

    /// Whether the value is `T`.
    pub fn is_true(&self, key: &str) -> bool {
        self.find(key).is_some_and(|i| bare(self.card(i).rest) == "T")
    }

    pub(crate) fn size(&self, key: &str) -> Result<Option<usize>> {
        let ok = |x| usize::try_from(x).map_err(|_| Error::Damaged(format!("{key} is negative")));
        self.int(key)?.map(ok).transpose()
    }

    pub(crate) fn need(&self, key: &str) -> Result<usize> {
        self.size(key)?.ok_or_else(|| Error::Damaged(format!("{key} is missing")))
    }

    /// The keywords of this header and, after them, those of another one that are not here.
    ///
    /// This explicitly combines two headers. For a FITS extension and its
    /// primary HDU use [Header::with_primary] to respect inheritance rules.
    pub fn with(&self, other: &Header) -> Header {
        self.add_missing(other, |_| true)
    }

    /// Inherit metadata from a primary HDU without mixing transforms.
    /// A locally defined matrix is complete in its own convention. Its
    /// missing off-diagonal entries default to zero, even when the primary
    /// image is rotated. An extension can still inherit a shared WCS.
    /// An explicit `INHERIT = F` in the extension disables all inheritance.
    /// Without that keyword the usual shared metadata is retained.
    pub fn with_primary(&self, primary: &Header) -> Header {
        if self.find("INHERIT").is_some_and(|i| bare(self.card(i).rest) == "F") {
            return self.clone();
        }
        fn linear(k: &str) -> bool {
            matches!(
                k,
                "PC001001"
                    | "PC001002"
                    | "PC002001"
                    | "PC002002"
                    | "PC1_1"
                    | "PC1_2"
                    | "PC2_1"
                    | "PC2_2"
                    | "CD1_1"
                    | "CD1_2"
                    | "CD2_1"
                    | "CD2_2"
                    | "CROTA1"
                    | "CROTA2"
            )
        }
        let transform = self.has("CDELT1") || self.has("CDELT2") || self.cards().any(|c| c.valued && linear(c.key));
        let distortion = transform || self.has("CTYPE1") || self.has("CTYPE2");
        self.add_missing(primary, |key| {
            !(transform && linear(key)
                || distortion && ["A_", "B_", "AP_", "BP_", "PV1_", "PV2_"].iter().any(|p| key.starts_with(p)))
        })
    }

    fn add_missing(&self, other: &Header, inherit: impl Fn(&str) -> bool) -> Header {
        let mut text = self.text.clone();
        let mut copied = false;
        for (i, c) in other.cards().enumerate() {
            // CONTINUE is normally unvalued. It travels with its string,
            // never with a shadowed or filtered keyword.
            copied = if c.key == "CONTINUE" {
                copied && quoted(other.card(i - 1).rest).is_some_and(|v| v.ends_with('&')) && quoted(c.rest).is_some()
            } else {
                c.valued && !c.key.starts_with("NAXIS") && inherit(c.key) && !self.has(c.key)
            };
            if copied {
                text += &other.text[i * CARD..(i + 1) * CARD];
            }
        }
        Header { text }
    }
}

fn quoted(rest: &str) -> Option<String> {
    let mut out = String::new();
    let mut c = rest.trim_start().strip_prefix('\'')?.chars().peekable();
    while let Some(x) = c.next() {
        if x == '\'' && c.next_if_eq(&'\'').is_none() {
            break;
        }
        out.push(x);
    }
    Some(out)
}

fn bare(rest: &str) -> &str {
    rest.split('/').next().unwrap_or("").trim()
}
