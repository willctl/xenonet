//! How long a fact is good for (docs/stale-facts.md). Three things here need no model:
//!
//! - **A page can be over.** `ended: <date>` in its frontmatter, with `replaced_by`, says that what the
//!   page is about is finished, cancelled or replaced. It stays readable and searchable, and stays out
//!   of the way of current work: not in a session's page list, low in search, and labelled when read.
//! - **A date that has passed says so.** "until 2026-11-15" is marked "(passed)" wherever it is read
//!   after that day, whether or not anyone has tidied the page.
//! - **A replaced fact ripples.** When the curator files that db-02 replaced db-01, code finds every
//!   other page whose current text still says db-01, and the curator goes through them (ripples.json).
//!
//! History is never deleted by any of this: it moves out of the text that sessions work from.

use crate::curator::{ShownPage, curator_dir_file};
use crate::text::*;
use crate::wiki::{self, atomic_write, read_if_exists};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// A page nobody has changed for this long says when it last was.
const QUIET_DAYS: i64 = 60;

fn today() -> String {
    local_date(&now())
}

/// `text` with "(passed)" after each end date ("until 2026-11-15", "2026-10-06 to 2026-10-10") that
/// is before `today`.
fn mark_passed_on(text: &str, today: &str) -> String {
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:(?:until|till|through|expires?(?: on)?|ends?(?: on)?|valid to)\s+|[0-9]{4}-[0-9]{2}-[0-9]{2}\s*(?:to|through|until|–|—|-)\s*)([0-9]{4}-[0-9]{2}-[0-9]{2})\b( \(passed\))?",
        )
        .unwrap()
    });
    END.replace_all(text, |c: &regex::Captures| if c.get(2).is_none() && &c[1] < today { format!("{} (passed)", &c[0]) } else { c[0].to_string() }).into_owned()
}

pub fn mark_passed(text: &str) -> String {
    mark_passed_on(text, &today())
}

/// The latest end date in `text` that has passed.
pub fn last_passed(text: &str) -> Option<String> {
    static MARKED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9]{4}-[0-9]{2}-[0-9]{2}) \(passed\)").unwrap());
    MARKED.captures_iter(&mark_passed(text)).map(|c| c[1].to_string()).max()
}

/// Wording that was only true for a while when it was written.
fn of_the_moment(text: &str) -> bool {
    static NOW: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:currently|right now|at the moment|this (?:week|month)|next (?:week|month)|tomorrow|for now|temporar(?:y|ily)|in progress|ongoing)\b").unwrap());
    NOW.is_match(text)
}

fn days_since(date: &str) -> Option<i64> {
    let then = parse_ms(&format!("{}T12:00:00", date.get(..10)?))?;
    Some((now_ms() - then) / 86_400_000)
}

/// A page's body as (what it says now, its History section).
pub fn split_history(body: &str) -> (String, String) {
    let (mut now, mut then) = (vec![], vec![]);
    let (mut inside, mut fence) = (false, false);
    for line in body.split('\n') {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        if !fence && line.starts_with("## ") {
            inside = line.trim_start_matches('#').trim().eq_ignore_ascii_case("history");
        }
        if inside { then.push(line) } else { now.push(line) }
    }
    (now.join("\n"), then.join("\n"))
}

/// What a result list says after a page's type: that it is over, or how long it has been left alone.
pub fn label(p: &wiki::Page) -> String {
    if !p.ended.is_empty() {
        let by = if p.replaced_by.is_empty() { String::new() } else { format!(", replaced by {}", p.replaced_by.join(", ")) };
        return format!(", ended {}{by}", p.ended);
    }
    match days_since(&p.updated) {
        Some(d) if d > QUIET_DAYS => format!(", unchanged since {}", p.updated.get(..10).unwrap_or_default()),
        _ => String::new(),
    }
}

/// A whole page as a session reads it: what to know about its age first, dates that have passed marked,
/// and its History folded to a line that says how to open it.
pub fn for_reading(slug: &str, text: &str) -> String {
    let p = wiki::page_from_text(slug, text, 0);
    let head = text.len() - text.strip_suffix(p.body.as_str()).map_or(text.len(), str::len);
    let (front, body) = if head == p.body.len() { text.split_at(text.len() - head) } else { ("", text) };
    let (current, history) = split_history(body);
    let mut out = String::new();
    if !p.ended.is_empty() {
        let by = if p.replaced_by.is_empty() { String::new() } else { format!(" Replaced by {}.", p.replaced_by.iter().map(|s| format!("[[{s}]]")).collect::<Vec<_>>().join(", ")) };
        out.push_str(&format!("(Ended {}.{by} This page is history: nothing on it is current.)\n\n", p.ended));
    } else if let Some(d) = days_since(&p.updated).filter(|d| *d > QUIET_DAYS) {
        let loose = if of_the_moment(&current) { " Wording such as \"currently\" or \"this week\" is from then." } else { "" };
        out.push_str(&format!("(Unchanged since {}, {d} days ago. Check what may have changed before relying on it.{loose})\n\n", p.updated.get(..10).unwrap_or_default()));
    }
    out.push_str(front);
    out.push_str(mark_passed(&current).trim_end());
    let facts = history.lines().skip(1).filter(|l| !l.trim().is_empty()).count();
    if facts > 0 {
        out.push_str(&format!("\n\n## History\n\n({facts} line(s) on what used to be true, not shown: context_read(\"{slug}#history\"))"));
    }
    out.push('\n');
    out
}

