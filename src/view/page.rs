//! The document: one HTML file with its style, script, logo, image and data inside it, and a content security policy that
//! lets it run only that script and keeps it from making any request, whatever the data says.
use crate::annotate::draw::base64;
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write};

const TEMPLATE: &str = include_str!("page.html");
const STYLE: &str = include_str!("page.css");
const SCRIPT: &str = include_str!("page.js");
const LOGO: &str = include_str!("../../assets/logo.svg");
/// The file begins with this, so that a later run knows the file is its own and may replace it.
pub const MARK: &str = "<!doctype html>\n<!-- astrocrab view";

fn sha256_base64(text: &str) -> String {
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
    base64(d.as_ref())
}

/// Text for an HTML element or an attribute.
pub fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c if c.is_control() => " ".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Escape markup in string fragments as they are written. A page may contain
/// tens of megabytes of image data. Keep the usual JSON escapes as well.
struct ScriptJson;

impl serde_json::ser::Formatter for ScriptJson {
    fn write_string_fragment<W: ?Sized + Write>(&mut self, writer: &mut W, s: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let escape = match c {
                '<' => b"\\u003c",
                '>' => b"\\u003e",
                '&' => b"\\u0026",
                '\u{2028}' => b"\\u2028",
                '\u{2029}' => b"\\u2029",
                _ => continue,
            };
            writer.write_all(&s.as_bytes()[start..i])?;
            writer.write_all(escape)?;
            start = i + c.len_utf8();
        }
        writer.write_all(&s.as_bytes()[start..])
    }
}

pub fn render(mut to: impl Write, title: &str, version: &str, data: &Value) -> io::Result<()> {
    let csp = format!(
        "default-src 'none'; img-src data:; style-src 'sha256-{}'; script-src 'sha256-{}'; base-uri 'none'; form-action 'none'",
        sha256_base64(STYLE),
        sha256_base64(SCRIPT)
    );
    let logo = format!("data:image/svg+xml;base64,{}", base64(LOGO.as_bytes()));
    let (before, after) = TEMPLATE.split_once("{{DATA}}").expect("the page has a data slot");
    let fields = [
        ("VERSION", escape(version)),
        ("CSP", csp),
        ("TITLE", escape(title)),
        ("LOGO", logo),
        ("STYLE", STYLE.to_string()),
        ("SCRIPT", SCRIPT.to_string()),
    ];
    to.write_all(fill(before, &fields).as_bytes())?;
    data.serialize(&mut serde_json::Serializer::with_formatter(&mut to, ScriptJson))?;
    to.write_all(fill(after, &fields).as_bytes())
}

/// The template with each `{{NAME}}` replaced in one pass: what is put in is never looked at again for more of them.
fn fill(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + values.iter().map(|v| v.1.len()).sum::<usize>());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").unwrap_or(0);
        match values.iter().find(|(k, _)| *k == &after[..end]) {
            Some((_, v)) => out.push_str(v),
            None => out.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page() -> String {
        let mut bytes = vec![];
        render(&mut bytes, "t", "0", &json!({})).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn what_is_put_in_is_never_taken_for_another_mark() {
        let out = fill("a {{X}} b {{Y}} c {{X}}", &[("X", "{{Y}}".into()), ("Y", "y".into())]);
        assert_eq!(out, "a {{Y}} b y c {{Y}}");
        assert_eq!(fill("{{NOPE}} stays", &[]), "{{NOPE}} stays");
    }

    #[test]
    fn text_cannot_close_an_element_or_start_one() {
        assert_eq!(escape("<b a=\"x\">&'"), "&lt;b a=&quot;x&quot;&gt;&amp;&#39;");
        let v = json!({"n": "</script><!--<script>&\u{2028}", "<key>": "Málaga\n\u{2029}Ω & \""});
        let mut bytes = vec![];
        v.serialize(&mut serde_json::Serializer::with_formatter(&mut bytes, ScriptJson)).unwrap();
        let j = String::from_utf8(bytes).unwrap();
        assert!(!j.contains('<') && !j.contains('>') && !j.contains('&') && !j.contains('\u{2028}'), "{j}");
        let back: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn the_policy_names_the_hashes_of_the_style_and_the_script_and_nothing_remote() {
        let html = page();
        assert!(html.contains(&format!("script-src 'sha256-{}'", sha256_base64(SCRIPT))));
        assert!(html.contains(&format!("style-src 'sha256-{}'", sha256_base64(STYLE))));
        assert!(html.contains("default-src 'none'"));
        assert!(html.starts_with(MARK));
        // The script and the style are in the page exactly as they were hashed
        assert!(
            html.contains(&format!("<script>{SCRIPT}</script>")) && html.contains(&format!("<style>{STYLE}</style>"))
        );
    }

    #[test]
    fn the_logo_is_the_one_of_the_repository() {
        let html = page();
        let b64 = base64(std::fs::read("assets/logo.svg").unwrap().as_slice());
        assert!(html.contains(&format!("data:image/svg+xml;base64,{b64}")));
    }
}
