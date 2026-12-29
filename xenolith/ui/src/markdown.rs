//! The same renderer handles local pages, client notes and model answers.
//! Only the parser may produce markup. Never request an embedded resource.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use serde_json::Value;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Only local page links belong to this window. Never reinterpret another space
/// as local, or treat an address as an arbitrary route or filesystem path.
pub fn page_slug(uri: &str) -> Option<&str> {
    let path = uri.strip_prefix("xenolith://").or_else(|| uri.strip_prefix("xenolith::/")).or_else(|| uri.strip_prefix("xenolith:/"))?;
    let slug = path.strip_prefix("page/").or_else(|| path.strip_prefix("machine/local/pages/"))?;
    (slug.len() <= 120 && slug.as_bytes().first()?.is_ascii_alphanumeric() && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')).then_some(slug)
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_WIKILINKS | Options::ENABLE_TASKLISTS
}
pub fn render(text: &str, pages: &[Value]) -> String {
    let mut out = String::new();
    let mut links = Vec::new();
    let mut skip = false;
    let iter = Parser::new_ext(text, options()).filter_map(|event| {
        let chunk = match event {
            Event::Html(s) | Event::InlineHtml(s) => return Some(Event::Text(s)),
            Event::Start(Tag::Link { link_type, dest_url, title, .. }) | Event::Start(Tag::Image { link_type, dest_url, title, .. }) => {
                let url = dest_url.as_ref();
                let mut open = String::new();
                let mut label = None;
                if let pulldown_cmark::LinkType::WikiLink { has_pothole } = link_type {
                    if !url.is_empty() && url.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
                        let page = pages.iter().find(|p| p["slug"] == url);
                        let missing = if page.is_none() { " missing" } else { "" };
                        open = format!(r##"<a class="wikilink{missing}" href="#/page/{url}" data-slug="{url}">"##);
                        if !has_pothole {
                            label = page.and_then(|p| p["title"].as_str());
                        }
                    }
                } else if let Some(slug) = page_slug(url) {
                    open = format!(r##"<a class="wikilink" href="#/page/{slug}">"##);
                } else if url.starts_with("#/") {
                    open = format!("<a href=\"{}\">", esc(url));
                } else if ["https://", "http://", "mailto:"].iter().any(|p| url.to_ascii_lowercase().starts_with(p)) {
                    let t = if title.is_empty() { String::new() } else { format!(" title=\"{}\"", esc(&title)) };
                    open = format!("<a href=\"{}\"{t} target=\"_blank\" rel=\"noopener noreferrer\">", esc(url));
                }
                links.push((!open.is_empty(), skip));
                if let Some(s) = label {
                    open += &esc(s);
                    skip = true;
                }
                open
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                let (close, old) = links.pop().unwrap_or_default();
                skip = old;
                if close { "</a>".into() } else { String::new() }
            }
            _ if skip => return None,
            _ => return Some(event),
        };
        Some(Event::InlineHtml(chunk.into()))
    });
    html::push_html(&mut out, iter);
    out
}
pub fn plain(text: &str) -> String {
    let mut s = String::new();
    for e in Parser::new_ext(text, options()) {
        match e {
            Event::Text(t) | Event::Code(t) => s += &t,
            Event::End(TagEnd::Heading(_) | TagEnd::Paragraph) | Event::SoftBreak | Event::HardBreak => s.push(' '),
            _ => {}
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub fn snippet(text: &str, terms: &[Value], limit: usize) -> String {
    let s = plain(text);
    let matches = |w: &str| terms.iter().filter_map(Value::as_str).any(|t| w.eq_ignore_ascii_case(t));
    let pos = s.split(|c: char| !c.is_alphanumeric() && c != '_').find(|w| matches(w)).and_then(|w| s.find(w)).unwrap_or_default();
    let start = s[..pos].chars().count().saturating_sub(limit / 3);
    let part: String = s.chars().skip(start).take(limit).collect();
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for tok in part.split_inclusive(|c: char| !c.is_alphanumeric() && c != '_') {
        let w = tok.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_');
        if !w.is_empty() && matches(w) {
            out += &format!("<mark>{}</mark>{}", esc(w), esc(&tok[w.len()..]));
        } else {
            out += &esc(tok);
        }
    }
    if s.chars().count() > start + limit {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn links() {
        let h = render("[[atlas]], [[atlas|it]], [[other|missing]]", &[json!({"slug":"atlas","title":"Atlas <dev>"})]);
        assert!(h.contains("data-slug=\"atlas\">Atlas &lt;dev&gt;</a>"), "{h}");
        assert!(h.contains(">it</a>") && h.contains("wikilink missing") && h.contains("#/page/other"));
    }
    #[test]
    fn untrusted() {
        let h = render(
            "<script>alert(1)</script>\n\nHi <img src=x onerror=alert(1)> there\n\n[a](javascript:x) [b](https://example.com \"t\") ![pic](https://example.com/x.png) [c](#/status) [d](JaVaScRiPt:x) [e](file:///etc) [f](data:text/html,x) [g](vbscript:x)",
            &[],
        );
        assert!(!h.contains("<script") && !h.contains("<img") && h.contains("&lt;script&gt;") && h.contains("&lt;img"));
        assert_eq!(h.matches("href=").count(), 3, "{h}");
        assert!(h.contains("title=\"t\" target=\"_blank\" rel=\"noopener noreferrer\"") && h.contains(">pic</a>") && h.contains("href=\"#/status\""));
    }
    #[test]
    fn structures() {
        let h = render("| a | b |\n| - | - |\n| 1 | 2 |\n\n~~~\n<x>\n~~~\n\n- one\n- two", &[]);
        assert!(h.contains("<table>") && h.contains("<code>&lt;x&gt;\n</code>") && h.contains("<li>one</li>"));
    }
    #[test]
    fn highlights() {
        assert_eq!(esc("\"'&"), "&quot;&#39;&amp;");
        assert_eq!(plain("# T\n\nSee [[a-b|A B]] and [x](http://y)."), "T See A B and x.");
        assert_eq!(plain("> call context_start and _then_ context_log"), "call context_start and then context_log");
        let h = snippet(&format!("{}Tray tray {}", "word ".repeat(60), "tail ".repeat(30)), &[json!("tray")], 80);
        assert!(h.starts_with('…') && h.ends_with('…') && h.contains("<mark>Tray</mark> <mark>tray</mark>"));
        assert_eq!(snippet("short [[slug|text]] **bold**", &[], 80), "short text bold");
    }
}
