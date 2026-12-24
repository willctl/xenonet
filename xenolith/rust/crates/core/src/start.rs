//! What a session is told as it starts (`context_start`): who it is, the rules in short, what there is
//! about its topic, what happened lately, and how to get at the rest.
//!
//! Every session pays for this text in every turn, and three in four never open a page. So a line is
//! here only if a session needs it before it knows what it will need: the rest is named, with the call
//! that opens it. On a folder of 187 pages the start was 7,800 tokens, most of it a list of names, with
//! the bodies of log entries about other projects.

use crate::curator::OUTSIDE_ENTRY;
use crate::inbox::{self, Note};
use crate::text::*;
use crate::wiki::{DEFAULT_PROTOCOL, Hit, OLD_PROTOCOLS, Page, Result, days_back, list_pages, normalize_app, one_page_line, read_log_day, read_protocol, search};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

/// A folder whose whole page list, summaries and all, fits in this many characters is just listed.
const WHOLE_LIST: usize = 1200;
/// How many of each there are at most, and how long one line may be.
const RELATED: i64 = 5;
const LATELY: usize = 6;
const LATELY_DAYS: i64 = 7;
const PENDING: usize = 6;
const PREFERENCES: usize = 3;
const AREAS: usize = 14;
const LINE: usize = 160;

fn clip(s: &str, n: usize) -> String {
    let s = one_line(s);
    if s.chars().count() <= n { s } else { format!("{}...", take_chars(&s, n - 3).trim_end()) }
}

/// The rules as every session gets them: PROTOCOL.md's "In short", with a pointer to the whole. A copy
/// without that section is one the person wrote or changed, and comes whole, as they meant it to; but an
/// earlier release's, which nobody edited, only waits for an install to bring it up to date.
pub fn rules(protocol: &str) -> String {
    let old = OLD_PROTOCOLS.contains(&hash_text(protocol, 16).as_str());
    let text = to_lf(if old { DEFAULT_PROTOCOL } else { protocol });
    let Some(at) = text.find("\n## In short\n") else { return text.trim().to_string() };
    let body = &text[at + "\n## In short\n".len()..];
    let end = body.find("\n## ").unwrap_or(body.len());
    format!("{}\n\nThe whole protocol, when you need more: context_read(\"PROTOCOL.md\").", body[..end].trim())
}

/// One search result as a line: what to open, what it is, and what it says. For a page that is its
/// summary, which the curator keeps true for the whole of it. The line that matched is a fragment, and
/// a session that sees one takes it for the answer: a vendor's limit, where the page has the lower one
/// that holds here. A log entry or a note has no summary, so there it is the line.
fn related(h: &Hit, pages: &[Page]) -> String {
    let old = if crate::search::is_history(h.kind, &h.heading) { " (how it used to be)" } else { "" };
    let page = pages.iter().find(|p| h.kind == "page" && p.rel == h.rel);
    let kept = |s: &&String| !["tags:", "pages:", "from:", "sources:"].iter().any(|k| s.trim_start_matches(&format!("[{}] ", h.heading)).starts_with(k));
    let line = || h.snippets.iter().find(kept).map(|s| s.strip_prefix(&format!("[{}] ", h.heading)).unwrap_or(s).trim_start_matches(['-', '*', '#', ' ']).to_string()).unwrap_or_default();
    let said = page.map(|p| crate::life::mark_passed(&p.summary)).filter(|s| !s.is_empty()).unwrap_or_else(line);
    format!("- {} · {}{old}{}", h.read_target(), h.label, if said.is_empty() { String::new() } else { format!(": {}", clip(&said, LINE)) })
}

