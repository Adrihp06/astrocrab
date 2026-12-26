//! Markdown for GitHub and for text editors.
use super::blocks::{Block, build};
use serde_json::Value;

/// Backslash before every character that can mean something: remote text stays text, and does not link itself.
pub fn esc(s: &str) -> String {
    // Text that could turn into an automatic link loses its dots, colons and slashes too.
    let linkable = s.contains("://") || s.contains("www.") || s.contains('@');
    let marks = if linkable { "\\`*_{}[]()#+-.!|<>~&:@\"'=^$%/" } else { "\\`*_[]#+!|<>~&" };
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if marks.contains(c) {
            o.push('\\');
        }
        o.push(if c.is_whitespace() { ' ' } else { c });
    }
    o
}

/// Numbers and fixed words of ours need no escaping, but anything may come from a header or a service, so all of it is.
pub fn render(doc: &Value) -> String {
    let mut o = String::new();
    for block in build(doc) {
        match block {
            Block::Heading(n, t) => o.push_str(&format!("{} {}\n\n", "#".repeat(n as usize), esc(&t))),
            Block::Para(t) => o.push_str(&format!("{}\n\n", esc(&t))),
            Block::Notice(t) => o.push_str(&format!("> **Note:** {}\n\n", esc(&t))),
            Block::Facts(f) => {
                for (k, v) in f {
                    o.push_str(&format!("- **{}:** {}\n", esc(&k), esc(&v)));
                }
                o.push('\n');
            }
            Block::Table(head, rows) => {
                o.push_str(&format!("| {} |\n", head.iter().map(|h| esc(h)).collect::<Vec<_>>().join(" | ")));
                o.push_str(&format!("|{}\n", " --- |".repeat(head.len())));
                for r in rows {
                    o.push_str(&format!("| {} |\n", r.iter().map(|c| esc(c)).collect::<Vec<_>>().join(" | ")));
                }
                o.push('\n');
            }
            Block::List(items) => {
                items.iter().for_each(|i| o.push_str(&format!("- {}\n", esc(i))));
                o.push('\n');
            }
            Block::Links(l) => {
                for (label, url) in
                    l.iter().filter(|(_, u)| u.starts_with("https://") && !u.contains([')', '(', ' ', '<', '>']))
                {
                    o.push_str(&format!("- [{}]({url})\n", esc(label)));
                }
                o.push('\n');
            }
            Block::Picture(name, alt) => {
                let safe: String = name
                    .bytes()
                    .map(|b| {
                        if b.is_ascii_alphanumeric() || b"-._".contains(&b) {
                            (b as char).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect();
                o.push_str(&format!("![{}]({safe})\n\n", esc(&alt)));
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stays_text() {
        let e = esc("[x](https://evil) <b>*a*</b> `c` | @user");
        assert_eq!(e, "\\[x\\]\\(https\\:\\/\\/evil\\) \\<b\\>\\*a\\*\\<\\/b\\> \\`c\\` \\| \\@user");
        // Plain words and numbers are left readable
        assert_eq!(esc("COSMOS 1622959 at 0.15\" (G)"), "COSMOS 1622959 at 0.15\" (G)");
    }
}
