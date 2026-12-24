//! The lint (M4): the curator, when it has nothing to file, reviews one page at a time with the index
//! and the recent log, and proposes a cleanup in the same edit-plan form, as a held change of kind
//! "lint". With approvals automatic (the default) it is applied at once, with a notification and
//! Undo; with "Ask me first" it waits for the person in the window, because models are weak at
//! judging what has quietly gone stale.
//!
//! When: on the cleanup schedule (.curator/settings.json cleanupSchedule: daily at 03:00 by default,
//! any cron schedule, or off), each page only if it changed since its last review; and soon after a
//! page grows past the size cap. A scheduled time missed while the computer slept is caught up when
//! the curator is next idle. The first pass after install is the one-time tidy of pages written before
//! the current-state rules. config.json curator.lint "off" turns cleanups off on one computer.

use crate::cron::Cron;
use crate::curator::{self, Ctx, CuratorCfg, HeldOp, ShownPage, page_write, plan_schema, size_problems, to_json_indent, validate_plan};
use crate::reqlog::clip_str;
use crate::text::*;
use crate::wiki::{self, atomic_write, read_if_exists};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const LINT_INSTRUCTIONS: &str = r###"You maintain a personal wiki that one person's apps and agents (Claude, ChatGPT, Codex and others) read at the start of every conversation. A curator files new notes into it; your job is to tidy one page so it stays correct and easy to use. Return an edit plan as JSON. Code checks it, then applies it or shows it to the person first, depending on their setting; either way the person sees each change and can undo it. Propose only changes that keep every fact correct.

Look for, on the page below:
- contradictions within the page, or with the recent log;
- a page about something that is over: a project finished, cancelled or replaced, a system switched off. "mentions" has what other pages and the log say about it. When they establish it, set "ended" (the date) and "replaced_by" (the page that took its place), say so in the first sentence and the summary, and take open items that no longer need doing off their list, with a History line. That nobody has changed the page for a long time doesn't establish it;
- dates that have passed ("until 2026-11-15" when now is later): move the fact to History with its dates, and put what holds since in its place if the page or the mentions say; otherwise say that it isn't recorded. The summary too;
- stale items: "pending", "untested", "open" or "next" items that the recent log or the page itself shows are done;
- time-relative wording ("today", "tomorrow", "this week", "first run pending", "as of 15:58"): it refers to the page's last update ("updated" in the input), so state it with that date, or move it to History with that date. On a page unchanged for months, "currently" and "next week" are claims about then: date them ("testing X, as of 2026-04-14; the outcome isn't recorded"). Times of day are noise on a page: leave them out;
- facts that later log entries changed without the page saying so: change them in place and add a "## History" line (date, what changed, old value);
- verification steps, test counts, timings and status narration: they belong in the log (they are there already), so take them off the page;
- a summary that no longer matches the page;
- a page over the size cap (pageCap; its size is "chars"): move self-contained sections to new pages (creates in this plan) and leave a one-line summary with a [[link]] in their place;
- the findings that code reports in the input: broken [[links]] (fix the slug if the index has the page meant, otherwise drop the brackets);
- missing or thin aliases: the other words a person would search for this page with (broader and narrower terms, everyday words for technical ones and the reverse, abbreviations both ways, a place's country, a person's role, what a thing is for), up to 12, only words not already in the title, summary or tags. Search matches words, so a page without them is found only by its own words. Set aliases (the whole list) with a patch; the body can stay as it is.

Rules
- Keep every fact: move it (to History, a new page or nowhere if the log has it), never drop it silently. Never invent facts, dates or reasons; use only the page, the index and the log.
- Keep History lines as they are. Keep the page's structure unless it is the problem.
- Small, separate edits are better than a rewrite: prefer patch over replace.
- A page that is fine needs no change: return an empty pages list.

