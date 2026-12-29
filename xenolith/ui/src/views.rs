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
pub fn chrome() -> String {
    format!(
        r##"<div class="app"><div class="chrome">
 <header class="top"><button id="dock" aria-label="Inspect the Xenolith crystal" title="Inspect the crystal" data-action="inspect">
 <span id="mineral" class="mineral"><canvas id="stone" width="256" height="256" aria-hidden="true"></canvas><img src="icon.svg" alt=""></span>
 </button><button id="brand" class="brand" data-action="pages" title="Xenolith · Pages"><span class="brand-text"><span class="name">Xenolith</span><span class="sub" id="sub">Connecting…</span></span></button>
 <button id="health" class="pill pill-wait" data-action="status"><span class="dot"></span>Connecting</button></header>
 <div class="search">{}<input id="search" type="search" autocomplete="off" maxlength="200" placeholder="Search pages, notes and the log" aria-label="Search shared context"><kbd>/</kbd></div>
 <nav id="tabs" class="tabs" aria-label="Xenolith"></nav></div>
 <dialog id="observatory" aria-labelledby="stone-title"><div class="card-head"><span class="grow" id="stone-title">Xenolith</span><button class="btn" data-action="close" autofocus>Close</button></div>
 <div id="stage"></div><div class="card-head"><span class="grow" id="engine">SVG</span><button class="btn" data-action="motion" id="play">Pause motion</button></div></dialog>
 <main id="view" class="view" tabindex="-1"></main><div id="notice" role="status"></div></div>"##,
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
    for (id, symbol, title) in [("pages", "pages", "Pages"), ("ask", "spark", "Ask"), ("activity", "log", "Activity"), ("inbox", "inbox", "Inbox"), ("status", "status", "Status")]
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
pub fn pages(list: &[V], filter: &str) -> String {
    if list.is_empty() {
        return "<h2>No pages yet</h2><p>Ask a connected agent to save a decision. You can search the note immediately. It appears here once the curator files it.</p>".into();
    }
    let mut counts = std::collections::BTreeMap::new();
    for p in list {
        *counts.entry(s(&p["type"])).or_insert(0) += 1;
    }
    let mut opts = vec![("all", format!("All {}", list.len()))];
    opts.extend(counts.into_iter().map(|(t, n)| (t, format!("{t} {n}"))));
    let mut h = filters(&opts, filter) + "<div class=\"list\">";
    for p in list.iter().filter(|p| filter == "all" || p["type"] == filter) {
        write!(h,r##"<a class="card page-card" href="#/page/{}"><div class="card-head"><span class="card-title">{}</span>{}</div><p class="card-text">{}</p><div class="card-meta">{} · {} {} words</div></a>"##,e(&p["slug"]),e(&p["title"]),chip(p),e(&p["summary"]),date(&p["updated"]),e(&p["updatedBy"]),e(&p["words"])).unwrap();
    }
    h + "</div>"
}
pub fn detail(p: &V, list: &[V], note: bool) -> String {
    let mut h = format!("<div class=\"backbar\">{}<span class=\"grow\"></span>", back());
    if !note {
        h += &btn("Link", "copy", json!(format!("[[{}]]", s(&p["slug"]))));
        h += &btn("Path", "copy", p["path"].clone());
    }
    h += "</div><div class=\"page-head\"><div class=\"page-kicker\">";
    if note {
        h += if p["filed"] == true { "Filed note" } else { "In inbox" };
        h += &format!(" · {} · {}", e(&p["app"]), e(&p["source"]));
    } else {
        h += &chip(p);
    }
    for t in arr(&p["tags"]) {
        h += &format!("<span class=\"tag\">#{}</span>", e(t));
    }
    h += &format!("</div><h1>{}</h1><p class=\"lede\">{}</p>", e(&p["title"]), e(&p["summary"]));
    if note {
        h += &date(&p["submitted"]);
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
pub fn search(r: &V, q: &str, filter: &str) -> String {
    let mut h = filters(&[("all", "All".into()), ("pages", "Pages".into()), ("log", "Activity".into()), ("notes", "Notes".into())], filter);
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
    let mut h = if day.is_empty() { filters(&[("all", "Everything".into()), ("notes", "What happened".into()), ("pages", "Page changes".into())], filter) } else { back() };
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
        h += "<p>No activity for this period.</p>";
    }
    h
}

pub fn ask(a: &V, list: &[V], status: &V, id: &str) -> String {
    let mut h = String::new();
    let live = matches!(s(&a["status"]), "running" | "queued" | "stalled");
    if id.is_empty() {
        h += &format!(
            "<div class=\"ask-hero\"><div class=\"ask-hero-mark\">{}</div><div><h2>Ask Xenolith</h2><p>Search pages, activity and unfiled notes for an answer with sources.</p></div></div>",
            icon("spark")
        );
    } else {
        h += r##"<a class="ghost" href="#/ask">← All questions</a>"##;
        for turn in arr(&a["thread"]).iter().chain([a]) {
            h += &format!("<section class=\"turn\"><div class=\"question\"><h2>{}</h2></div><span class=\"chip\">{}</span>", e(&turn["question"]), e(&turn["status"]));
            if !arr(&turn["events"]).is_empty() {
                h += "<details class=\"trace\"><summary>Activity</summary>";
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
        "Start the curator to ask a question."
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
    if id.is_empty() {
        h += &btn("What changed today?", "suggest", json!("What changed today?"));
        if let Some(p) = list.iter().find(|p| p["type"] == "project") {
            let q = format!("What is still open for {}?", s(&p["title"]));
            h += &btn(&q, "suggest", json!(q));
        }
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
    let pause = boxed["paused"] == true;
    h += &format!(
        "<div class=\"card\"><div class=\"card-head\"><strong class=\"grow\">Curator · {}</strong>{}{}</div></div>",
        if pause { "paused".into() } else { esc(status["curator"]["state"].as_str().unwrap_or("not running")) },
        btn(if pause { "Resume" } else { "Pause" }, "curator", json!({"paused":!pause})),
        btn("Retry failed", "curator", json!({"retry":true}))
    );
    if !owner {
        h += "<p class=\"muted\">Open Xenolith from the tray to decide changes and edit settings.</p>";
    }
    let cleanup = &status["cleanup"];
    h += &format!("<fieldset class=\"card\" {}><strong>Approvals · {}</strong><p>{}</p>", controls(owner), e(&held["approvals"]), e(&held["approvalsProblem"]));
    for (id, name) in [("manual", "Ask me first"), ("auto", "Automatic")] {
        if held["approvals"] != id {
            h += &btn(name, "settings", json!({"approvals":id}));
        }
    }
    h += &format!(
        r#"</fieldset><fieldset class="card"><details id="schedule-editor"><summary>Cleanup · {}</summary><p>{} {}</p>
 <label>Frequency<select id="preset"><option value="custom">Custom schedule</option><option value="daily">Daily</option><option value="weekly">Weekly</option><option value="off">Off</option></select></label>
 <label>Time<input id="clock" type="time" value="03:00"></label><label>Day<select id="weekday">"#,
        e(&cleanup["description"]),
        e(&cleanup["problem"]),
        date(&cleanup["next"])
    );
    for (i, day) in ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"].iter().enumerate() {
        h += &format!("<option value=\"{}\">{day}</option>", (i + 1) % 7);
    }
    h += &format!(
        r#"</select></label><label>Custom cron<input id="cron" value="{}"></label><p id="preview"></p><button class="btn" data-action="preview">Preview</button><button class="btn" data-action="schedule">Save</button></details></fieldset>"#,
        e(&cleanup["schedule"])
    );
    let clean: Vec<_> = arr(&held["changes"]).iter().filter(|c| c["kind"] == "lint").map(|c| decision(c, "approve")).collect();
    if owner && clean.len() > 1 {
        h += &btn(&format!("Approve {} cleanups", clean.len()), "bulk", V::Array(clean));
    }
    for (kind, title) in [("forget", "Forget requests"), ("changes", "Needs your OK"), ("auto", "Applied automatically")] {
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
        h += &format!(
            r##"<div class="card"><a class="card-title" href="#/note/{}">{}</a><div class="card-meta">{} · {} {} {}</div><div class="md small-md clamp">{}</div><p class="bad">{}</p></div>"##,
            e(&n["id"]),
            e(&n["title"]),
            e(&n["app"]),
            e(&n["status"]),
            e(&n["attempts"]),
            date(&n["submitted"]),
            render(s(&n["body"]), list),
            e(&n["lastError"])
        );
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
pub fn status(v: &V, m: &V, owner: bool, still: bool) -> String {
    if v.is_null() {
        return "<h2>Service offline</h2><p>Restart the service from the tray. Xenolith will reconnect automatically.</p>".into();
    }
    let mut h = String::from("<div class=\"list\">");
    for a in arr(&v["attention"]) {
        h += &format!("<div class=\"card\"><strong>Needs attention</strong><p>{}</p><code>{}</code>", e(&a["text"]), e(&a["command"]));
        for fix in arr(&a["fixes"]) {
            h += &btn(s(&fix["label"]), "fix", fix.clone());
        }
        h += "</div>";
    }
    h += &format!(
        "<section class=\"card\"><div class=\"card-head\"><strong class=\"grow\">Service · v{}</strong>{}</div><p>{} requests in the last 15 minutes</p>",
        e(&v["version"]),
        btn(if still { "Enable motion" } else { "Pause motion" }, "motion", V::Null),
        e(&v["requests"]["last15m"])
    );
    for (label, k) in [("MCP URL", "mcpUrl"), ("Folder", "wikiDir")] {
        h += &format!(
            r#"<div class="row location"><span class="k">{label}</span><button class="btn" data-action="copy" data-value="{}" title="{}" aria-label="Copy {label}"><span>{}</span>{}</button></div>"#,
            esc(&v[k].to_string()),
            e(&v[k]),
            e(&v[k]),
            icon("copy")
        );
    }
    h += "</section>";
    for (name, key) in [("Curator", "curator"), ("Ask", "ask"), ("Queue", "queue"), ("Last write", "lastWrite"), ("Write lock", "lock")] {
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
    h += r#"<section class="card" id="models"><h3>Models</h3>"#;
    for a in arr(&m["agents"]) {
        h += &format!("<p>{} · {} {}</p>", e(&a["account"]), if a["ready"] == true { "ready" } else { "unavailable" }, e(&a["trouble"]));
    }
    h += &btn("Check sign-in", "agents", json!({}));
    h += "<datalist id=\"model-list\">";
    for model in arr(&m["available"]["models"]) {
        h += &format!("<option value=\"{}\">{}</option>", e(&model["slug"]), e(&model["name"]));
    }
    h += "</datalist>";
    for (role, label) in [("curator", "Curator"), ("ask", "Ask")] {
        let r = &m[role];
        h += &format!(
            r#"<fieldset><legend>{label} · {}</legend><label>Model<input id="model-{role}" list="model-list" value="{}" placeholder="Use default"></label><label>Reasoning<select id="effort-{role}"><option value="">Default</option>"#,
            e(&r["model"]),
            e(&r["choice"]["model"])
        );
        for level in ["low", "medium", "high", "xhigh"] {
            h += &format!("<option {}>{level}</option>", if r["choice"]["reasoningEffort"] == level { "selected" } else { "" });
        }
        h += "</select></label>";
        h += &btn("Save model", "model", json!(role));
        h += "</fieldset>";
    }
    h += &format!(
        r#"</section><fieldset class="card" {}><strong>Forget</strong><p>Find every copy before permanently redacting text.</p><input aria-label="Exact text to forget" id="forget" placeholder="Exact text to forget" autocomplete="off"><label><input id="case" type="checkbox"> Ignore case</label><button class="btn" data-action="find">Find</button><div id="matches"></div></fieldset>"#,
        controls(owner)
    );
    if !owner {
        h += "<p class=\"muted\">Open the window from the tray for owner controls.</p>";
    }
    h + "</div>"
}
