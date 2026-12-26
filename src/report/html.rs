//! HTML: one file, no script, no external resource.
use super::blocks::{Block, build};
use serde_json::Value;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// File names that are safe in an attribute: the name of the picture is ours, but it comes from the command line.
fn file(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }
        })
        .collect()
}

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem;color:#1b1f23}\
h1{font-size:1.6rem}h2{margin-top:2rem;border-bottom:1px solid #d0d7de}table{border-collapse:collapse;width:100%;font-size:.9rem;display:block;overflow-x:auto}\
td,th{border:1px solid #d0d7de;padding:.25rem .5rem;text-align:left;vertical-align:top}th{background:#f6f8fa}\
dl{display:grid;grid-template-columns:max-content 1fr;gap:.2rem 1rem}dt{font-weight:600}dd{margin:0;overflow-wrap:anywhere}\
.notice{border-left:4px solid #bf8700;background:#fff8c5;padding:.5rem .75rem;margin:.75rem 0}img{max-width:100%;height:auto}";

pub fn render(doc: &Value) -> String {
    let mut o = String::new();
    o.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n");
    o.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:\">\n");
    o.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    o.push_str(&format!(
        "<title>Astrocrab {} report</title>\n<style>{STYLE}</style></head><body>\n",
        esc(doc["command"].as_str().unwrap_or("sky"))
    ));
    for block in build(doc) {
        match block {
            Block::Heading(n, t) => o.push_str(&format!("<h{n}>{}</h{n}>\n", esc(&t))),
            Block::Para(t) => o.push_str(&format!("<p>{}</p>\n", esc(&t))),
            Block::Notice(t) => o.push_str(&format!("<p class=\"notice\" role=\"note\">{}</p>\n", esc(&t))),
            Block::Facts(f) => {
                o.push_str("<dl>\n");
                for (k, v) in f {
                    o.push_str(&format!("<dt>{}</dt><dd>{}</dd>\n", esc(&k), esc(&v)));
                }
                o.push_str("</dl>\n");
            }
            Block::Table(head, rows) => {
                o.push_str("<table><thead><tr>");
                head.iter().for_each(|h| o.push_str(&format!("<th scope=\"col\">{}</th>", esc(h))));
                o.push_str("</tr></thead><tbody>\n");
                for r in rows {
                    o.push_str("<tr>");
                    r.iter().for_each(|c| o.push_str(&format!("<td>{}</td>", esc(c))));
                    o.push_str("</tr>\n");
                }
                o.push_str("</tbody></table>\n");
            }
            Block::List(items) => {
                o.push_str("<ul>\n");
                items.iter().for_each(|i| o.push_str(&format!("<li>{}</li>\n", esc(i))));
                o.push_str("</ul>\n");
            }
            Block::Links(l) => {
                o.push_str("<ul>\n");
                for (label, url) in l.iter().filter(|(_, u)| u.starts_with("https://")) {
                    o.push_str(&format!(
                        "<li><a href=\"{}\" rel=\"noopener noreferrer\">{}</a></li>\n",
                        esc(url),
                        esc(label)
                    ));
                }
                o.push_str("</ul>\n");
            }
            Block::Picture(name, alt) => {
                o.push_str(&format!("<p><img src=\"{}\" alt=\"{}\"></p>\n", file(&name), esc(&alt)))
            }
        }
    }
    o.push_str("</body></html>\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_open_a_tag() {
        assert_eq!(esc("<script>\"'&"), "&lt;script&gt;&quot;&#39;&amp;");
        assert_eq!(file("a b\"><x.png"), "a%20b%22%3E%3Cx.png");
    }
}