Output: JSON matching the schema.
- notes: [] (there are no notes). log: []. forget: []. superseded: what you found is no longer true and other pages may still say, as {old, new, what, also}: "old" is the shortest distinctive text they would use for it, "also" up to 12 words that a page would have which relies on it without naming it; otherwise [].
- pages: operations on this page (patch or replace, with its hash as base_hash) and creates for split-off pages. note_ids: []. reason: one line naming the finding the change fixes.
  - patch: edits [{find, replace}], each find copied exactly from the current body and occurring exactly once.
  - create: a new slug, title, type, summary, tags, and the full body in content.
- summary: one sentence on what you found, or "No changes needed.""###;

/// What the lint remembers: when the last scheduled pass finished, and each page's hash when it was last reviewed.
#[derive(Default)]
struct State {
    last_pass: Option<String>,
    pages: HashMap<String, String>,
    /// The day each page was last reviewed.
    seen: HashMap<String, String>,
    /// How many pages were picked for their age alone, and on which day.
    aged: (String, usize),
    pause_until: i64,
}

fn state_file(wiki_dir: &Path) -> PathBuf {
    wiki_dir.join(".curator").join("lint.json")
}

fn load(wiki_dir: &Path) -> State {
    let v: Value = read_if_exists(&state_file(wiki_dir)).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    State {
        last_pass: v["lastPass"].as_str().map(String::from),
        pages: v["pages"].as_object().map(|o| o.iter().filter_map(|(k, h)| h.as_str().map(|h| (k.clone(), h.to_string()))).collect()).unwrap_or_default(),
        seen: v["seen"].as_object().map(|o| o.iter().filter_map(|(k, d)| d.as_str().map(|d| (k.clone(), d.to_string()))).collect()).unwrap_or_default(),
        aged: (v["agedDay"].as_str().unwrap_or_default().to_string(), v["aged"].as_u64().unwrap_or(0) as usize),
        pause_until: v["pauseUntil"].as_i64().unwrap_or(0),
    }
}

fn save(wiki_dir: &Path, s: &State) {
    let pages: Map<String, Value> = s.pages.iter().map(|(k, h)| (k.clone(), json!(h))).collect();
    let seen: Map<String, Value> = s.seen.iter().map(|(k, d)| (k.clone(), json!(d))).collect();
    let v = json!({ "lastPass": s.last_pass, "pages": pages, "seen": seen, "agedDay": s.aged.0, "aged": s.aged.1, "pauseUntil": s.pause_until });
    let _ = std::fs::create_dir_all(wiki_dir.join(".curator"));
    let _ = atomic_write(&state_file(wiki_dir), &format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default()), None, None);
}

/// Pages with a change waiting for the person: the lint leaves them alone until it is decided.
fn pending_slugs(wiki_dir: &Path) -> HashSet<String> {
    crate::held::list(wiki_dir).iter().filter_map(|c| c["slug"].as_str().map(String::from)).collect()
}

/// A pass is due when a scheduled time has passed since the last pass finished, or none has run.
fn pass_due(st: &State, cron: &Cron) -> bool {
    st.last_pass.as_deref().and_then(parse_ms).is_none_or(|t| cron.prev(&chrono::Local::now()).is_some_and(|p| p.timestamp_millis() > t))
}

/// The next page to review now, if any: one that grew past the cap since its last review, else (when
/// a scheduled pass is due) one that changed since its last review. Marks a pass finished when nothing
/// is left to review in it.
pub fn next_due(wiki_dir: &Path, cfg: &CuratorCfg) -> Option<String> {
    if cfg.cleanups_off {
        return None;
    }
    let schedule = crate::settings::cleanup_schedule_and_problem(wiki_dir).0;
    let cron = schedule.cron()?;
    let mut st = load(wiki_dir);
    if st.pause_until > now_ms() {
        return None;
    }
    let waiting = pending_slugs(wiki_dir);
    let all = wiki::list_pages(wiki_dir).ok()?;
    let pages: Vec<(String, String, usize)> = all
        .iter()
        .filter(|p| !waiting.contains(&p.slug))
        .filter_map(|p| read_if_exists(&wiki_dir.join(&p.rel)).ok().flatten().map(|t| (p.slug.clone(), hash_text(&t, 16), p.body.encode_utf16().count())))
        .collect();
    let changed = |slug: &str, hash: &str| st.pages.get(slug).map(String::as_str) != Some(hash);
    if let Some((slug, ..)) = pages.iter().find(|(s, h, chars)| *chars > cfg.page_cap_chars && changed(s, h)) {
        return Some(slug.clone());
    }
    if !pass_due(&st, cron) {
        return None;
    }
    if let Some((slug, ..)) = pages.iter().find(|(s, h, _)| changed(s, h)) {
        return Some(slug.clone());
    }
    if let Some(slug) = aged(&mut st, &all, &waiting, &local_date(&now())) {
        save(wiki_dir, &st);
        return Some(slug);
    }
    st.last_pass = Some(local_iso(&now()));
    save(wiki_dir, &st);
    None
}