/// What apps did lately, the newest first, a line each: when, which app, what, and the page to open for
/// it. The curator's own lines ("Page updated") say nothing that the entries don't.
fn lately(wiki_dir: &Path) -> Vec<String> {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:## |- )([0-9]{2}:[0-9]{2}) · ([^·]+?) · (.+)$").unwrap());
    static PAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\]|]+)").unwrap());
    let mut out: Vec<String> = vec![];
    for date in days_back(LATELY_DAYS) {
        let Some(text) = read_log_day(wiki_dir, &date) else { continue };
        let mut day: Vec<(String, Vec<String>)> = vec![];
        let mut own = false;
        for line in text.lines() {
            if let Some(c) = ENTRY.captures(line) {
                own = &c[2] != "curator";
                if own {
                    day.push((format!("- {} {} {}: {}", &date[5..], &c[1], &c[2], clip(&c[3], LINE)), vec![]));
                }
            } else if let Some(last) = day.last_mut().filter(|_| own) {
                if line.starts_with("pages: ") && last.1.is_empty() {
                    last.1 = PAGE.captures_iter(line).map(|c| c[1].to_string()).filter(|p| !last.0.contains(&format!("[[{p}]]"))).take(2).collect();
                } else if line.trim() == OUTSIDE_ENTRY {
                    last.0.push_str(" (from outside content)");
                }
            }
        }
        out.extend(day.into_iter().rev().map(|(l, pages)| if pages.is_empty() { l } else { format!("{l} ({})", pages.join(", ")) }));
        if out.len() >= LATELY {
            break;
        }
    }
    out.truncate(LATELY);
    out
}

/// What there is to look for: every page while that is short, else how many there are of what. Names
/// that begin alike are one subject ("atlas", "atlas-deploy", "atlas-costs"), as the curator splits
/// pages; a folder that doesn't name them so is counted by type.
fn what_there_is(pages: &[Page]) -> Vec<String> {
    let current: Vec<&Page> = pages.iter().filter(|p| p.ended.is_empty()).collect();
    let over = pages.len() - current.len();
    let mut out = vec![];
    let all: Vec<String> = current.iter().map(|p| one_page_line(p)).collect();
    if all.iter().map(|l| l.chars().count() + 1).sum::<usize>() <= WHOLE_LIST {
        out.extend(all);
    } else {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for p in &current {
            *by.entry(p.slug.split('-').next().unwrap_or(&p.slug)).or_default() += 1;
        }
        by.retain(|_, n| *n >= 3);
        if by.values().sum::<usize>() * 2 < current.len() {
            by.clear();
            for p in &current {
                *by.entry(p.kind.as_str()).or_default() += 1;
            }
        }
        let mut areas: Vec<(&str, usize)> = by.into_iter().collect();
        areas.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        areas.truncate(AREAS);
        let named: usize = areas.iter().map(|a| a.1).sum();
        let list = areas.iter().map(|(a, n)| format!("{a} {n}")).collect::<Vec<_>>().join(", ");
        out.push(format!("{list}{}.", if current.len() > named { format!(", others {}", current.len() - named) } else { String::new() }));
        out.push("context_search finds them by what they say. index.md has every one with its summary, and is long.".into());
    }
    if over > 0 {
        out.push(format!("(and {over} about things that are over; context_search finds them)"));
    }
    out
}

/// Notes the curator hasn't filed: what they are and how to read one. The ones it couldn't file first.
fn pending(notes: &[Note]) -> Vec<String> {
    let mut notes: Vec<&Note> = notes.iter().collect();
    notes.sort_by_key(|n| (n.status != "dead", std::cmp::Reverse(n.ms)));
    let mut out: Vec<String> = notes
        .iter()
        .take(PENDING)
        .map(|n| {
            let mut label = if n.status == "dead" { "NOT CURATED: failed, see the tray".to_string() } else { n.status.clone() };
            if n.source == "external" {
                label.push_str(", outside content");
            }
            format!("- {} {} {}: {} [{label}] (note:{})", n.date.get(5..).unwrap_or(&n.date), n.time, n.app, if n.title.is_empty() { "(untitled)".into() } else { clip(&n.title, LINE) }, n.id)
        })
        .collect();
    if notes.len() > PENDING {
        out.push(format!("- ...and {} more; context_search finds them", notes.len() - PENDING));
    }
    out
}

/// The heading over `preferences`, here and in the hook's text.
pub const WANTS: &str = "How the user wants things done";

