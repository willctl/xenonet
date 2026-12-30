use crate::{
    icons::icon,
    markdown::{esc, render, snippet},
};
use serde_json::{Value as V, json};
use std::fmt::Write;

pub fn s(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
pub fn arr(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn e(v: &V) -> String {
    match v {
        V::Number(n) => n.to_string(),
        V::Bool(b) => b.to_string(),
        _ => esc(s(v)),
    }
}
fn date(v: &V) -> String {
    esc(&s(v).chars().take(16).collect::<String>().replace('T', " "))
}
fn btn(label: &str, action: &str, data: V) -> String {
    format!(r#"<button class="btn" data-action="{action}" data-value="{}">{}</button>"#, esc(&data.to_string()), esc(label))
}
fn back() -> String {
    format!(r#"<button class="ghost" data-action="back">{} Back</button>"#, icon("back"))
}
fn chip(p: &V) -> String {
    let kind = e(&p["type"]);
    format!(r#"<span class="chip type-{kind}">{kind}</span>"#)
}
fn url(kind: &str, id: &str) -> String {
    let route = match kind {
        "log" => "day",
        "note" => "note",
        _ => "page",
    };
    format!("#/{route}/{}", esc(id.trim_start_matches("note:").split('#').next().unwrap_or_default()))
}
pub const SIGNAL: &str = r#"<div class="signal" role="status" aria-label="Opening view"><span aria-hidden="true"></span></div>"#;

pub fn sign_in(duration: &str, secure: bool) -> String {
    let remember = if secure { r#"<label class="remember"><input type="checkbox" id="remember">Stay signed in on this browser</label>"# } else { "" };
    format!(
        r#"<section class="pair-box" aria-labelledby="pair-title">
      <header><span class="pair-emblem">{}</span><div><h2 id="pair-title">Connect this browser</h2>
      <p>Owner access for up to {}</p></div></header>
      <div class="pair-form">
        <div class="pair-label"><label for="pair-code">Browser code</label><span>{}Valid for 5 minutes</span></div>
        <div class="pair-entry">{}<input id="pair-code" type="password" autocomplete="off" spellcheck="false" maxlength="64" placeholder="Paste your one-time code" aria-describedby="code-help"></div>
        {remember}<button class="btn" data-action="connect">{}Connect</button>
      </div>
      <footer><h3>Need a code?</h3>
        <p id="code-help">Run this command on your Xenolith host.</p>
        <div class="pair-command">{}<code>xenolith pair</code>
        <button class="ghost" data-action="copy" data-value="&quot;xenolith pair&quot;" aria-label="Copy command">{}Copy</button></div>
        <details><summary>{}Use the desktop app</summary><p>Open Settings in the tray window. In Connect a browser, choose Create one-time code.</p></details>
      </footer>
    </section>"#,
        icon("access"),
        esc(duration),
        icon("timer"),
        icon("pair-key"),
        icon("link"),
        icon("console"),
        icon("copy"),
        icon("settings")
    )
}

pub fn chrome() -> String {
    format!(
        r##"<div class="app"><div class="chrome">
 <header class="top">
 <span id="mineral" class="mineral"><canvas id="stone" width="256" height="256" aria-hidden="true"></canvas><img src="icon.svg" alt=""></span>
 <button id="brand" class="brand" data-action="pages" title="Xenolith · Library"><span class="brand-text"><span class="name">Xenolith</span><span class="sub" id="sub">Shared memory</span></span></button>
 <button id="health" class="pill pill-wait" aria-label="Connection settings" data-action="status"><span class="dot"></span></button></header>
 <div class="search">{}<input id="search" type="search" autocomplete="off" maxlength="200" placeholder="Search pages, notes and history" aria-label="Search shared context"><kbd>/</kbd></div>
 <nav id="tabs" class="tabs" aria-label="Xenolith"></nav></div>
 <main id="view" class="view" tabindex="-1">{SIGNAL}</main><div id="notice" role="status"></div></div>"##,
        icon("search")
    )
}
pub fn tabs(route: &str, status: &V) -> String {
    let count = [&status["queue"]["pending"], &status["queue"]["dead"], &status["held"]].iter().filter_map(|n| n.as_u64()).sum::<u64>();
    let group = match route {
        "page" => "pages",
        "day" => "activity",
        "note" => "inbox",
        r => r,
    };
    let mut h = String::new();
    for (id, symbol, title) in
        [("pages", "pages", "Library"), ("ask", "spark", "Ask"), ("activity", "log", "History"), ("inbox", "inbox", "Inbox"), ("status", "settings", "Settings")]
    {
        let active = if group == id { "class=\"on\" aria-current=\"page\"" } else { "" };
        let badge = if id == "inbox" && count > 0 {
            format!("<span class=\"count\">{count}</span>")
        } else if id == "ask" && !arr(&status["ask"]["active"]).is_empty() {
            "<span class=\"busy-dot\"></span>".into()
        } else {
            String::new()
        };
        write!(h, r#"<button {active} data-action="{id}">{}{title}{badge}</button>"#, icon(symbol)).unwrap();
    }
    h
}
fn filters(options: &[(&str, String)], active: &str) -> String {
    let mut h = String::from("<div class=\"filters\">");
    for (id, label) in options {
        write!(h, r#"<button class="filter {}" data-action="filter" data-value="{}">{}</button>"#, if active == *id { "on" } else { "" }, esc(&json!(id).to_string()), esc(label))
            .unwrap();
    }
    h + "</div>"
}
// Topographic lines echo the cut faces of the crystal. The pattern is decorative.
fn heading(title: &str, caption: &str) -> String {
    let mut lines = String::new();
    for i in 0..17 {
        let y = 25 + 3 * i;
        let peak = 70 - i * 3;
        write!(lines, r#"<path d="M0 {y} Q52 {} 90 {y} T166 {peak} C215 {} 228 {} 320 {}"/>"#, y + 24, peak - 32, y + 12, y - 22).unwrap();
    }
    format!(
        r#"<header class="section-title"><div><h2>{title}</h2><p>{caption}</p></div><svg viewBox="0 0 320 96" aria-hidden="true" preserveAspectRatio="none">{lines}</svg></header>"#
    )
}
pub fn pages(list: &[V], filter: &str) -> String {
    if list.is_empty() {
        return "<h2>No pages yet</h2><p>Ask a connected agent to save a decision. You can search the note immediately. It appears here once the curator files it.</p>".into();
    }
    let mut counts = std::collections::BTreeMap::new();
    for p in list {
        *counts.entry(s(&p["type"])).or_insert(0) += 1;
    }
    let mut h = heading("Library", "Browse the pages your apps share.");
    h += r#"<div class="filters counted">"#;
    for (id, label, n) in std::iter::once(("all", "All", list.len())).chain(counts.into_iter().map(|(t, n)| (t, t, n))) {
        let current = filter == id;
        write!(
            h,
            r#"<button class="filter {}" data-action="filter" data-value="{}" aria-pressed="{current}"><span>{}</span> <b>{n}</b></button>"#,
            if current { "on" } else { "" },
            esc(&json!(id).to_string()),
            esc(label)
        )
        .unwrap();
    }
    h += r#"</div><div class="list library">"#;
    for p in list.iter().filter(|p| filter == "all" || p["type"] == filter) {
        write!(h,r##"<a class="card page-card" href="#/page/{}"><div class="card-head"><span class="card-title">{}</span>{}</div><p class="card-text">{}</p><div class="card-meta">{} · {} {} words</div></a>"##,e(&p["slug"]),e(&p["title"]),chip(p),e(&p["summary"]),date(&p["updated"]),e(&p["updatedBy"]),e(&p["words"])).unwrap();
    }
    h + "</div>"
}
pub fn detail(p: &V, list: &[V], note: bool) -> String {
    let mut h = format!("<div class=\"backbar\">{}<span class=\"grow\"></span>", back());
    h += "</div><div class=\"page-head\"><div class=\"page-kicker\">";
    if note {
        h += if p["filed"] == true { "Filed note" } else { "In inbox" };
        h += &format!(" · App · {} · Source · {}", e(&p["app"]), e(&p["source"]));
    } else {
        h += &chip(p);
    }
    for t in arr(&p["tags"]) {
        h += &format!("<span class=\"tag\">#{}</span>", e(t));
    }
    let title = e(&p["title"]);
    let address = format!("xenolith://page/{}", s(&p["slug"]));
    let title = if !note && crate::markdown::page_slug(&address).is_some() {
        format!(r#"<a class="page-address" href="{address}" title="Right-click to copy the Xenolith address">{title}</a>"#)
    } else {
        title
    };
    h += &format!("</div><h1>{title}</h1><p class=\"lede\">{}</p>", e(&p["summary"]));
    if note {
        h += &format!("Saved {}", date(&p["submitted"]));
        h += &render(s(&p["status"]), list);
    } else {
        h += &format!("<div class=\"page-meta\">Updated {} {} · {} words", date(&p["updated"]), e(&p["updatedBy"]), e(&p["words"]));
        let n = arr(&p["history"]).len();
        if n > 0 {
            h += &format!(" · {n} earlier versions");
        }
        h += "</div>";
    }
    let body = s(&p["body"]);
    let body = body.strip_prefix(&format!("# {}\n", s(&p["title"]))).unwrap_or(body);
    h += &format!("</div><article class=\"md\">{}</article>", render(body, list));
    for (key, name) in [("backlinks", "Linked from"), ("links", "Links to")] {
        if !arr(&p[key]).is_empty() {
            h += &format!("<h3 class=\"section-label\">{name}</h3><div class=\"link-chips\">");
            for l in arr(&p[key]) {
                h += &format!(r##"<a class="link-chip" href="#/page/{}">{}</a>"##, e(&l["slug"]), e(&l["title"]));
            }
            h += "</div>";
        }
    }
    h
}
pub fn question(q: &str) -> bool {
    q.ends_with('?')
        || q.split_whitespace().count() >= 6
        || matches!(
            q.split_whitespace().next().unwrap_or("").to_ascii_lowercase().as_str(),
            "who"
                | "what"
                | "when"
                | "where"
                | "why"
                | "how"
                | "which"
                | "whose"
                | "did"
                | "does"
                | "do"
                | "is"
                | "are"
                | "was"
                | "were"
                | "can"
                | "could"
                | "should"
                | "has"
                | "have"
                | "had"
                | "will"
                | "would"
                | "tell"
                | "explain"
                | "list"
                | "summarize"
                | "summarise"
                | "find"
        )
}
/// Show a bounded excerpt, with no links or interactive Markdown inside the preview.
pub fn preview(page: &V) -> String {
    let text = s(&page["body"]);
    let body = text.strip_prefix(&format!("# {}\n", s(&page["title"]))).unwrap_or(text);
    let mut lines = body.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut h = String::new();
    let mut left = 420;
    for line in lines.by_ref().take(7) {
        if left == 0 {
            break;
        }
        let tag = if line.starts_with('#') { "strong" } else { "p" };
        let mut chars = line.trim_start_matches('#').trim_start().chars();
        let part: String = chars.by_ref().take(left).collect();
        left -= part.chars().count();
        let end = if chars.next().is_some() { "…" } else { "" };
        write!(h, "<{tag}>{}{end}</{tag}>", esc(&part)).unwrap();
    }
    if h.is_empty() {
        return h;
    }
    format!(r#"<section class="excerpt"><h3 class="section-label">Page preview</h3>{h}</section>"#)
}
pub fn search(r: &V, q: &str, filter: &str) -> String {
    let mut h = filters(&[("all", "All".into()), ("pages", "Pages".into()), ("log", "History".into()), ("notes", "Notes".into())], filter);
    h += &format!(r#"<div class="list"><button class="card hit" data-action="ask-search">{} Ask Xenolith · {}</button>"#, icon("spark"), esc(q));
    for item in arr(&r["results"]) {
        let mut body = String::new();
        for line in arr(&item["snippets"]) {
            body += &snippet(s(line), arr(&r["terms"]), 220);
            body += " ";
        }
        h += &format!(
            r#"<a class="card hit" href="{}"><span class="tag">{}</span> <strong>{}</strong><p class="card-text">{body}</p></a>"#,
            url(s(&item["kind"]), s(&item["target"])),
            e(&item["kind"]),
            e(&item["label"])
        );
    }
    if arr(&r["results"]).is_empty() {
        h += "<p>No matches. Try a shorter search or ask Xenolith.</p>";
    }
    h + "</div>"
}
pub fn activity(data: &V, list: &[V], day: &str, filter: &str) -> String {
    let mut h = if day.is_empty() { history_heading(filter) } else { back() };
    let mut found = false;
    for d in arr(&data["days"]).iter().filter(|d| day.is_empty() || d["date"] == day) {
        let mut first = true;
        for entry in arr(&d["entries"]) {
            if filter != "all" && (filter == "pages") != (entry["compact"] == true) {
                continue;
            }
            if first {
                h += &format!("<h3 class=\"day-label\">{}</h3>", e(&d["date"]));
                first = false;
                found = true;
            }
            let title = s(&entry["title"]);
            h += &format!("<div class=\"card\"><div class=\"card-meta\">{} · {}</div><div class=\"md\">{}</div>", e(&entry["time"]), e(&entry["app"]), render(title, list));
            if !s(&entry["body"]).is_empty() {
                h += &format!("<details><summary>{}</summary><article class=\"md\">{}</article></details>", snippet(s(&entry["body"]), &[], 120), render(s(&entry["body"]), list));
            }
            for tag in arr(&entry["tags"]) {
                h += &format!(" <span class=\"tag\">#{}</span>", e(tag));
            }
            if entry["app"] == "curator"
                && !entry["batch"].is_null()
                && ["Page created:", "Page updated:", "Page rewritten:"].iter().any(|prefix| title.starts_with(prefix))
                && let Some((_, slug)) = title.strip_suffix("]]").and_then(|t| t.rsplit_once("[["))
            {
                h += &btn("Revert", "revert", json!({"slug":slug,"batch":entry["batch"],"action":"revert"}));
            }
            h += "</div>";
        }
    }
    if !found {
        h += "<p>No entries here yet. <a href=\"#/inbox\">Check the inbox</a> for notes waiting to be filed.</p>";
    }
    h
}

pub fn ask(a: &V, list: &[V], status: &V, id: &str) -> String {
    let mut h = String::new();
    let live = matches!(s(&a["status"]), "running" | "queued" | "stalled");
    if id.is_empty() {
        h += &heading("Ask Xenolith", "Get an answer with sources from your saved work.");
    } else {
        h += &format!(r##"<a class="ghost" href="#/ask">{} All questions</a>"##, icon("answers"));
        for turn in arr(&a["thread"]).iter().chain([a]) {
            h += &format!("<section class=\"turn\"><div class=\"question\"><h2>{}</h2></div><span class=\"chip\">{}</span>", e(&turn["question"]), e(&turn["status"]));
            if !arr(&turn["events"]).is_empty() {
                h += "<details class=\"trace\"><summary>How Xenolith searched</summary>";
                for ev in arr(&turn["events"]) {
                    if matches!(s(&ev["type"]), "thought" | "tool" | "step" | "call" | "result" | "tool_start" | "tool_end") || !ev["tool"].is_null() {
                        h += &format!("<p class=\"small\">{} {} {} {} {}</p>", e(&ev["tool"]), e(&ev["text"]), e(&ev["args"]["query"]), e(&ev["args"]["target"]), e(&ev["status"]));
                    }
                }
                h += "</details>";
            }
            let r = &turn["result"];
            if r["status"] == "done" {
                if r["found"] == false {
                    h += "<p>No answer in your notes</p>";
                }
                h += &format!("<div class=\"answer\"><article class=\"md\">{}</article></div>", render(s(&r["answer"]), list));
                if !arr(&r["sources"]).is_empty() {
                    h += "<h3 class=\"section-label\">Sources</h3>";
                }
                for (idx, src) in arr(&r["sources"]).iter().enumerate() {
                    let title = src["title"].as_str().unwrap_or(s(&src["target"]));
                    h += &format!(
                        r#"<a class="source" href="{}"><span class="source-n">{}</span><span class="source-body"><strong>{}</strong><span class="source-quote">{}</span></span></a>"#,
                        url(s(&src["kind"]), s(&src["target"])),
                        idx + 1,
                        esc(title),
                        e(&src["quote"])
                    );
                }
            } else if !r.is_null() {
                h += &format!("<p>{}</p>", e(&r["error"]));
                h += &btn("Ask again", "retry-ask", json!({"question":turn["question"],"parent":turn["parent"]}));
            }
            h += "</section>";
        }
    }
    if live {
        h += &btn("Stop", "cancel", json!({"id":id}));
        return h;
    }
    let blocker = if status["ask"]["running"] != true {
        "The curator needs to be running to answer questions."
    } else if status["ask"]["signedIn"] == false {
        status["ask"]["problem"].as_str().unwrap_or("Sign in to an agent to ask a question.")
    } else {
        ""
    };
    h += &format!(
        r#"<div class="composer"><textarea id="question" rows="2" aria-label="Question" placeholder="{}"></textarea><button class="btn primary" data-action="send" {}>Ask</button></div><p class="muted small">{}</p>"#,
        if id.is_empty() { "What did we decide last week?" } else { "Ask a follow-up…" },
        if blocker.is_empty() { "" } else { "disabled" },
        esc(blocker)
    );
    if !blocker.is_empty() {
        h += &btn("Open settings", "status", V::Null);
    }
    if id.is_empty() && blocker.is_empty() {
        h += &btn("What changed today?", "suggest", json!("What changed today?"));
        if let Some(p) = list.iter().find(|p| p["type"] == "project") {
            let q = format!("What is still open for {}?", s(&p["title"]));
            h += &btn(&q, "suggest", json!(q));
        }
    }
    if id.is_empty() && !arr(&a["asks"]).is_empty() {
        h += "<h3 class=\"section-label\">Recent questions</h3><div class=\"list\">";
        for q in arr(&a["asks"]) {
            h += &format!(
                r##"<a class="card" href="#/ask/{}"><strong>{}</strong><div class="card-meta">{} {}</div></a>"##,
                e(&q["id"]),
                e(&q["question"]),
                e(&q["status"]),
                date(&q["createdAt"])
            );
        }
        h += "</div>";
    }
    h
}
fn controls(owner: bool) -> &'static str {
    if owner { "" } else { "disabled" }
}
fn decision(item: &V, action: &str) -> V {
    json!({"batch":item["batch"],"index":item["index"],"action":action})
}
pub fn inbox(boxed: &V, held: &V, status: &V, owner: bool, list: &[V]) -> String {
    let mut h = String::from("<div class=\"list\">");
    h += &heading("Inbox", "Review changes and track notes waiting to be filed.");
    let pause = boxed["paused"] == true;
    let stopped = status["curator"]["running"] == false;
    let failed = arr(&boxed["notes"]).iter().any(|n| n["status"] == "dead") || status["queue"]["dead"].as_u64().unwrap_or(0) > 0;
    if pause || stopped || failed {
        let message = if pause {
            "Filing is paused."
        } else if stopped {
            "Filing stopped. The curator will pick up waiting notes when it restarts."
        } else {
            "Some notes could not be filed."
        };
        write!(h, r#"<div class="card filing"><strong class="grow">{message}</strong>"#).unwrap();
        if stopped || !owner {
            h += &btn("Open settings", "status", V::Null);
        }
        if pause && owner {
            h += &btn("Resume", "curator", json!({"paused":false}));
        }
        if failed && owner {
            h += &btn("Retry failed", "curator", json!({"retry":true}));
        }
        h += "</div>";
    }
    if !owner {
        h += "<p class=\"muted\">Open Xenolith from the tray to decide changes and edit settings.</p>";
    }
    let mut settings = String::from(r#"<details class="card filing-settings"><summary>Filing settings</summary>"#);
    if owner && !pause && !stopped {
        settings += &btn("Pause filing", "curator", json!({"paused":true}));
    }

    let cleanup = &status["cleanup"];
    settings += &format!("<fieldset class=\"card\" {}><strong>Change approval · {}</strong><p>{}</p>", controls(owner), e(&held["approvals"]), e(&held["approvalsProblem"]));
    for (id, name) in [("manual", "Ask me first"), ("auto", "Automatic")] {
        if held["approvals"] != id {
            settings += &btn(name, "settings", json!({"approvals":id}));
        }
    }
    settings += &format!(
        r#"</fieldset><fieldset class="card"><details id="schedule-editor"><summary>Cleanup · {}</summary><p>{} {}</p>
 <label>Frequency<select id="preset"><option value="custom">Custom schedule</option><option value="daily">Daily</option><option value="weekly">Weekly</option><option value="off">Off</option></select></label>
 <label>Time<input id="clock" type="time" value="03:00"></label><label>Day<select id="weekday">"#,
        e(&cleanup["description"]),
        e(&cleanup["problem"]),
        date(&cleanup["next"])
    );
    for (i, day) in ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"].iter().enumerate() {
        settings += &format!("<option value=\"{}\">{day}</option>", (i + 1) % 7);
    }
    settings += &format!(
        r#"</select></label><label>Custom cron<input id="cron" value="{}"></label><p id="preview"></p><button class="btn" data-action="preview">Preview</button><button class="btn" data-action="schedule">Save</button></details></fieldset>"#,
        e(&cleanup["schedule"])
    );
    settings += "</details>";
    if !s(&held["approvalsProblem"]).is_empty() || !s(&cleanup["problem"]).is_empty() {
        h += "<p class=\"bad\">Check filing settings for approval or cleanup issues.</p>";
    }
    h += &settings;
    let clean: Vec<_> = arr(&held["changes"]).iter().filter(|c| c["kind"] == "lint").map(|c| decision(c, "approve")).collect();
    if owner && clean.len() > 1 {
        h += &btn(&format!("Approve {} cleanups", clean.len()), "bulk", V::Array(clean));
    }
    for (kind, title) in [("forget", "Removal requests"), ("changes", "Review changes"), ("auto", "Applied automatically")] {
        if arr(&held[kind]).is_empty() {
            continue;
        }
        h += &format!("<h3 class=\"section-label\">{title}</h3>");
        for c in arr(&held[kind]) {
            h += "<div class=\"card held-card\">";
            if kind == "forget" {
                h += &format!("<strong>Forget “{}” · {} matches</strong>", e(&c["text"]), e(&c["matches"]));
                for file in arr(&c["files"]) {
                    h += &format!("<p>{} {}</p>", e(&file["rel"]), e(&file["sample"]));
                }
            } else {
                h += &format!(
                    r##"<div class="card-head"><a class="card-title" href="#/page/{}">{}</a><span class="chip">{}</span></div>"##,
                    e(&c["slug"]),
                    e(&c["title"]),
                    e(&c["action"])
                );
                for why in arr(&c["reasons"]) {
                    h += &format!("<p>{}</p>", e(why));
                }
                for n in arr(&c["notes"]) {
                    h += &format!(r##"<a class="tag" href="#/note/{}">{} · {}</a>"##, e(&n["id"]), e(&n["app"]), e(&n["source"]));
                }
                if c["stale"] == true {
                    h += "<p>The page changed since this proposal.</p>";
                }
                h += &format!("<p>{} {} {}</p><div class=\"diff\">", e(&c["reason"]), e(&c["autoFailed"]), e(&c["status"]));
                for v in arr(&c["header"]) {
                    h += &format!("<div class=\"diff-line d-add\">+ {}</div>", e(v));
                }
                for d in arr(&c["diff"]) {
                    h += &format!(
                        "<div class=\"diff-line d-{}\">{} {}</div>",
                        match s(&d[0]) {
                            "+" => "add",
                            "-" => "del",
                            _ => "ctx",
                        },
                        e(&d[0]),
                        e(&d[1])
                    );
                }
                h += "</div>";
            }
            if owner {
                if kind == "auto" {
                    if c["undoable"] == true {
                        h += &btn("Undo", "held", decision(c, "undo"));
                    }
                } else {
                    let endpoint = if kind == "forget" { "forget" } else { "held" };
                    h += &btn(if kind == "forget" { "Redact" } else { "Approve" }, endpoint, decision(c, "approve"));
                    h += &btn("Reject", endpoint, decision(c, "reject"));
                    if kind == "changes" {
                        h += &btn("Refile", "held", decision(c, "refile"));
                    }
                }
            }
            h += "</div>";
        }
    }
    h += "<h3 class=\"section-label\">Notes</h3>";
    if arr(&boxed["notes"]).is_empty() {
        h += "<p>No notes waiting.</p>";
    }
    for n in arr(&boxed["notes"]) {
        let state = match s(&n["status"]) {
            "pending" => "Waiting to file",
            "dead" => "Filing failed",
            "filed" => "Filed",
            other => other,
        };
        let retries = n["attempts"].as_u64().filter(|a| *a > 0).map(|a| format!("<span>Attempts {a}</span>")).unwrap_or_default();
        write!(h,r##"<article class="card note-card"><div class="card-head"><a class="card-title" href="#/note/{}">{}</a><span class="chip">{}</span></div><div class="md small-md clamp">{}</div><div class="card-meta"><span>Saved by {}<span class="app-kind"> (app)</span></span><span>Saved {}</span>{retries}</div><p class="bad">{}</p></article>"##,e(&n["id"]),e(&n["title"]),esc(state),render(s(&n["body"]),list),e(&n["app"]),date(&n["submitted"]),e(&n["lastError"])).unwrap();
    }
    h + "</div>"
}

fn human_label(key: &str) -> String {
    let mut out = String::new();
    for (idx, c) in key.chars().enumerate() {
        if idx == 0 {
            out.push(c.to_ascii_uppercase());
        } else {
            if c.is_ascii_uppercase() {
                out.push(' ');
            }
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}
pub fn status(v: &V, m: &V, owner: bool) -> String {
    if v.is_null() {
        return "<h2>Service offline</h2><p>Restart the service from the tray. Xenolith will reconnect automatically.</p>".into();
    }
    let mut h = String::from("<div class=\"list\">");
    h += &heading("Settings", "Manage sign-in, models and how Xenolith runs.");
    for a in arr(&v["attention"]) {
        h += &format!(
            "<div class=\"card remedy\"><strong>{}</strong>",
            if a["id"] == "curator-stopped" && !s(&a["command"]).is_empty() { "The curator is stopped. New notes stay in the inbox.".into() } else { e(&a["text"]) }
        );
        if a["id"] == "curator-stopped" {
            let count = v["queue"]["pending"].as_u64().unwrap_or(0);
            let waiting = match count {
                0 => String::new(),
                1 => "1 note is waiting. ".into(),
                n => format!("{n} notes are waiting. "),
            };
            write!(h, "<p>{waiting}Filing resumes when the curator restarts. Check the inbox to confirm.</p>").unwrap();
        }
        if !s(&a["command"]).is_empty() {
            h += &format!("<p>Run on the computer hosting Xenolith</p><code>{}</code>", e(&a["command"]));
        }
        for fix in arr(&a["fixes"]) {
            let label = if fix["do"] == "copy" && fix["text"] == a["command"] && !s(&a["command"]).is_empty() { "Copy command" } else { s(&fix["label"]) };
            h += &btn(label, "fix", fix.clone());
        }
        h += "</div>";
    }
    h += r#"<section id="models"><div class="model-heading"><h3>Models and sign-in</h3>"#;
    h += &format!(r#"<button class="btn recheck" data-action="agents">{}Check sign-in</button></div><div class="accounts">"#, icon("retry"));
    for a in arr(&m["agents"]) {
        let trouble = s(&a["trouble"]);
        let (kind, label) = if a["ready"] == true {
            ("ready", "Signed in")
        } else if trouble == "off" {
            ("off", "Disabled")
        } else {
            ("issue", "Unavailable")
        };
        write!(h, r#"<div class="account {kind}">{}<strong>{}</strong><span class="state">{label}</span>"#, icon("account"), e(&a["account"])).unwrap();
        if kind == "issue" && !trouble.is_empty() {
            write!(h, "<small>{}</small>", esc(trouble)).unwrap();
        }
        h += "</div>";
    }
    if arr(&m["agents"]).is_empty() {
        h += "<p class=\"muted\">No sign-in details available.</p>";
    }
    h += "</div><datalist id=\"model-list\">";
    for model in arr(&m["available"]["models"]) {
        write!(h, "<option value=\"{}\">{}</option>", e(&model["slug"]), e(&model["name"])).unwrap();
    }
    h += "</datalist><div class=\"roles\">";
    for (role, symbol, label, description) in
        [("curator", "filing", "Filing notes", "Turns saved notes into pages."), ("ask", "answers", "Answering questions", "Finds answers in your memory.")]
    {
        let r = &m[role];
        let placeholder = if s(&r["model"]).is_empty() { "Use default".into() } else { format!("Default · {}", e(&r["model"])) };
        write!(h,r#"<section class="role {symbol}" id="role-{role}" aria-labelledby="label-{role}"><header><span class="glyph">{}</span><div><h4 id="label-{role}">{label}</h4><p>{description}</p></div></header>
        <label>Model<input id="model-{role}" list="model-list" value="{}" placeholder="{placeholder}" autocomplete="off" spellcheck="false"></label>
        <label>Reasoning effort<select id="effort-{role}"><option value="">Default</option>"#,icon(symbol),e(&r["choice"]["model"])).unwrap();
        for (level, name) in [("low", "Low"), ("medium", "Medium"), ("high", "High"), ("xhigh", "Extra high")] {
            let selected = if r["choice"]["reasoningEffort"] == level { "selected" } else { "" };
            write!(h, r#"<option value="{level}" {selected}>{name}</option>"#).unwrap();
        }
        write!(h,r#"</select></label><footer><span id="feedback-{role}" role="status"></span><button class="btn save-model" aria-label="Save model for {label}" data-action="model" data-value="{}" disabled>{}Save model</button></footer></section>"#,esc(&json!(role).to_string()),icon("check")).unwrap();
    }
    h += "</div></section>";
    h += &format!(
        "<section class=\"card runtime\"><div class=\"card-head\"><strong class=\"grow\">Xenolith · v{}</strong></div><p>{} requests in the last 15 minutes</p>",
        e(&v["version"]),
        e(&v["requests"]["last15m"])
    );
    h += r##"<p><a href="#/inbox">Manage filing, approvals and cleanup in the inbox</a></p><details><summary>Connection details</summary><p class="muted">These paths belong to the host. Remote apps need their own authenticated connection.</p>"##;
    for (label, k) in [("Local MCP URL", "mcpUrl"), ("Memory folder", "wikiDir")] {
        h += &format!(
            r#"<div class="row location"><span class="k">{label}</span><button class="btn" data-action="copy" data-value="{}" title="{}" aria-label="Copy {label}"><span>{}</span>{}</button></div>"#,
            esc(&v[k].to_string()),
            e(&v[k]),
            e(&v[k]),
            icon("copy")
        );
    }
    h += "</details></section>";
    h += r#"<details class="card diagnostics"><summary>Diagnostics</summary>"#;
    for (name, key) in [("Note filing", "curator"), ("Questions", "ask"), ("Waiting notes", "queue"), ("Last save", "lastWrite"), ("Write lock", "lock")] {
        let Some(o) = v[key].as_object() else { continue };
        h += &format!("<section class=\"card\"><strong>{name}</strong>");
        for (k, x) in o.iter().filter(|(_, v)| !v.is_null() && !v.is_array() && !v.is_object()) {
            h += &format!(
                "<div class=\"row\"><span class=\"k\">{}</span><span class=\"v\">{}</span></div>",
                esc(&human_label(k)),
                if x == true {
                    "Yes".into()
                } else if x == false {
                    "No".into()
                } else {
                    e(x)
                }
            );
        }
        if let Some(last) = o.get("lastRun").filter(|v| v.is_object()) {
            h += &format!("<p>Last run · {} · {} notes · {}</p>", date(&last["at"]), e(&last["notes"]), e(&last["result"]));
        }
        h += "</section>";
    }
    h += "</details>";
    h += &format!(
        r#"<details class="card privacy"><summary>Remove sensitive text</summary><fieldset {}><strong>Remove sensitive text</strong><p>Review matches before permanently removing text from memory.</p><input aria-label="Exact text to forget" id="forget" placeholder="Exact text to forget" autocomplete="off"><label><input id="case" type="checkbox"> Ignore case</label><button class="btn" data-action="find">Review matches</button><div id="matches"></div></fieldset></details>"#,
        controls(owner)
    );
    if !owner {
        h += "<p class=\"muted\">Open the window from the tray for owner controls.</p>";
    }
    h + "</div>"
}

fn history_heading(filter: &str) -> String {
    heading("History", "See what changed, pick up a session or review how notes are filed.")
        + &filters(
            &[("all", "All changes".into()), ("notes", "Notes".into()), ("pages", "Page changes".into()), ("sessions", "Sessions".into()), ("review", "Curator review".into())],
            filter,
        )
}
pub fn workers(data: &V) -> String {
    let mut html = String::from(
        r#"<details class="card pair-card"><summary>Connect a subagent</summary><p>Give a worker 24 hours of read-only access to one project. It can search and read that project’s pages, notes and history. Send findings back to the parent session to save once.</p>"#,
    );
    if arr(&data["projects"]).is_empty() {
        html += "<p>Create a project space first with <code>xenolith spaces add project:atlas</code>. Choose its name and add only material the worker needs.</p>";
    } else {
        html += r#"<label for="worker-project">Project space</label><select id="worker-project">"#;
        for p in arr(&data["projects"]) {
            write!(html, "<option>{}</option>", e(p)).unwrap()
        }
        html += r#"</select><p>Use a separate worker profile with <code>xenolith remote connect</code> and the trusted MCP URL. Keep the parent’s credentials and files outside the worker environment.</p><button class="btn" data-action="link-worker">Create worker code</button><output id="worker-output"></output>"#;
    }
    html + "</details>"
}
pub fn reflect(data: &V, filter: &str) -> String {
    let mut h = history_heading(filter);
    h += r#"<section class="reflection">"#;
    if filter == "sessions" {
        h += "<h3>Recent sessions</h3><p>Grouped by connection and space. A new conversation start opens another entry. Only activity that reached Xenolith appears here.</p>";
        if !arr(&data["trees"]).is_empty() {
            h += r#"<details class="card"><summary>Delegation overhead</summary><p>One row per conversation. Times cover project access setup and server work. Model time and transfer time for results are excluded. Repeats count identical searches in the same space.</p>"#;
            for t in arr(&data["trees"]) {
                write!(h,r#"<article><span class="card-meta">{} · {}</span><p>Parent calls {} · Worker calls {} · Repeated searches {} of {}</p><p>Setup {} ms · Server {} ms · {} characters returned</p></article>"#,e(&t["client"]),date(&t["last"]),e(&t["parent"]),e(&t["workers"]),e(&t["repeats"]),e(&t["lookups"]),e(&t["setup"]),e(&t["ms"]),e(&t["chars"])).unwrap();
            }
            h += "</details>";
        }
        if data["workerCalls"].as_u64().unwrap_or(0) > 0 {
            write!(h, r#"<p class="worker-count">{} subagent calls grouped separately</p>"#, e(&data["workerCalls"])).unwrap();
        }
        if arr(&data["sessions"]).is_empty() {
            h += "<div class=\"card\">No sessions recorded yet. The next connected conversation will appear here.</div>";
        }
        for row in arr(&data["sessions"]) {
            let number = |key: &str, label: &str| format!("{} {label}{}", e(&row[key]), if row[key] == 1 { "" } else { "s" });
            let title = if s(&row["topic"]).is_empty() { "Memory activity".into() } else { e(&row["topic"]) };
            write!(h,r#"<details class="card"><summary><span class="card-meta">{} · {} · {}</span><strong>{title}</strong><span>{} · {}</span></summary><p>Started {} · Last call {}</p>"#,date(&row["last"]),e(&row["app"]),e(&row["space"]),number("reads","lookup"),number("writes","save"),date(&row["start"]),date(&row["last"])).unwrap();
            if arr(&row["saved"]).is_empty() {
                h += "<p>No saved titles in this session.</p>";
            } else {
                h += "<ul>";
                for title in arr(&row["saved"]) {
                    write!(h, "<li>{}</li>", e(title)).unwrap()
                }
                h += "</ul>";
            }
            h += "</details>";
        }
    } else {
        h += "<h3>How the curator can improve</h3><p>Review recurring patterns across spaces. Enabling guidance changes future filing instructions. Existing pages and approval settings stay as they are.</p>";
        for rule in arr(&data["rules"]) {
            let on = rule["enabled"] == true;
            let state = if on {
                "In use"
            } else if rule["suggested"] == true {
                "Worth reviewing"
            } else {
                "Watching"
            };
            let counts = |v: &V| if v[1] == 0 { "No data yet".to_owned() } else { format!("{} of {}", e(&v[0]), e(&v[1])) };
            write!(
                h,
                r#"<article class="card" data-active="{on}"><div class="model-heading"><h3>{}</h3><span>{state}</span></div><p>{} · {}</p>"#,
                e(&rule["title"]),
                e(&rule["unit"]),
                if on { format!("Before {} · Since enabling {}", counts(&rule["before"]), counts(&rule["after"])) } else { counts(&rule["before"]) }
            )
            .unwrap();
            let action = btn(if on { "Disable guidance" } else { "Use this guidance" }, "guidance", json!({"id":rule["id"],"enable":!on}));
            write!(h, "<blockquote>{}</blockquote>{action}</article>", e(&rule["text"])).unwrap();
        }
    }
    h + "<p>Sampled from the latest 4 MiB of activity within 14 days. Counts describe the sample. Sessions show up to eight saved titles each.</p></section>"
}

/// Only copy a public address or a command. The one-time code stays separate.
pub fn pairing_address(status: &V, browser: bool) -> String {
    let remote = s(&status["httpsUrl"]);
    let (label, address) = if browser {
        let local = s(&status["mcpUrl"]).strip_suffix("/mcp").unwrap_or_default();
        if remote.is_empty() && local.is_empty() {
            return String::new();
        }
        ("Copy address", format!("{}/ui/", if remote.is_empty() { local } else { remote }))
    } else if remote.is_empty() {
        return "<p>On the new device, run <code>xenolith remote connect https://&lt;server&gt;/mcp</code> with your server’s HTTPS address.</p>".into();
    } else {
        ("Copy command", format!("xenolith remote connect {remote}/mcp"))
    };
    format!(r#"<div class="pair-address"><code>{}</code>{}</div>"#, esc(&address), btn(label, "copy", json!(address)))
}