/// How long a page may go unreviewed, and how many a day are looked at only for their age.
const REVIEW_DAYS: i64 = 60;
const AGED_A_DAY: usize = 10;

/// A page to review though nothing changed on it: one with an end date that has passed since its last
/// review, else the one left alone the longest. A finished project is a page that stops changing, so
/// reviewing only what changes never finds it.
/// Both kinds count towards the day's ten, so an old folder is gone through over weeks, not at once.
fn aged(st: &mut State, all: &[wiki::Page], waiting: &HashSet<String>, today: &str) -> Option<String> {
    if st.aged.0 != today {
        st.aged = (today.to_string(), 0);
    }
    if st.aged.1 >= AGED_A_DAY {
        return None;
    }
    let slug = aged_page(st, all, waiting, today)?;
    st.aged.1 += 1;
    Some(slug)
}

fn aged_page(st: &State, all: &[wiki::Page], waiting: &HashSet<String>, today: &str) -> Option<String> {
    let days = |d: &str| parse_ms(&format!("{}T12:00:00", d.get(..10)?)).map(|t| (parse_ms(&format!("{today}T12:00:00")).unwrap_or(t) - t) / 86_400_000);
    let seen = |p: &wiki::Page| st.seen.get(&p.slug).map(String::as_str).unwrap_or_default().to_string();
    let open: Vec<&wiki::Page> = all.iter().filter(|p| p.ended.is_empty() && !waiting.contains(&p.slug) && seen(p) != today).collect();
    let passed = |p: &wiki::Page| crate::life::last_passed(&format!("{}\n{}", p.summary, crate::life::split_history(&p.body).0)).is_some_and(|d| d >= seen(p));
    if let Some(p) = open.iter().find(|p| passed(p)) {
        return Some(p.slug.clone());
    }
    let last = |p: &wiki::Page| std::cmp::max(seen(p), p.updated.get(..10).unwrap_or_default().to_string());
    open.into_iter().filter(|p| days(&last(p)).is_some_and(|d| d > REVIEW_DAYS)).min_by_key(|p| (last(p), p.slug.clone())).map(|p| p.slug.clone())
}

/// Log text without the entries filed from outside content: what a stranger's text claims is no
/// evidence that something of the person's is over.
pub fn without_outside(log: &str) -> String {
    let mut entries: Vec<Vec<&str>> = vec![vec![]];
    for line in log.split('\n') {
        if line.starts_with("## ") || line.starts_with("# ") {
            entries.push(vec![]);
        }
        entries.last_mut().unwrap().push(line);
    }
    entries.retain(|e| !e.iter().any(|l| l.trim() == crate::curator::OUTSIDE_ENTRY));
    entries.concat().join("\n")
}