/// The pages with the person's preferences, a line each: what holds for a session whatever it is about.
/// The hook has them too, since a session may take a small task on without calling context_start.
pub fn preferences(pages: &[Page]) -> Vec<String> {
    let mut prefs: Vec<&Page> = pages.iter().filter(|p| p.kind == "preference" && p.ended.is_empty()).collect();
    prefs.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.slug.cmp(&b.slug)));
    let more = prefs.len().saturating_sub(PREFERENCES);
    let mut lines: Vec<String> = prefs.iter().take(PREFERENCES).map(|p| format!("- {}: {}", p.slug, clip(if p.summary.is_empty() { &p.title } else { &p.summary }, LINE))).collect();
    if more > 0 {
        lines.push(format!("- ...and {more} more; context_search finds them"));
    }
    lines
}

/// The text of `context_start` for the space in `wiki_dir`. The protocol is read from `protocol_dir`;
/// `spaces` is the line about the spaces the caller can use, if there is anything to say.
pub fn session(wiki_dir: &Path, protocol_dir: &Path, app: &str, topic: &str, spaces: Option<&str>) -> Result<String> {
    let now = now();
    let pages = list_pages(wiki_dir)?;
    let notes = inbox::list_notes(wiki_dir).unwrap_or_default();
    let mut out = vec![format!("# Xenolith: session start\n\nNow: {} ({}). You are: {}.", local_iso(&now), now.format("%A"), normalize_app(app))];
    if let Some(s) = spaces {
        out[0].push_str(&format!("\n{s}"));
    }
    out.push(rules(&read_protocol(protocol_dir)));
    let mut section = |title: String, lines: Vec<String>| {
        if !lines.is_empty() {
            out.push(format!("## {title}\n\n{}", lines.join("\n")));
        }
    };
    section(WANTS.into(), preferences(&pages));
    let t = one_line(topic);
    if !t.is_empty() {
        let hits = search(wiki_dir, &t, "all", RELATED)?;
        let lines = if hits.is_empty() { vec!["(nothing related found)".into()] } else { hits.iter().map(|h| related(h, &pages)).collect() };
        section(format!("Related to \"{}\"", clip(&t, LINE)), lines);
    }
    section(format!("Pending notes ({}, sent by apps, not yet organized into pages)", notes.len()), pending(&notes));
    section(format!("Lately (last {LATELY_DAYS} days; a day in full: context_read(\"YYYY-MM-DD\"))"), lately(wiki_dir));
    section(format!("Pages ({})", pages.len()), if pages.is_empty() { vec!["(no pages yet)".into()] } else { what_there_is(&pages) });
    Ok(out.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> std::path::PathBuf {
        let w = std::env::temp_dir().join(format!("xenolith-start-{}", random_hex(6)));
        crate::wiki::ensure_wiki(&w).unwrap();
        w
    }

    fn page(w: &Path, slug: &str, front: &str, body: &str) {
        std::fs::write(w.join("pages").join(format!("{slug}.md")), format!("---\ntitle: {slug}\ntype: reference\nupdated: 2026-12-01T10:00:00+00:00\n{front}---\n\n# {slug}\n\n{body}\n")).unwrap();
    }

    #[test]
    fn a_big_folder_starts_a_session_on_a_few_lines() {
        let w = folder();
        for (area, n) in [("atlas", 60), ("harbor", 50), ("garden", 40), ("odd", 1)] {
            for i in 0..n {
                page(&w, &format!("{area}-{i:02}"), &format!("summary: \"{}\"\n", "what this page is about ".repeat(7)), &"A long line of facts about it. ".repeat(20));
            }
        }
        page(&w, "working-preferences", "type: preference\nsummary: \"Short answers; ask before deleting\"\n", "x");
        page(&w, "pelican", "ended: 2026-03-10\n", "x");
        let today = local_date(&now());
        let day = w.join("log").join(&today[..4]);
        std::fs::create_dir_all(&day).unwrap();
        let entries: String = (0..30).map(|i| format!("\n## 10:{i:02} · codex · Did thing {i}\n\ntags: a  \npages: [[atlas-01]], [[atlas-02]], [[atlas-03]]  \nsources: note:x\n\n{}\n\n- 10:{i:02} · curator · Page updated: Atlas [[atlas-01]]\n", "The whole story of it. ".repeat(40))).collect();
        std::fs::write(day.join(format!("{today}.md")), format!("# {today}\n{entries}")).unwrap();

        let text = session(&w, &w, "codex", "the harbor-07 deploy", None).unwrap();
        assert!(text.chars().count() < 5000, "{} characters:\n{text}", text.chars().count());
        assert!(text.contains("- harbor-07 · harbor-07 [reference]: what this page is about"), "its summary, not the line that matched: {text}");
        assert!(text.contains("- working-preferences: Short answers; ask before deleting"));
        assert!(text.contains("## Pages (153)\n\natlas 60, harbor 50, garden 40, others 2."), "{text}");
        assert!(text.contains("(and 1 about things that are over"));
        assert!(text.contains(&format!("- {} 10:29 codex: Did thing 29 (atlas-01, atlas-02)", &today[5..])));
        assert_eq!(text.matches("Did thing").count(), LATELY);
        assert!(!text.contains("The whole story") && !text.contains("curator: Page") && !text.contains("score"));
        let _ = std::fs::remove_dir_all(w);
    }

    #[test]
    fn a_small_folder_is_listed_and_an_empty_one_says_so() {
        let w = folder();
        let text = session(&w, &w, "codex", "", Some("Space: machine:local.")).unwrap();
        assert!(text.ends_with("## Pages (0)\n\n(no pages yet)") && text.contains("You are: codex.\nSpace: machine:local.\n"), "{text}");
        assert!(!text.contains("## Lately") && !text.contains("## Pending") && !text.contains("## Related"), "nothing about what isn't there: {text}");
        page(&w, "atlas", "summary: Audit app\n", "x");
        assert!(session(&w, &w, "codex", "", None).unwrap().ends_with("## Pages (1)\n\n- atlas [reference] atlas - Audit app"));
        // Names that share no beginning are counted by type.
        for i in 0..40 {
            page(&w, &format!("{}{i}", random_hex(4)), &format!("type: {}\nsummary: \"{}\"\n", if i < 30 { "topic" } else { "person" }, "s".repeat(90)), "x");
        }
        assert!(session(&w, &w, "codex", "", None).unwrap().contains("\n\ntopic 30, person 10, reference 1.\n"));
        let _ = std::fs::remove_dir_all(w);
    }

    #[test]
    fn the_rules_come_in_short_and_a_protocol_of_ones_own_comes_whole() {
        let short = rules(crate::wiki::DEFAULT_PROTOCOL);
        assert!(short.chars().count() < 1800, "{}", short.chars().count());
        let short = one_line(&short);
        for must in ["context_search", "context_log", "secrets", "external", "off the record", "context_read(\"PROTOCOL.md\")"] {
            assert!(short.contains(must), "{must}: {short}");
        }
        assert!(!short.contains("## In") && !short.contains("## 1."));
        // The one 2.3.0 shipped, as a folder that was never edited still has it.
        assert_eq!(rules(&crate::wiki::DEFAULT_PROTOCOL.replace("\n## In short\n", "\n## Changed\n")).lines().next(), Some("# Xenolith protocol"), "an edited one is the person's");
        assert_eq!(rules("# My rules\n\nAlways say hello.\n"), "# My rules\n\nAlways say hello.");
        assert!(rules("# Mine\r\n\r\n## In short\r\n\r\nBe brief.\r\n\r\n## More\r\n\r\nLong.\r\n").starts_with("Be brief.\n\nThe whole protocol"));
    }

    #[test]
    fn notes_not_yet_filed_are_named_and_the_failed_come_first() {
        let note = |id: &str, status: &str, source: &str, ms: i64| Note {
            id: id.into(),
            app: "codex".into(),
            title: format!("Note {id}"),
            body: "Its body.".into(),
            status: status.into(),
            source: source.into(),
            date: "2026-12-24".into(),
            time: "10:00".into(),
            ms,
            ..Default::default()
        };
        let mut notes = vec![note("a", "pending", "agent", 1), note("b", "pending", "external", 2), note("c", "dead", "agent", 0)];
        let lines = pending(&notes);
        assert_eq!(lines[0], "- 12-24 10:00 codex: Note c [NOT CURATED: failed, see the tray] (note:c)");
        assert_eq!(lines[1], "- 12-24 10:00 codex: Note b [pending, outside content] (note:b)", "then the newest, by name alone");
        notes.extend((0..10).map(|i| note(&format!("n{i}"), "pending", "agent", 3)));
        assert_eq!(pending(&notes).last().unwrap(), "- ...and 7 more; context_search finds them");
    }
}