// ---------------------------------------------------------------- ripples

/// Something that was true on many pages and no longer is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ripple {
    /// The text other pages use for it, and what holds in its place ("" when nothing does).
    pub old: String,
    pub new: String,
    /// The change in one sentence.
    pub what: String,
    pub at: String,
    /// The pages still to go through.
    pub pages: Vec<String>,
    #[serde(default)]
    pub tries: i64,
}

fn ripples_file(wiki_dir: &Path) -> std::path::PathBuf {
    curator_dir_file(wiki_dir, "ripples.json")
}

pub fn ripples(wiki_dir: &Path) -> Vec<Ripple> {
    let all: Vec<Ripple> = read_if_exists(&ripples_file(wiki_dir)).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    // The folder is not trusted: a planted file names pages that exist, or nothing.
    all.into_iter().filter(|r| usable(&r.old) && r.pages.iter().all(|p| wiki::SLUG_RE.is_match(p))).collect()
}

pub fn save_ripples(wiki_dir: &Path, all: &[Ripple]) -> wiki::Result<()> {
    let text = serde_json::to_string_pretty(all).unwrap_or_else(|_| "[]".into());
    atomic_write(&ripples_file(wiki_dir), &format!("{text}\n"), None, None)
}

/// Long enough to look for, and short enough to be a name rather than a sentence.
fn usable(old: &str) -> bool {
    let n = old.trim().chars().count();
    (2..=80).contains(&n) && !old.contains('\n')
}

/// Whether `text` says `term`, as a word of its own ("db-01" is not in "db-011").
fn says(text: &str, term: &str) -> bool {
    let (text, term) = (text.to_lowercase(), term.trim().to_lowercase());
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric());
    text.match_indices(&term).any(|(i, m)| {
        let edge = |inner: Option<char>, outer: Option<char>| !(word(inner) && word(outer));
        edge(term.chars().next(), text[..i].chars().next_back()) && edge(term.chars().next_back(), text[i + m.len()..].chars().next())
    })
}

/// The lines of a page's current text, and its summary, that say `term`.
pub fn lines_saying(p: &ShownPage, term: &str) -> Vec<String> {
    let (now, _) = split_history(&p.body);
    now.lines().chain([p.summary.as_str()]).filter(|l| says(l, term)).map(|l| l.trim().to_string()).collect()
}

/// Queues what a filed plan says was replaced, for every page that still says it. Content from outside
/// starts none (the caller sees to it).
pub fn queue(wiki_dir: &Path, plan: &Value) -> wiki::Result<usize> {
    let mut all = ripples(wiki_dir);
    let before = all.len();
    let pages: Vec<ShownPage> = wiki::list_pages(wiki_dir)?.iter().filter(|p| p.ended.is_empty()).filter_map(|p| crate::curator::read_page(wiki_dir, &p.slug)).collect();
    for r in plan["superseded"].as_array().into_iter().flatten() {
        let s = |k: &str| one_line(r[k].as_str().unwrap_or_default());
        let (old, new) = (s("old"), s("new"));
        if !usable(&old) || old.eq_ignore_ascii_case(&new) {
            continue;
        }
        // A line that already names the new value is about the change.
        let still = |p: &ShownPage| lines_saying(p, &old).iter().any(|l| new.is_empty() || !says(l, &new));
        let left: Vec<String> = pages.iter().filter(|p| still(p)).map(|p| p.slug.clone()).collect();
        if !left.is_empty() && !all.iter().any(|x| x.old == old && x.new == new) {
            all.push(Ripple { old, new, what: s("what"), at: today(), pages: left, tries: 0 });
        }
    }
    if all.len() > before {
        save_ripples(wiki_dir, &all)?;
    }
    Ok(all.len() - before)
}

pub const RIPPLE_INSTRUCTIONS: &str = r###"You keep a personal wiki correct: the shared long-term memory that one person's apps and agents work from. Something changed, and the page it was reported for is up to date. The pages below still say the old thing. Go through them and return an edit plan as JSON. Code applies it.

For each page, look at the lines listed under "says":
- If the line states as current what the change made untrue, correct it in place, so that a reader who sees only this page acts on what is true now. Correct the summary, tags and aliases too when they say it.
- If what should hold instead isn't known from the change, say that rather than guess: "(db-01 was retired 2026-12-20; the new host isn't recorded here)".
- If the line is about something else that only shares the name, or tells what happened at the time (a decision, an incident, a dated event), leave it as it is. When in doubt whether it is the same thing, leave it.
- Change nothing else on the page. No History line is needed: the change is recorded on its own page and in the log.