/// What other pages and the log say about a page, the newest first: the evidence that what it is about
/// is over, or has changed, which the page itself can't have when nobody opened it.
pub fn mentions(wiki_dir: &Path, page: &ShownPage, all: &[wiki::Page]) -> Vec<String> {
    let named = |l: &str| {
        l.contains(&format!("[[{}", page.slug))
            || (page.title.chars().count() > 3 && l.to_lowercase().contains(&page.title.to_lowercase()))
            || l.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '-')).any(|w| w == page.slug)
    };
    let mut out: Vec<(String, String)> = vec![];
    for p in all.iter().filter(|p| p.slug != page.slug && !p.external) {
        out.extend(
            p.body
                .lines()
                .filter(|l| named(l))
                .map(|l| (p.updated.get(..10).unwrap_or_default().to_string(), format!("[{}, updated {}] {}", p.slug, p.updated.get(..10).unwrap_or_default(), clip_str(l.trim(), 300)))),
        );
    }
    for (date, _, file, len, mtime) in wiki::list_log_files(wiki_dir) {
        let Some(text) = crate::readcache::read(&file, len, mtime) else { continue };
        for (_, heading, _, body) in crate::search::log_sections(&without_outside(&to_lf(&text))) {
            if named(&heading) || body.lines().any(named) {
                out.push((date.clone(), format!("[log {date}] {heading}: {}", clip_str(&one_line(&body), 400))));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, l)| l).take(25).collect()
}

/// What code can check by itself: links to pages that do not exist, a page nothing links to, the cap.
pub fn findings(page: &ShownPage, all: &[wiki::Page], cap: usize) -> Vec<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\]|]+)(?:\|[^\]]*)?\]\]").unwrap());
    let known: HashSet<&str> = all.iter().map(|p| p.slug.as_str()).collect();
    let mut out = vec![];
    let mut broken: Vec<String> = LINK.captures_iter(&page.body).map(|c| c[1].trim().to_string()).filter(|s| !known.contains(s.as_str())).collect();
    broken.dedup();
    if !broken.is_empty() {
        out.push(format!("broken links (no such page): {}", broken.iter().map(|s| format!("[[{s}]]")).collect::<Vec<_>>().join(", ")));
    }
    let linked = all.iter().filter(|p| p.slug != page.slug).any(|p| p.body.contains(&format!("[[{}]]", page.slug)) || p.body.contains(&format!("[[{}|", page.slug)));
    if !linked && all.len() > 1 {
        out.push("no other page links here (an orphan); fine if it stands alone".into());
    }
    let chars = page.body.encode_utf16().count();
    if chars > cap {
        out.push(format!("the page is {chars} characters, over the cap of {cap}"));
    }
    out
}

