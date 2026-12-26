//! The document: one HTML file with its style, script, logo, image and data inside it, and a content security policy that
//! lets it run only that script and keeps it from making any request, whatever the data says.
use crate::annotate::draw::base64;
use serde_json::Value;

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

/// JSON for a `<script type="application/json">`: nothing in it can close the element or be read as markup.
pub fn json_for_script(v: &Value) -> String {
    v.to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub fn render(title: &str, version: &str, data: &Value) -> String {
    let csp = format!(
        "default-src 'none'; img-src data:; style-src 'sha256-{}'; script-src 'sha256-{}'; base-uri 'none'; form-action 'none'",
        sha256_base64(STYLE),
        sha256_base64(SCRIPT)
    );
    let logo = format!("data:image/svg+xml;base64,{}", base64(LOGO.as_bytes()));
    fill(
        TEMPLATE,
        &[
            ("VERSION", escape(version)),
            ("CSP", csp),
            ("TITLE", escape(title)),
            ("LOGO", logo),
            ("STYLE", STYLE.to_string()),
            ("DATA", json_for_script(data)),
            ("SCRIPT", SCRIPT.to_string()),
        ],
    )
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

    #[test]
    fn what_is_put_in_is_never_taken_for_another_mark() {
        let out = fill("a {{X}} b {{Y}} c {{X}}", &[("X", "{{Y}}".into()), ("Y", "y".into())]);
        assert_eq!(out, "a {{Y}} b y c {{Y}}");
        assert_eq!(fill("{{NOPE}} stays", &[]), "{{NOPE}} stays");
    }

    #[test]
    fn text_cannot_close_an_element_or_start_one() {
        assert_eq!(escape("<b a=\"x\">&'"), "&lt;b a=&quot;x&quot;&gt;&amp;&#39;");
        let j = json_for_script(&json!({"n": "</script><!--<script>&\u{2028}"}));
        assert!(!j.contains('<') && !j.contains('>') && !j.contains('&') && !j.contains('\u{2028}'), "{j}");
        let back: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(back["n"], "</script><!--<script>&\u{2028}");
    }

    #[test]
    fn the_policy_names_the_hashes_of_the_style_and_the_script_and_nothing_remote() {
        let html = render("t", "0", &json!({}));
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
        let html = render("t", "0", &json!({}));
        let b64 = base64(std::fs::read("assets/logo.svg").unwrap().as_slice());
        assert!(html.contains(&format!("data:image/svg+xml;base64,{b64}")));
    }
}