Return patches only: edits [{find, replace}], each find copied exactly from the page's body and occurring exactly once in it; base_hash is the page's hash; note_ids []; reason: one line. Leave out a page that needs nothing. notes: [], log: [], forget: [], superseded: []. summary: one sentence."###;

pub fn ripple_prompt(r: &Ripple, pages: &[ShownPage], now: &str, repair: Option<&[String]>) -> String {
    let shown: Vec<Value> = pages
        .iter()
        .map(|p| json!({ "slug": p.slug, "hash": p.hash, "title": p.title, "type": p.kind, "summary": p.summary, "tags": p.tags, "aliases": p.aliases, "says": lines_saying(p, &r.old), "body": p.body }))
        .collect();
    let input = json!({ "now": now, "change": { "what": r.what, "old": r.old, "new": r.new, "filed": r.at }, "pages": shown });
    let mut text = format!("{RIPPLE_INSTRUCTIONS}\n\n<input>\n{}\n</input>\n", crate::curator::to_json_indent(&input, 1));
    if let Some(problems) = repair {
        text.push_str("\nYour previous plan was rejected; nothing was changed. Fix these problems and return the whole corrected plan:\n");
        text.push_str(&format!("{}\n", problems.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_date_says_so_once_it_has_passed() {
        let m = |t: &str| mark_passed_on(t, "2026-12-23");
        assert_eq!(m("Until 2026-11-15, stay under 40."), "Until 2026-11-15 (passed), stay under 40.");
        assert_eq!(m("On leave 2026-10-06 to 2026-10-10."), "On leave 2026-10-06 to 2026-10-10 (passed).");
        assert_eq!(m(&m("Expires 2026-12-22")), "Expires 2026-12-22 (passed)", "marked once");
        for same in ["Until 2026-12-23.", "until 2027-01-05", "Moved 2026-09-14; done by 2026-09-30.", "Decided 2026-09-02: Postgres."] {
            assert_eq!(m(same), same);
        }
        assert_eq!(last_passed("a until 2001-02-03, b until 2002-02-03, c until 2999-01-01").as_deref(), Some("2002-02-03"));
    }

    #[test]
    fn a_page_is_read_without_its_history_and_with_its_age() {
        let old = "---\ntitle: Kiln\ntype: project\nupdated: 2020-01-02T10:00:00+00:00\n---\n\n# Kiln\n\nCurrently testing relays until 2020-02-01.\n\n## History\n\n- 2019-12-01: port 8123 to 9000.\n- 2019-12-05: relay 2 to 3.\n\n## Notes\n\nKeep.\n";
        let r = for_reading("kiln", old);
        assert!(r.starts_with("(Unchanged since 2020-01-02, "), "{r}");
        assert!(r.contains("\"currently\"") && r.contains("until 2020-02-01 (passed)") && r.contains("## Notes\n\nKeep."), "{r}");
        assert!(!r.contains("8123") && r.contains("2 line(s) on what used to be true, not shown: context_read(\"kiln#history\")"), "{r}");
        assert!(r.contains("title: Kiln"), "the frontmatter stays");
        let over = old.replace("type: project", "type: project\nended: 2020-03-01\nreplaced_by: [\"oven\"]");
        assert!(for_reading("kiln", &over).starts_with("(Ended 2020-03-01. Replaced by [[oven]]. This page is history: nothing on it is current.)"));
    }

    #[test]
    fn a_name_is_found_as_a_word_in_what_a_page_says_now() {
        for (t, yes) in [("on `db-01`.", true), ("DB-01:9187", true), ("db-011", false), ("olddb-01", false), ("ping db-01.office.lan", true)] {
            assert_eq!(says(t, "db-01"), yes, "{t}");
        }
        let w = std::env::temp_dir().join(format!("xenolith-ripple-{}", random_hex(6)));
        wiki::ensure_wiki(&w).unwrap();
        let page = |slug: &str, front: &str, body: &str| std::fs::write(w.join("pages").join(format!("{slug}.md")), format!("---\ntitle: {slug}\n{front}---\n\n# {slug}\n\n{body}\n")).unwrap();
        page("backups", "", "Dumps db-01 nightly.");
        page("harbor", "", "Runs on db-02, which replaced db-01.\n\n## History\n\n- db-01 to db-02.");
        page("past", "", "Fine.\n\n## History\n\n- Was on db-01.");
        page("gone", "ended: 2026-01-01\n", "Used db-01.");
        page("listed", "summary: \"Lives on db-01\"\n", "Nothing here.");
        let plan = json!({ "superseded": [{ "old": "db-01", "new": "db-02", "what": "db-02 replaced db-01" }, { "old": "x", "new": "", "what": "too short" }] });
        assert_eq!(queue(&w, &plan).unwrap(), 1);
        assert_eq!(ripples(&w)[0].pages, ["backups", "listed"], "not where the change is told, not history, not a page that is over");
        assert_eq!(queue(&w, &plan).unwrap(), 0, "queued once");
        let _ = std::fs::remove_dir_all(w);
    }
}