pub fn build_prompt(ctx: &Ctx, page: &ShownPage, found: &[String], mentions: &[String], recent_log: &str, repair: Option<&[String]>) -> String {
    let input = json!({
        "now": ctx.now,
        "pageCap": ctx.page_cap,
        "findings": found,
        "index": ctx.index,
        "mentions": mentions,
        "recentLog": recent_log,
        "page": {
            "slug": page.slug, "hash": page.hash, "title": page.title, "type": page.kind, "summary": page.summary, "tags": page.tags, "aliases": page.aliases, "ended": page.ended,
            "updated": crate::frontmatter::parse(&page.text).0.str("updated"), "chars": page.body.encode_utf16().count(), "body": page.body,
        },
    });
    let mut text = format!("{LINT_INSTRUCTIONS}\n\n<input>\n{}\n</input>\n", to_json_indent(&input, 1));
    if let Some(problems) = repair {
        text.push_str("\nYour previous plan was rejected; nothing was shown to the person. Fix these problems and return the whole corrected plan:\n");
        text.push_str(&format!("{}\n", problems.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")));
    }
    text
}

/// The page as the lint sees it, and the context validation needs (no notes; only this page shown).
pub fn context(wiki_dir: &Path, slug: &str, cfg: &CuratorCfg) -> Option<(Ctx, ShownPage, Vec<wiki::Page>)> {
    let all = wiki::list_pages(wiki_dir).ok()?;
    let page = curator::read_page(wiki_dir, slug)?;
    let ctx = Ctx {
        now: local_iso(&now()),
        notes: vec![],
        index: all.iter().map(|p| json!({ "slug": p.slug, "title": p.title, "type": p.kind, "summary": p.summary })).collect(),
        pages: vec![page.clone()],
        known: all.iter().map(|p| p.slug.clone()).collect(),
        skipped: vec![],
        page_cap: cfg.page_cap_chars,
    };
    Some((ctx, page, all))
}

/// The specifics in a text: numbers, dates, versions, addresses, paths and `quoted` values. Times of
/// day are left out, since a cleanup is asked to drop them.
fn specifics(text: &str) -> HashSet<String> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]{2,200})`").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}~/$][\p{L}\p{N}._:/@~$%+#-]*").unwrap());
    static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,2}:[0-9]{2}(:[0-9]{2})?$").unwrap());
    let words = WORD.find_iter(text).map(|m| m.as_str().trim_end_matches(['.', ':', '-', '/']).to_lowercase()).filter(|w| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        let place = w.contains("://") || w.contains('@') || w.matches('/').count() > 1;
        (digits > 1 || place || (digits == 1 && w.chars().count() > 1)) && !TIME.is_match(w)
    });
    QUOTED.captures_iter(text).map(|c| c[1].trim().to_lowercase()).chain(words).collect()
}

/// What a cleanup would lose: the page's specifics that are in none of the pages it writes, nor in the
/// log. The instructions ask the model to keep every fact, and models that rewrite the same notes over
/// and over drop some without saying so; this is the part of it that code can see.
pub fn lost(wiki_dir: &Path, plan: &Value, page: &ShownPage) -> Vec<String> {
    let now = now();
    let ops: Vec<&Value> = plan["pages"].as_array().into_iter().flatten().collect();
    if !ops.iter().any(|op| op["slug"] == page.slug.as_str()) {
        return vec![];
    }
    let after: Vec<String> = ops
        .iter()
        .filter_map(|op| page_write(op, (op["slug"] == page.slug.as_str()).then_some(page.text.as_str()), "check", &now))
        .map(|w| crate::frontmatter::parse(&w.text).1.to_lowercase())
        .collect();
    let mut gone: Vec<String> = specifics(&page.body).into_iter().filter(|s| !after.iter().any(|t| t.contains(s.as_str()))).collect();
    if !gone.is_empty() {
        let log: Vec<String> = wiki::list_log_files(wiki_dir).into_iter().filter_map(|(_, _, f, len, mtime)| crate::readcache::read(&f, len, mtime)).map(|t| t.to_lowercase()).collect();
        gone.retain(|s| !log.iter().any(|t| t.contains(s.as_str())));
    }
    gone.sort();
    gone
}

/// The same for a plan that files notes, whose own log entries count: what to send back once.
pub fn lost_in_filing(wiki_dir: &Path, plan: &Value, ctx: &Ctx) -> Vec<String> {
    let log = plan["log"].as_array().into_iter().flatten().map(|e| format!("{} {}", e["title"].as_str().unwrap_or(""), e["body"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n").to_lowercase();
    let mut out = vec![];
    for p in &ctx.pages {
        let gone: Vec<String> = lost(wiki_dir, plan, p).into_iter().filter(|s| !log.contains(s.as_str())).take(20).collect();
        if !gone.is_empty() {
            out.push(format!("page {}: {} would be nowhere any more. When a fact changed, its old value goes in a History line; otherwise keep it", p.slug, gone.join(", ")));
        }
    }
    out
}

/// Records a page as reviewed, with nothing changed.
pub fn leave(wiki_dir: &Path, page: &ShownPage) {
    let _ = wiki::with_lock(wiki_dir, || {
        let mut st = load(wiki_dir);
        st.pages.insert(page.slug.clone(), page.hash.clone());
        st.seen.insert(page.slug.clone(), local_date(&now()));
        save(wiki_dir, &st);
        Ok(())
    });
}

/// Records a valid lint plan as held cleanups for the person (and the page as reviewed). Returns how
/// many changes were proposed.
pub fn propose(wiki_dir: &Path, plan: &Value, ctx: &Ctx, page: Option<&ShownPage>, batch: &str, kind: &str, why: &str) -> wiki::Result<usize> {
    let now = now();
    let mut held = vec![];
    for op in plan["pages"].as_array().into_iter().flatten() {
        let slug = op["slug"].as_str().unwrap_or("");
        let shown = ctx.pages.iter().find(|p| p.slug == slug);
        let cur = shown.map(|p| p.text.as_str());
        if op["action"].as_str() == Some("create") && ctx.known.contains(slug) {
            continue; // validated against this, but a page may have appeared since
        }
        // What a split moves out of a page with outside content is outside content still.
        let mut op = op.clone();
        if page.or(shown).is_some_and(|p| wiki::page_from_text(&p.slug, &p.text, 0).external) {
            op["external"] = json!(true);
        }
        let op = &op;
        let Some(w) = page_write(op, cur, batch, &now) else { continue };
        let reason = op["reason"].as_str().map(one_line).filter(|r| !r.is_empty()).unwrap_or_else(|| "a cleanup".into());
        held.push(HeldOp { write: w, reasons: vec![format!("{why}: {reason}")], op: op.clone(), notes: vec![], kind: kind.into() });
    }
    // Recording, applying (approvals automatic) and the review state change together, under the write lock.
    wiki::with_lock(wiki_dir, || {
        // A page that changed while the model was thinking is not written from its old text, which may
        // have in it what the person asked to forget. A cleanup is whole or nothing.
        let same = |h: &HeldOp| h.write.base_hash.is_none() || crate::curator::read_page(wiki_dir, &h.write.slug).map(|p| p.hash) == h.write.base_hash;
        if page.is_some_and(|p| crate::curator::read_page(wiki_dir, &p.slug).is_none_or(|c| c.hash != p.hash)) || (page.is_some() && !held.iter().all(same)) {
            held.clear();
        }
        held.retain(same);
        let mut st = load(wiki_dir);
        if let Some(page) = page {
            st.pages.insert(page.slug.clone(), page.hash.clone());
            st.seen.insert(page.slug.clone(), local_date(&now));
        }
        if held.is_empty() {
            save(wiki_dir, &st);
            return Ok(0);
        }
        crate::held::record(wiki_dir, batch, &local_iso(&now), &held)?;
        if crate::settings::approvals(wiki_dir) == crate::settings::Approvals::Auto {
            // What the cleanup wrote counts as reviewed, so it is not due again until something else changes it.
            for slug in crate::held::apply_auto_locked(wiki_dir, batch)? {
                // (One a ripple corrected counts if it had been reviewed as it was.)
                let reviewed = page.is_some() || ctx.pages.iter().any(|p| p.slug == slug && st.pages.get(&slug) == Some(&p.hash));
                if reviewed && let Some(text) = read_if_exists(&wiki_dir.join("pages").join(format!("{slug}.md")))? {
                    st.pages.insert(slug, hash_text(&text, 16));
                }
            }
            save(wiki_dir, &st);
            return Ok(held.len());
        }
        save(wiki_dir, &st);
        for h in held.iter().take(if page.is_some() { 1 } else { held.len() }) {
            let (title, slug) = page.map_or((&h.write.title, &h.write.slug), |p| (&p.title, &p.slug));
            wiki::append_to_log(
                wiki_dir,
                &now,
                &format!("- {} · curator · {} proposed for your OK: {} [[{slug}]]", local_hm(&now), if page.is_some() { "Cleanup" } else { "Change" }, one_line(title)),
                true,
            )?;
        }
        Ok(held.len())
    })
}

/// The cleanup schedule as /status and the window show it: the setting in words, when the next pass
/// starts (or that one is due, to run when the curator is idle), and when the last one finished.
pub fn schedule_status(wiki_dir: &Path, off_here: bool) -> Value {
    let (schedule, problem) = crate::settings::cleanup_schedule_and_problem(wiki_dir);
    let st = load(wiki_dir);
    let cron = schedule.cron().filter(|_| !off_here);
    let due = cron.is_some_and(|c| pass_due(&st, c));
    let next = cron.filter(|_| !due).and_then(|c| c.next(&chrono::Local::now())).map(|d| local_iso(&d));
    json!({
        "schedule": schedule.as_str(),
        "description": schedule.describe(),
        "due": due,
        "next": next,
        "lastPass": st.last_pass,
        "problem": problem,
        "offOnThisComputer": off_here,
    })
}

/// After a failed review: try again in an hour, not on every idle moment.
pub fn back_off(wiki_dir: &Path) {
    let mut st = load(wiki_dir);
    st.pause_until = now_ms() + 3_600_000;
    save(wiki_dir, &st);
}

/// Checks a lint plan: the curator's validation, plus "no notes, no log".
pub fn problems(plan: &Value, ctx: &Ctx, first_pass: bool) -> Vec<String> {
    let mut p = validate_plan(plan, ctx);
    if plan["log"].as_array().is_some_and(|l| !l.is_empty()) {
        p.push("log must be empty: the lint writes no log entries".into());
    }
    if first_pass {
        p.extend(size_problems(plan, ctx));
    }
    p
}

pub fn schema() -> Value {
    plan_schema()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_stranger_says_is_no_evidence_in_a_review() {
        let w = std::env::temp_dir().join(format!("xenolith-mentions-{}", random_hex(6)));
        wiki::ensure_wiki(&w).unwrap();
        let page = |slug: &str, front: &str, body: &str| std::fs::write(w.join("pages").join(format!("{slug}.md")), format!("---\ntitle: {slug}\n{front}---\n\n{body}\n")).unwrap();
        page("harbor", "", "Syncs stock.");
        page("ours", "", "[[harbor]] runs on db-02.");
        page("theirs", "external: true\n", "[[harbor]] was cancelled.");
        let entry = |title: &str, from: &str| format!("## 10:00 · codex · {title}\n\npages: [[harbor]]  \n{from}sources: note:x\n\nBody.\n");
        std::fs::create_dir_all(w.join("log/2026")).unwrap();
        let log = format!("# 2026-12-01\n\n{}\n{}", entry("Mail says harbor ended", &format!("{}  \n", crate::curator::OUTSIDE_ENTRY)), entry("Deployed harbor", ""));
        std::fs::write(w.join("log/2026/2026-12-01.md"), &log).unwrap();
        let said = mentions(&w, &crate::curator::read_page(&w, "harbor").unwrap(), &wiki::list_pages(&w).unwrap()).join("\n");
        assert!(said.contains("runs on db-02") && said.contains("Deployed harbor") && !said.contains("cancelled") && !said.contains("Mail says"), "{said}");
        let _ = std::fs::remove_dir_all(w);
    }

    #[test]
    fn a_page_nobody_changes_is_reviewed_for_its_age() {
        let page = |slug: &str, updated: &str, more: &str, body: &str| wiki::page_from_text(slug, &format!("---\ntitle: {slug}\nupdated: {updated}T10:00:00+00:00\n{more}---\n\n{body}"), 0);
        let all = vec![
            page("fresh", "2026-12-01", "", "x"),
            page("old", "2026-04-01", "", "x"),
            page("older", "2026-02-01", "", "x"),
            page("over", "2026-01-01", "ended: 2026-01-05\n", "Until 2026-01-02."),
            page("freeze", "2026-12-10", "", "No deploys until 2001-12-20.\n\n## History\n\n- x"),
            page("past", "2026-12-10", "", "Fine.\n\n## History\n\n- Until 2001-01-01: y."),
        ];
        let (mut st, none, today) = (State::default(), HashSet::new(), "2026-12-23");
        let mut order = vec![];
        while let Some(slug) = aged(&mut st, &all, &none, today) {
            st.seen.insert(slug.clone(), today.into());
            order.push(slug);
        }
        assert_eq!(order, ["freeze", "older", "old"], "a date that passed first, then the longest left alone; never what is over, fresh, or only past in History");
        st.seen.values_mut().for_each(|d| *d = "2026-12-22".into());
        assert_eq!(aged(&mut st, &all, &none, today), None, "looked at yesterday");
        assert_eq!(aged(&mut State::default(), &all, &["freeze", "older"].map(String::from).into(), today).as_deref(), Some("old"), "a page with a change waiting is left alone");
        let many: Vec<wiki::Page> = (0..30).map(|i| page(&format!("p{i:02}"), "2026-01-01", "", "x")).collect();
        let (mut st, mut n) = (State::default(), 0);
        while let Some(slug) = aged(&mut st, &many, &none, today) {
            st.seen.insert(slug, today.into());
            n += 1;
        }
        assert_eq!(n, AGED_A_DAY);
    }

    #[test]
    fn a_cleanup_that_drops_a_fact_is_seen() {
        let w = std::env::temp_dir().join(format!("xenolith-lint-lost-{}", random_hex(6)));
        wiki::ensure_wiki(&w).unwrap();
        let body =
            "# Kiln\n\n- Listens on port 9000 since 2026-10-02, at `http://kiln.example:9000`.\n- Fires at 1240 C; relay 3 is the fan. Checked at 15:58.\n- Config: ~/kiln/etc/controller.toml\n";
        std::fs::write(w.join("pages").join("kiln.md"), format!("---\ntitle: Kiln\ntype: project\n---\n\n{body}")).unwrap();
        std::fs::create_dir_all(w.join("log").join("2026")).unwrap();
        std::fs::write(w.join("log").join("2026").join("2026-10-05.md"), "# 2026-10-05\n\n## 10:00 · codex · Fired the kiln\n\nReached 1240 C.\n").unwrap();
        let page = curator::read_page(&w, "kiln").unwrap();
        let lost_by = |ops: Value| lost(&w, &json!({ "pages": ops }), &page);
        let replace = |content: &str| json!({ "slug": "kiln", "action": "replace", "title": "Kiln", "type": "project", "base_hash": page.hash, "content": content });
        assert!(lost_by(json!([])).is_empty());
        assert!(lost_by(json!([replace(&body.replace(" Checked at 15:58.", ""))])).is_empty(), "a time of day may go");
        assert!(lost_by(json!([replace(&body.replace("Fires at 1240 C; r", "R"))])).is_empty(), "the log has it");
        assert_eq!(lost_by(json!([replace("# Kiln\n\n- Listens at `http://kiln.example:9000`. Fires at 1240 C; relay 3 is the fan.\n")])), ["2026-10-02", "~/kiln/etc/controller.toml"]);
        let split =
            json!({ "slug": "kiln-setup", "action": "create", "title": "Kiln setup", "type": "reference", "content": "# Kiln setup\n\n- Since 2026-10-02. Config: ~/kiln/etc/controller.toml\n" });
        assert!(lost_by(json!([replace("# Kiln\n\n- Listens at `http://kiln.example:9000`. Fires at 1240 C; relay 3 is the fan. See [[kiln-setup]].\n"), split])).is_empty(), "moved to a new page");
        let _ = std::fs::remove_dir_all(w);
    }

    #[test]
    fn code_findings() {
        let page = |slug: &str, body: &str| wiki::page_from_text(slug, &format!("---\ntitle: {slug}\n---\n\n{body}"), 0);
        let all = vec![page("a", "# A\n\nSee [[b]] and [[gone]] and [[gone|x]]."), page("b", "# B\n\nnothing")];
        let shown = |slug: &str| curator::ShownPage {
            slug: slug.into(),
            hash: "h".into(),
            ended: String::new(),
            updated: String::new(),
            title: slug.into(),
            kind: "topic".into(),
            summary: String::new(),
            tags: vec![],
            aliases: vec![],
            body: all.iter().find(|p| p.slug == slug).unwrap().body.clone(),
            text: String::new(),
        };
        let a = findings(&shown("a"), &all, 10);
        assert!(a[0].contains("[[gone]]") && !a[0].contains("[[b]]"), "{a:?}");
        assert!(a.iter().any(|f| f.contains("orphan")), "nothing links to a");
        assert!(a.iter().any(|f| f.contains("over the cap of 10")));
        let b = findings(&shown("b"), &all, 1000);
        assert!(b.is_empty(), "b is linked from a: {b:?}");
    }
}
