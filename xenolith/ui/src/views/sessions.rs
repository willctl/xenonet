use super::*;

fn count(row: &V, key: &str) -> u64 {
    row[key].as_u64().unwrap_or(0)
}
fn short(text: &str) -> String {
    text.chars().take(6).collect::<String>().to_ascii_uppercase()
}
fn clock(at: &V) -> String {
    esc(stamp(at).get(11..16).unwrap_or("—"))
}
fn space_name(data: &V, space: &str) -> String {
    if let Some(name) = data["projects"][space].as_str() {
        return name.into();
    }
    if let Some(id) = space.strip_prefix("project:repo-") {
        return format!("Project {}", short(id));
    }
    match space {
        "machine:local" => "Personal".into(),
        "" => "Unknown space".into(),
        _ => space.strip_prefix("project:").unwrap_or(space).into(),
    }
}
fn identity(data: &V, row: &V) -> String {
    let app = match s(&row["app"]) {
        "codex" => "Codex",
        "claude" => "Claude",
        "" => "MCP",
        v => v,
    };
    let space = s(&row["space"]);
    let mut h = format!(
        r#"<span class="sx-id"><span>{}{}</span><span>{}</span>"#,
        icon(if space == "machine:local" { "account" } else { "orbit" }),
        esc(&space_name(data, space)),
        esc(app)
    );
    if let [_, rest @ ..] = arr(&row["spaces"])
        && !rest.is_empty()
    {
        write!(h, "<span>+{} {}</span>", rest.len(), if rest.len() == 1 { "space" } else { "spaces" }).unwrap();
    }
    if !s(&row["id"]).is_empty() {
        let kind = if row["connection"] == true { "Connection " } else { "" };
        write!(h, "<small>{kind}#{}</small>", esc(&short(s(&row["id"])))).unwrap();
    }
    h + "</span>"
}
fn title(row: &V) -> String {
    let text = std::iter::once(s(&row["topic"])).chain(arr(&row["saved"]).iter().map(s)).find(|v| !v.trim().is_empty());
    esc(text.unwrap_or(if count(row, "writes") > 0 {
        "Saved notes"
    } else if count(row, "reads") > 0 {
        "Memory lookup"
    } else {
        "Session start"
    }))
}
fn metrics(row: &V) -> String {
    let mut h = String::from(r#"<span class="sx-metrics">"#);
    for (key, label, symbol) in [("reads", "Lookup", "search"), ("writes", "Save", "record"), ("workers", "Subagent call", "fork")] {
        let n = count(row, key);
        if n == 0 {
            continue;
        }
        let suffix = if n == 1 { "" } else { "s" };
        write!(h, r#"<span class="sx-{key}" title="{n} {label}{suffix}" aria-label="{n} {label}{suffix}">{}<b>{n}</b></span>"#, icon(symbol)).unwrap();
    }
    h + "</span>"
}
fn legacy(row: &V, summary: &str) -> String {
    let mut h = format!(r#"<details><summary>{summary}</summary><div class="sx-legacy"><span>{} – {} {}</span>"#, date(&row["start"]), date(&row["last"]), zone_name());
    for saved in arr(&row["saved"]) {
        write!(h, "<div>{} {}</div>", icon("record"), e(saved)).unwrap();
    }
    h + "</div></details>"
}
pub(super) fn list(data: &V) -> String {
    let rows = arr(&data["sessions"]);
    let mut h = String::from(r#"<section class="sx" aria-label="Recent sessions">"#);
    if rows.is_empty() {
        return h + &format!(r#"<div class="sx-empty">{}No conversations recorded in the last 14 days.</div></section>"#, icon("answers"));
    }
    write!(h,r#"<div class="sx-tools"><label>{}<input id="session-filter" type="search" aria-label="Filter sessions" placeholder="Filter by project, app or title" autocomplete="off" spellcheck="false"></label><span>Sessions <b id="session-count">{}</b></span></div><div id="session-empty" class="sx-empty" hidden>No matching sessions</div>"#,icon("search"),rows.len()).unwrap();
    let mut previous = None;
    for row in rows {
        let local = stamp(&row["last"]);
        let day = local.get(..10).unwrap_or("Undated");
        if previous.as_deref() != Some(day) {
            if previous.is_some() {
                h += "</div>"
            }
            write!(h, r#"<div class="sx-day"><h3>{}<span>{}</span></h3>"#, esc(day), zone_name()).unwrap();
            previous = Some(day.to_owned());
        }
        let id = s(&row["id"]);
        let headline = title(row);
        let mut fields = vec![s(&row["app"]).into(), s(&row["topic"]).into(), id.into(), day.into(), space_name(data, s(&row["space"]))];
        fields.extend(arr(&row["spaces"]).iter().map(|v| space_name(data, s(v))));
        fields.extend(arr(&row["saved"]).iter().map(|v| s(v).to_owned()));
        write!(h, r#"<article data-session="{}">"#, esc(&fields.join(" ").to_lowercase())).unwrap();
        let summary = format!(
            r#"<time>{}</time><span class="sx-core">{}<strong>{headline}</strong></span>{}<span class="sx-open">{}</span>"#,
            clock(&row["last"]),
            identity(data, row),
            metrics(row),
            icon("open")
        );
        if !id.is_empty() && id.bytes().all(|c| c.is_ascii_hexdigit()) {
            write!(h, r##"<a href="#/history/sessions/{id}">{summary}</a>"##).unwrap();
        } else {
            h += &legacy(row, &summary);
        }
        h += "</article>";
    }
    h += "</div>";
    let workers = count(data, "workerCalls");
    if workers > 0 {
        write!(h, r#"<p class="muted">{workers} subagent call{} across recent activity</p>"#, if workers == 1 { "" } else { "s" }).unwrap()
    }
    if !arr(&data["trees"]).is_empty() && rows[0]["id"].is_null() {
        h += r#"<details class="sx-cost"><summary>Conversation totals</summary>"#;
        for t in arr(&data["trees"]) {
            write!(
                h,
                "<p>{} · {} {} · {} parent calls · {} subagent calls · {} repeats · {} ms setup · {} ms server · {} characters</p>",
                e(&t["client"]),
                date(&t["last"]),
                zone_name(),
                e(&t["parent"]),
                e(&t["workers"]),
                e(&t["repeats"]),
                e(&t["setup"]),
                e(&t["ms"]),
                e(&t["chars"])
            )
            .unwrap();
        }
        h += "</details>";
    }
    h + "<footer>Up to 60 sessions from the latest 4 MiB of activity in 14 days.</footer></section>"
}
fn event(data: &V, event: &V, local: &str) -> String {
    let (verb, symbol, tone) = match s(&event["tool"]) {
        "context_start" => ("Started", "console", "start"),
        "context_search" => ("Searched", "search", "reads"),
        "context_read" => ("Read", "page", "reads"),
        _ if event["duplicate"] == true => ("Already saved", "copy", "start"),
        "context_upsert_page" => ("Submitted page", "pages", "writes"),
        _ => ("Saved note", "record", "writes"),
    };
    let mut h = format!(
        r#"<li class="sx-{tone}"><time>{}</time><span class="sx-node">{}</span><div><div class="sx-line"><b>{verb}</b>"#,
        esc(local.get(11..19).unwrap_or("—")),
        icon(symbol)
    );
    if let Some(abbr) = local.get(20..)
        && !abbr.is_empty()
        && local.as_bytes().get(19) == Some(&b' ')
    {
        write!(h, "<span>{}</span>", esc(abbr)).unwrap();
    }
    if event["worker"] == true {
        write!(h, "<span>{}Subagent</span>", icon("fork")).unwrap();
    }
    if let Some(hits) = event["hits"].as_u64() {
        match hits {
            0 => h += r#"<em>No matches</em>"#,
            1 => h += "<span>1 match</span>",
            _ => write!(h, "<span>{hits} matches</span>").unwrap(),
        }
    }
    if event["repeated"] == true {
        h += "<em>Repeat</em>";
    }
    if let Some(ms) = event["ms"].as_u64() {
        write!(h, "<small>{ms} ms</small>").unwrap();
    }
    h += "</div>";
    let space = s(&event["space"]);
    let subject = s(&event["subject"]);
    if !subject.is_empty() {
        write!(h, r#"<div class="sx-subject">{}</div>"#, esc(subject)).unwrap();
    }
    if !s(&event["extra"]).is_empty() {
        let label = match s(&event["tool"]) {
            "context_read" => "Section",
            "context_search" => "Also searched",
            "context_log" => "Related pages",
            _ => "Page",
        };
        write!(h, r#"<div class="muted">{label} · {}</div>"#, e(&event["extra"])).unwrap();
    }
    write!(h, r#"<div class="sx-source">{}"#, esc(&space_name(data, space))).unwrap();
    if space == "machine:local" && event["worker"] != true {
        let note = s(&event["note"]);
        if !note.is_empty() && note.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
            write!(h, r##"<a href="#/note/{note}">Open note {}</a>"##, icon("open")).unwrap();
        } else if event["tool"] == "context_read" {
            let slug = subject.trim_start_matches("pages/").trim_end_matches(".md");
            if crate::markdown::page_slug(&format!("xenolith://page/{slug}")).is_some() {
                write!(h, r##"<a href="#/page/{slug}">Open page {}</a>"##, icon("open")).unwrap();
            }
        }
    }
    h + "</div></div></li>"
}
pub fn session_detail(data: &V) -> String {
    let row = &data["session"];
    let mut h = format!(r##"<section class="sx"><a class="sx-back" href="#/history/sessions">{} Sessions</a>"##, icon("back"));
    if !row.is_object() {
        return h + "<p>This session is outside the available history.</p></section>";
    }
    write!(
        h,
        r#"<header>{}<h2>{}</h2><div class="sx-range">{} – {} {}</div><div class="sx-totals">"#,
        identity(data, row),
        title(row),
        date(&row["start"]),
        date(&row["last"]),
        zone_name()
    )
    .unwrap();
    for (key, label) in [("reads", "Lookups"), ("writes", "Saves"), ("misses", "No matches"), ("repeats", "Repeats"), ("workers", "Subagent calls")] {
        write!(h, r#"<div class="sx-{key}"><b>{}</b>{label}</div>"#, count(row, key)).unwrap()
    }
    write!(h,r#"</div></header><details class="sx-cost"><summary>{} Processing time <span>{} ms setup · {} ms server</span></summary><p>{} calls returned {} characters. Setup covers project access. Server time excludes model and network time.</p></details>"#,icon("timer"),e(&row["setup"]),e(&row["ms"]),e(&row["calls"]),e(&row["chars"])).unwrap();
    let events = arr(&data["events"]);
    h += "<h3>Memory timeline</h3>";
    if row["connection"] == true {
        h += "<p class=\"muted\">Grouped by connection. A shared connection can include more than one chat.</p>";
    }
    if count(row, "calls") > events.len() as u64 {
        write!(h, "<p>Showing the latest {} calls.</p>", events.len()).unwrap();
    }
    h += r#"<ol class="sx-events">"#;
    let mut day = String::new();
    for item in events {
        let local = stamp(&item["at"]);
        let next = local.get(..10).unwrap_or_default();
        if next != day && !day.is_empty() {
            write!(h, "<li class=\"sx-divider\">{}</li>", esc(next)).unwrap();
        }
        day = next.to_owned();
        h += &event(data, item, &local);
    }
    h + "</ol><footer>Successful calls to Xenolith. Search text may be shortened. Subagent queries stay private.</footer></section>"
}
