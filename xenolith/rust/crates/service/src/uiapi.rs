//! The service checks the owner key or a paired owner session before
//! dispatching any private window request. Static UI assets contain no
//! user data. Pairing is handled separately in http.rs.
//!
//! Every POST also needs the X-Xenolith header ("ui", or "cli" from `xenolith`), which a page from
//! another site cannot send.

use crate::http::{App, Caller, Entry, Reply, read_body, status_for};
use crate::httpd::Request;
use crate::mcp::State;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use xenolith_core::access::{self, Level};
use xenolith_core::activity::{links_in, parse_log_day};
use xenolith_core::audit;
use xenolith_core::paths::AppPaths;
use xenolith_core::text::{collate_cmp, local_iso, strip_markers, take_chars};
use xenolith_core::wiki::{self, DATE_RE, Page, SLUG_RE};
use xenolith_core::{asks, held, inbox};

const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// The built window: `ui` next to this program, or XENOLITH_UI_DIR.
pub fn ui_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("XENOLITH_UI_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("ui"))).unwrap_or_else(|| PathBuf::from("ui"))
}

fn send(status: u16, body: Vec<u8>, kind: &str) -> Reply {
    Reply {
        status,
        body,
        headers: vec![
            ("Content-Type".into(), kind.into()),
            ("Cache-Control".into(), "no-store".into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("Referrer-Policy".into(), "no-referrer".into()),
            ("Cross-Origin-Opener-Policy".into(), "same-origin".into()),
            ("Content-Security-Policy".into(), CSP.into()),
        ],
    }
}

fn json_reply(status: u16, v: &Value) -> Reply {
    send(status, format!("{v}\n").into_bytes(), "application/json")
}

/// The answer to a caller that lacks what an /api call needs. A refused decision goes in the
/// audit chain, like a refused tool call.
fn refuse(caller: Caller, need: Option<Level>, what: &str, hint: &str, entry: &mut Entry) -> Reply {
    entry.result = Some("forbidden-owner".into());
    let error = match need {
        // The owner key alone.
        None => format!("{what} needs the owner key: open the window from the Xenolith tray{hint}."),
        Some(l) => format!(
            "{what} needs {} access for this machine's processes (access.json says {}), or the owner key: open the window from the Xenolith tray.",
            l.as_str(),
            match caller {
                Caller::Local(Some(have)) => have.as_str(),
                _ => "none",
            }
        ),
    };
    audit::best_effort(
        &AppPaths::current(),
        "refused",
        "a local process",
        vec![("why", json!(if need.is_none() { "owner key" } else { "local access" })), ("call", json!(take_chars(&entry.path, 40))), ("transport", json!("window"))],
    );
    json_reply(403, &json!({ "error": error, "ownerKey": false }))
}

/// Who decided, for the audit chain and the held file: "owner" (the window) or "cli".
fn decider(caller: Caller) -> &'static str {
    match caller {
        Caller::Owner(by) => by,
        Caller::Local(_) => "a local process",
    }
}

/// A POST from the window or from `xenolith`: the header a page from another site can't send.
fn from_window(xh: Option<&str>) -> bool {
    matches!(xh, Some("ui" | "cli"))
}

fn content_type(name: &str) -> &'static str {
    match Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// One query parameter, decoded as URLSearchParams does ('+' is a space).
pub fn param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if decode(k) == name {
            return Some(decode(v));
        }
    }
    None
}

fn decode(s: &str) -> String {
    let bytes = s.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Math.max(lo, Math.min(hi, parseInt(v) || d)).
fn int_param(v: Option<String>, d: i64, lo: i64, hi: i64) -> i64 {
    let s = v.unwrap_or_default();
    let t = s.trim_start();
    let neg = t.starts_with('-');
    let digits: String = t.trim_start_matches(['-', '+']).chars().take_while(|c| c.is_ascii_digit()).collect();
    let n = digits.parse::<i64>().ok().map(|n| if neg { -n } else { n }).filter(|n| *n != 0).unwrap_or(d);
    n.clamp(lo, hi)
}

fn page_summary(p: &Page) -> Value {
    json!({
        "slug": p.slug, "title": p.title, "type": p.kind, "summary": p.summary, "tags": p.tags, "updated": p.updated,
        "updatedBy": p.meta.str("updated_by"), "created": p.meta.str("created"), "time": p.time,
        "words": p.body.split_whitespace().count(),
    })
}

/// The cleanup schedule for the window, with config.json's per-computer off switch.
/// The folder a held-changes call works in: this machine's space, unless `space` names another
/// (a proposal from another machine waits in the space it is for).
fn held_dir(root: &Path, space: Option<&str>) -> Result<std::path::PathBuf, Reply> {
    use xenolith_core::spaces::{self, SpaceId};
    let Some(s) = space.filter(|s| !s.trim().is_empty()) else { return Ok(root.to_path_buf()) };
    match SpaceId::parse(s) {
        Ok(id) if spaces::exists(root, &id) => Ok(spaces::space_dir(root, &id)),
        _ => Err(json_reply(404, &json!({ "error": format!("No space \"{}\" here.", s.trim()) }))),
    }
}

/// The space a note from you goes to, with its folder, and whether this machine's default chose it:
/// the space it names; else, for `xenolith note` (`use_default`: the window stays on machine:local),
/// this machine's default space (config.json's `defaultSpace`, when it is usable); else
/// machine:local.
fn note_dir(root: &Path, space: Option<&str>, use_default: bool) -> Result<(xenolith_core::spaces::SpaceId, std::path::PathBuf, bool), Reply> {
    use xenolith_core::spaces::{self, SpaceId};
    if space.is_some_and(|s| !s.trim().is_empty()) {
        let dir = held_dir(root, space)?;
        let id = space.and_then(|s| SpaceId::parse(s).ok()).unwrap_or_else(SpaceId::local);
        return Ok((id, dir, false));
    }
    let chosen = if use_default { spaces::default_here(root).space().filter(|id| spaces::exists(root, id)).cloned() } else { None };
    let by_default = chosen.is_some();
    let id = chosen.unwrap_or_else(SpaceId::local);
    let dir = spaces::space_dir(root, &id);
    Ok((id, dir, by_default))
}

fn cleanup_status(st: &State, wiki_dir: &Path) -> Value {
    xenolith_core::lint::schedule_status(wiki_dir, xenolith_core::curator::cleanups_off(&st.config))
}

fn page_history(wiki_dir: &Path, slug: &str) -> Vec<Value> {
    let Ok(dir) = wiki::confined_path(wiki_dir, &wiki_dir.join(".history").join("pages").join(slug)) else { return vec![] };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| wiki::confined_path(wiki_dir, &e.path()).is_ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".md")).collect())
        .unwrap_or_default();
    names.sort();
    names.reverse();
    static AT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"_([0-9][0-9])-([0-9][0-9])-([0-9][0-9])$").unwrap());
    names.into_iter().map(|n| json!({ "file": format!(".history/pages/{slug}/{n}"), "at": AT.replace(&take_chars(&n, 19), "T$1:$2:$3").to_string() })).collect()
}

#[cfg(all(test, unix))]
#[test]
fn history_listing_does_not_follow_planted_links() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("xenolith-ui-history-{}", xenolith_core::text::random_hex(8)));
    let root = base.join("wiki");
    let outside = base.join("outside");
    std::fs::create_dir_all(root.join(".history/pages/page")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("private.md"), "private").unwrap();
    symlink(&outside, root.join(".history/pages/linked")).unwrap();
    symlink(outside.join("private.md"), root.join(".history/pages/page/private.md")).unwrap();
    assert!(page_history(&root, "linked").is_empty());
    assert!(page_history(&root, "page").is_empty());
    std::fs::write(root.join(".history/pages/page/2026-10-07_10-00-00.md"), "history").unwrap();
    assert_eq!(page_history(&root, "page").len(), 1);
    std::fs::remove_dir_all(base).unwrap();
}

fn page_detail(wiki_dir: &Path, slug: &str) -> Option<Value> {
    let pages = wiki::list_pages(wiki_dir).ok()?;
    let p = pages.iter().find(|x| x.slug == slug)?;
    let backlinks: Vec<Value> = pages.iter().filter(|x| x.slug != slug && links_in(&x.body).contains(&slug.to_string())).map(|x| json!({ "slug": x.slug, "title": x.title, "type": x.kind })).collect();
    let links: Vec<Value> = links_in(&p.body)
        .into_iter()
        .map(|s| {
            let found = pages.iter().find(|x| x.slug == s);
            json!({ "slug": s, "exists": found.is_some(), "title": found.map(|x| x.title.clone()).unwrap_or_else(|| s.clone()) })
        })
        .collect();
    let mut out = page_summary(p);
    let o = out.as_object_mut()?;
    o.insert("body".into(), json!(strip_markers(&p.body).trim()));
    o.insert("rel".into(), json!(p.rel));
    o.insert("path".into(), json!(wiki::disp(&wiki_dir.join(&p.rel))));
    o.insert("links".into(), Value::Array(links));
    o.insert("backlinks".into(), Value::Array(backlinks));
    o.insert("history".into(), Value::Array(page_history(wiki_dir, slug)));
    Some(out)
}

fn log_days(wiki_dir: &Path, days: i64, max: usize) -> Vec<Value> {
    let mut out = vec![];
    let mut count = 0;
    for date in wiki::days_back(days) {
        if count >= max {
            break;
        }
        let Some(text) = wiki::read_log_day(wiki_dir, &date).filter(|t| !t.is_empty()) else { continue };
        let entries: Vec<_> = parse_log_day(&date, &text).into_iter().take(max - count).collect();
        count += entries.len();
        out.push(json!({ "date": date, "entries": entries }));
    }
    out
}

fn hit_json(h: &wiki::Hit) -> Value {
    json!({ "kind": h.kind, "rel": h.rel, "target": h.target, "section": h.section, "heading": h.heading, "label": h.label, "score": num(h.score), "snippets": h.snippets })
}

/// A number as JSON.stringify writes it (28, not 28.0).
fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 { json!(x as i64) } else { json!(x) }
}

pub fn handle(app: &App, st: &State, req: &Request, method: &str, path: &str, query: &str, entry: &mut Entry) -> Reply {
    if path == "/ui" {
        let mut r = send(308, vec![], "text/plain");
        r.headers.push(("Location".into(), "/ui/".into()));
        return r;
    }
    if let Some(rest) = path.strip_prefix("/ui/") {
        if method != "GET" && method != "HEAD" {
            let mut r = send(405, b"Use GET".to_vec(), "text/plain");
            r.headers.push(("Allow".into(), "GET".into()));
            return r;
        }
        let name = if rest.is_empty() { "index.html" } else { rest };
        static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9._-]*$").unwrap());
        if !NAME.is_match(name) {
            return send(404, b"Not found".to_vec(), "text/plain");
        }
        let dir = ui_dir();
        let file = match wiki::confined_path(&dir, &dir.join(name)) {
            Ok(file) => file,
            Err(_) => return send(404, b"Not found".to_vec(), "text/plain"),
        };
        let Ok(body) = std::fs::read(file) else {
            let msg = if dir.exists() { "Not found" } else { "The tray window is not built: run npm run install-local." };
            return send(404, msg.as_bytes().to_vec(), "text/plain");
        };
        entry.quiet = name != "index.html";
        return send(200, body, content_type(name)); // the server leaves the body out of a HEAD answer
    }

    let caller = app.caller(req);
    if path == "/api/status" {
        entry.quiet = true;
        let mut status = status_for(app, st, caller);
        if let Some(expiry) = app.browser_expiry(req) {
            status["browserExpiresAt"] = json!(expiry);
        }
        return json_reply(200, &status);
    }
    let Some(wiki_dir) = st.wiki_dir.as_ref().filter(|_| st.setup_error.is_none()) else {
        return json_reply(503, &json!({ "error": st.setup_error.clone().unwrap_or_else(|| "wiki not available".into()) }));
    };
    let xh = req.header("x-xenolith");
    // Before anything else: a POST must come from the window (or `xenolith`), then from a caller
    // allowed to make it.
    if method == "POST" && path.starts_with("/api/") {
        if !from_window(xh.as_deref()) {
            return json_reply(403, &json!({ "error": "Forbidden: missing X-Xenolith header" }));
        }
        let settings_body = (path == "/api/settings").then(|| read_body(req).ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()).unwrap_or(Value::Null));
        let owner_only = match path {
            "/api/held" | "/api/revert" => Some(("Deciding a change", ", or run `xenolith held` in a terminal")),
            "/api/forget" => Some(("Forgetting", ", or run `xenolith forget` in a terminal")),
            "/api/note" => Some(("A note from you", "")),
            "/api/spaces/bind" => Some(("Binding a space", ", or run `xenolith spaces bind` in a terminal")),
            "/api/upgrade/run" => Some(("Running the upgrade", ", or run `xenolith upgrade --run` in a terminal")),
            "/api/tokens" => Some(("Making a token", ", or run `xenolith token create` in a terminal")),
            "/api/sync/invite" => Some(("Inviting another Xenolith", ", or run `xenolith invite` in a terminal")),
            "/api/sync/join" => Some(("Joining another Xenolith's spaces", ", or run `xenolith join` in a terminal")),
            "/api/sync/grant" => Some(("Keeping XenoNet's grant", ", or run `xenolith sync grant` in a terminal")),
            "/api/spaces/draft" => Some(("Drafting a space's entry", ", or run `xenolith spaces draft` in a terminal")),
            "/api/spaces/sequence" => Some(("Appending a space's entry", ", or run `xenolith spaces sequence` in a terminal")),
            "/api/settings" if settings_body.as_ref().is_some_and(|b| b.get("approvals").is_some()) => Some(("Changing approvals", "")),
            _ => None,
        };
        if let Some((what, hint)) = owner_only {
            if !matches!(caller, Caller::Owner(_)) {
                return refuse(caller, None, what, hint, entry);
            }
        } else {
            let need = if matches!(path, "/api/ask" | "/api/ask/cancel") { Level::Read } else { Level::Admin };
            if !caller.may(need) {
                return refuse(caller, Some(need), "This", "", entry);
            }
        }
    } else if path.starts_with("/api/") && !caller.may(Level::Read) {
        return refuse(caller, Some(Level::Read), "Reading the context", "", entry);
    }
    let by = decider(caller);
    if path == "/api/reflection" && method == "POST" {
        let body = req.body().ok().and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
        let (Some(id), Some(enable)) = (body["id"].as_str(), body["enable"].as_bool()) else { return json_reply(400, &json!({"error":"Choose a rule and setting."})) };
        let paths = AppPaths::current();
        match xenolith_core::reflection::choose(&paths, id, enable, &app.owner_readers) {
            Ok(()) => {
                audit::best_effort(&paths, "guidance", by, vec![("rule", json!(id)), ("enabled", json!(enable))]);
                return json_reply(200, &json!({"ok":true}));
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => return json_reply(400, &json!({"error":"Unknown guidance."})),
            Err(_) => return json_reply(500, &json!({"error":"Could not save curator guidance."})),
        }
    }

    if path == "/api/curator" {
        if method != "POST" {
            return json_reply(405, &json!({ "error": "Use POST" }));
        }
        let body: Option<Value> = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok());
        if body.as_ref().is_some_and(|b| b["retry"] == true) {
            return match inbox::retry_notes(wiki_dir, true) {
                Ok(n) => {
                    entry.result = Some(format!("{n} failed note(s) queued again"));
                    json_reply(200, &json!({ "retried": n }))
                }
                Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
            };
        }
        let Some(paused) = body.as_ref().and_then(|b| b.get("paused")).and_then(Value::as_bool) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"paused\": true|false} or {\"retry\": true}" }));
        };
        if let Err(e) = inbox::set_paused(wiki_dir, paused) {
            return json_reply(500, &json!({ "error": e.to_string() }));
        }
        entry.result = Some(if paused { "curator paused" } else { "curator resumed" }.into());
        return json_reply(200, &json!({ "paused": inbox::is_paused(wiki_dir) }));
    }
    if path == "/api/agents" && method == "POST" {
        // The curator runs as the person, so it is the one that can look.
        return match xenolith_core::agents::ask_to_look(wiki_dir) {
            Ok(()) => {
                entry.result = Some("asked the curator to look at its agents".into());
                json_reply(200, &json!({ "asked": true }))
            }
            Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if path == "/api/forget" && method == "POST" {
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let text = body["text"].as_str().unwrap_or("");
        let ignore_case = body["ignoreCase"].as_bool().unwrap_or(false);
        let logs = xenolith_core::paths::AppPaths::current().log_dir;
        entry.quiet = false;
        let r = if let Some(batch) = body["batch"].as_str() {
            // A request the curator recorded from a user's note.
            let approve = body["action"].as_str() == Some("approve");
            entry.result = Some(if approve { "forget request approved" } else { "forget request dismissed" }.into());
            let index = body["index"].as_u64().unwrap_or(u64::MAX) as usize;
            let r = xenolith_core::forget::decide_request(wiki_dir, Some(&logs), batch, index, approve);
            audit::best_effort(
                &AppPaths::current(),
                "forget",
                by,
                vec![("batch", json!(take_chars(batch, 40))), ("index", json!(index)), ("action", json!(if approve { "approve" } else { "dismiss" })), ("ok", json!(r.is_ok()))],
            );
            r
        } else if body["apply"].as_bool() == Some(true) {
            entry.result = Some("forget applied".into());
            let r = xenolith_core::forget::redact(wiki_dir, Some(&logs), text, ignore_case, if by == "cli" { "cli" } else { "window" });
            // What was forgotten stays out of the audit chain too: only its hash.
            audit::best_effort(
                &AppPaths::current(),
                "forget",
                by,
                vec![("action", json!("apply")), ("text", json!(audit::content_hash(text))), ("matches", r.as_ref().ok().map(|v| v["matches"].clone()).unwrap_or(Value::Null))],
            );
            // What sync keeps of it goes too, here and, for the spaces this Xenolith curates, on
            // every member (ctx.forget).
            if let (true, Some(s)) = (r.is_ok(), app.sync.get()) {
                s.forget(text, ignore_case);
            }
            r
        } else {
            entry.result = Some("forget preview".into());
            xenolith_core::forget::find(wiki_dir, Some(&logs), text, ignore_case).map(|found| {
                let total: usize = found.iter().map(|f| f.count).sum();
                json!({ "matches": total, "found": found.iter().map(|f| json!({ "rel": f.rel, "count": f.count, "sample": f.sample })).collect::<Vec<_>>() })
            })
        };
        return match r {
            Ok(v) => json_reply(200, &v),
            Err(wiki::Error::Wiki(m)) => json_reply(400, &json!({ "error": m })),
            Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if path == "/api/settings" && method == "POST" {
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        if let Some(schedule) = body["cleanupSchedule"].as_str() {
            return match xenolith_core::settings::set_cleanup_schedule(wiki_dir, schedule) {
                Ok(c) => {
                    entry.result = Some(format!("cleanup schedule {}", c.as_str()));
                    json_reply(200, &json!({ "cleanup": cleanup_status(st, wiki_dir) }))
                }
                Err(wiki::Error::Wiki(m)) => json_reply(400, &json!({ "error": m })),
                Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
            };
        }
        let Some(mode) = body["approvals"].as_str() else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"approvals\": \"auto\"|\"manual\"} or {\"cleanupSchedule\": \"<cron>\"|\"off\"}" }));
        };
        if xenolith_core::settings::Approvals::parse(mode).is_none() {
            return json_reply(400, &json!({ "error": "approvals: \"auto\" or \"manual\"" }));
        }
        let set = match xenolith_core::settings::set_approvals(wiki_dir, mode) {
            Ok(m) => m,
            Err(e) => return json_reply(500, &json!({ "error": e.to_string() })),
        };
        // Switching to automatic applies what was waiting, as the curator would have.
        let applied = match set {
            xenolith_core::settings::Approvals::Auto => match held::auto_apply_all(wiki_dir) {
                Ok(n) => n,
                Err(e) => return json_reply(500, &json!({ "error": e.to_string(), "approvals": set.as_str() })),
            },
            xenolith_core::settings::Approvals::Manual => 0,
        };
        entry.result = Some(format!("approvals {}", set.as_str()));
        audit::best_effort(&AppPaths::current(), "approvals", by, vec![("mode", json!(set.as_str())), ("applied", json!(applied))]);
        return json_reply(200, &json!({ "approvals": set.as_str(), "applied": applied }));
    }
    if path == "/api/models" && method == "POST" {
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let role = body["role"].as_str().unwrap_or_default();
        if !xenolith_core::settings::MODEL_ROLES.contains(&role) {
            return json_reply(400, &json!({ "error": "Send JSON: {\"role\": \"curator\"|\"ask\", \"model\": <slug or null>, \"reasoningEffort\": <level or null>}" }));
        }
        let (model, effort) = (body["model"].as_str().filter(|s| !s.is_empty()), body["reasoningEffort"].as_str().filter(|s| !s.is_empty()));
        let before = xenolith_core::models::overview(wiki_dir, &st.config);
        if body["force"] != true
            && let Some(why) = xenolith_core::models::refusal(model, effort, before[role]["model"].as_str().unwrap_or_default(), Some(&before["available"]).filter(|a| a.is_object()))
        {
            return json_reply(400, &json!({ "error": why }));
        }
        return match xenolith_core::settings::set_model(wiki_dir, role, model, effort, "window") {
            Ok(_) => {
                entry.result = Some(format!("{role} model {} {}", model.unwrap_or("default"), effort.unwrap_or("default")));
                json_reply(200, &xenolith_core::models::overview(wiki_dir, &st.config))
            }
            Err(wiki::Error::Wiki(m)) => json_reply(400, &json!({ "error": m })),
            Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if (path == "/api/held" || path == "/api/revert") && method == "POST" {
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let batch = body["batch"].as_str().unwrap_or("");
        let action = body["action"].as_str().unwrap_or("");
        let dir = match held_dir(wiki_dir, body["space"].as_str()) {
            Ok(d) => d,
            Err(r) => return r,
        };
        let wiki_dir = &dir;
        let r = if path == "/api/held" {
            let Some(index) = body["index"].as_u64() else {
                return json_reply(400, &json!({ "error": "Send JSON: {\"batch\": \"<id>\", \"index\": n, \"action\": \"approve\"|\"reject\"|\"refile\"|\"undo\"}" }));
            };
            if action == "undo" { held::undo(wiki_dir, batch, index as usize) } else { held::decide(wiki_dir, batch, index as usize, action, by) }
        } else {
            let slug = body["slug"].as_str().unwrap_or("");
            if action == "ask" { held::undo_request(wiki_dir, batch, slug, by) } else { held::revert(wiki_dir, batch, slug) }
        };
        if r.is_ok() {
            let decision = if path == "/api/revert" { "revert" } else { action };
            if matches!(decision, "undo" | "reject" | "approve" | "refile" | "revert") {
                app.reqlog.write(vec![("kind", json!("review")), ("action", json!(decision))]);
            }
        }
        // Each decision goes in the audit chain with who made it, whatever came of it.
        let outcome = match &r {
            Ok(v) => v["status"].as_str().unwrap_or("done").to_string(),
            Err(held::Error::NotFound(_)) => "not found".into(),
            Err(held::Error::Conflict(_)) => "refused".into(),
            Err(held::Error::Wiki(_)) => "failed".into(),
        };
        audit::best_effort(
            &AppPaths::current(),
            "decision",
            by,
            vec![
                ("space", body["space"].as_str().filter(|s| !s.trim().is_empty()).map(|s| json!(take_chars(s, 80))).unwrap_or(Value::Null)),
                ("batch", json!(take_chars(batch, 40))),
                ("index", body.get("index").cloned().unwrap_or(Value::Null)),
                ("slug", body["slug"].as_str().map(|s| json!(take_chars(s, 80))).unwrap_or(Value::Null)),
                ("action", json!(if path == "/api/revert" { (if action == "ask" { "ask-undo" } else { "revert" }).to_string() } else { take_chars(action, 20) })),
                ("outcome", json!(outcome)),
            ],
        );
        return match r {
            Ok(v) => {
                entry.result = Some(format!("{} {}", path.trim_start_matches("/api/"), v["status"].as_str().unwrap_or("done")));
                json_reply(200, &v)
            }
            Err(held::Error::NotFound(m)) => json_reply(404, &json!({ "error": m })),
            Err(held::Error::Conflict(m)) => json_reply(409, &json!({ "error": m, "conflict": true })),
            Err(held::Error::Wiki(wiki::Error::Wiki(m))) => json_reply(409, &json!({ "error": m })),
            Err(held::Error::Wiki(e)) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if path == "/api/tokens" && method == "POST" {
        // A grant for a subject, minted with this start's token root: the token goes back once,
        // and access.json keeps only its revocation id and its row.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let subject = body["subject"].as_str().unwrap_or("").to_string();
        let scopes: Option<Vec<access::Scope>> = body["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(access::parse_scope).collect::<Option<Vec<_>>>()).unwrap_or(None);
        let Some(scopes) = scopes.filter(|s| !s.is_empty() && access::valid_subject(&subject)) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"subject\": \"actor:<slug>|client:<id>\", \"scopes\": [\"ctx:read…\"], \"label\"?: \"…\", \"until\"?: <ms>}" }));
        };
        let now = xenolith_core::text::now_ms();
        let until = body["until"].as_i64().unwrap_or(now + xenolith_core::grants::ROOT_MS);
        let label = body["label"].as_str().unwrap_or("");
        let made = app.mint(&subject, &scopes, until).and_then(|(token, revocation, until)| {
            access::update(&AppPaths::current(), |p| p.record(&subject, scopes.clone(), label, &revocation, until, now)).map(|rec| (token, rec)).map_err(|e| e.to_string())
        });
        return match made {
            Ok((token, rec)) => {
                // Its revocation id, never the token.
                audit::best_effort(
                    &AppPaths::current(),
                    "token",
                    by,
                    vec![
                        ("revocation", json!(rec.revocation)),
                        ("subject", json!(rec.subject)),
                        ("scopes", json!(rec.scopes.iter().map(access::format_scope).collect::<Vec<_>>())),
                        ("expiresAt", json!(rec.expires_at)),
                    ],
                );
                entry.result = Some("token made".into());
                json_reply(
                    200,
                    &json!({ "token": token, "id": rec.id, "subject": rec.subject, "scopes": rec.scopes.iter().map(access::format_scope).collect::<Vec<_>>(), "expiresAt": rec.expires_at }),
                )
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/spaces/bind" && method == "POST" {
        // Ties a space made under a name to the entity it's about, signed as the owner and the
        // curator; the space's chain decides whether that owner may.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let (Some(space), Some(to)) = (
            body["space"].as_str().and_then(|s| xenolith_core::spaces::SpaceId::parse(s).ok()),
            body["to"].as_str().and_then(|t| xenolith_core::chains::EntityRef::parse(t).ok()).filter(|t| t.is_bound()),
        ) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"space\": \"project:<name>\", \"to\": \"prj_…\"}" }));
        };
        let done = app.signers().and_then(|(context, owner)| xenolith_core::chains::bind(&AppPaths::current(), wiki_dir, &space, to, owner, context, xenolith_core::text::now_ms()));
        audit::best_effort(&AppPaths::current(), "space", by, vec![("space", json!(space.to_string())), ("event", json!("bind")), ("to", body["to"].clone()), ("done", json!(done.is_ok()))]);
        return match done {
            Ok(v) => {
                entry.result = Some("space bound".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/sync/grant" && method == "POST" {
        // The grant XenoNet gave this Xenolith (forward(xenolith/sync/2) and key(<its context
        // key>)): kept owner-only; shared mode attaches with it (xenolith_net::shared). Never in
        // the audit chain, which names only that one was kept.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let Some(text) = body["grant"].as_str() else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"grant\": \"xenonet_actor_…\"}" }));
        };
        let Some(engine) = app.sync.get() else {
            return json_reply(409, &json!({ "error": "sync is off until the upgrade from 1.x has run (xenolith upgrade)" }));
        };
        let done = engine.set_grant(text);
        audit::best_effort(&AppPaths::current(), "space", by, vec![("event", json!("xenonet-grant")), ("done", json!(done.is_ok()))]);
        return match done {
            Ok(v) => {
                entry.result = Some("grant kept".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(400, &json!({ "error": e })),
        };
    }
    if path == "/api/spaces/draft" && method == "POST" {
        // The next entry of a space this Xenolith curates, for a device of the person to sign with
        // their presence (XenoNet's window): a move from the owner key to the person, signed with
        // the owner key here, or a share into a network. Nothing is appended until `sequence`.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let space = body["space"].as_str().and_then(|s| xenolith_core::spaces::SpaceId::parse(s).ok());
        let level = body["level"].as_str().map_or(Some(xenolith_core::chains::Level::Read), xenolith_core::chains::Level::parse);
        let draft = match (body["moveOwner"].as_str(), body["shareNetwork"].as_str(), level) {
            (Some(to), None, _) => Some(xenolith_core::chains::Draft::MoveOwner { to: to.to_string() }),
            (None, Some(network), Some(level)) => Some(xenolith_core::chains::Draft::ShareNetwork { network: network.to_string(), level }),
            _ => None,
        };
        let (Some(space), Some(draft)) = (space, draft) else {
            return json_reply(
                400,
                &json!({ "error": "Send JSON: {\"space\": \"project:<name>\", \"moveOwner\": \"prs_…\"} or {\"space\": …, \"shareNetwork\": \"net_…\", \"level\": \"read|append|write\"}, with \"personHead\"" }),
            );
        };
        let head = body["personHead"].as_str().map(String::from);
        let done = app.signers().and_then(|(context, owner)| xenolith_core::chains::draft(&AppPaths::current(), &space, &draft, Some(owner), head, context, xenolith_core::text::now_ms()));
        return match done {
            Ok(v) => {
                entry.result = Some("entry drafted".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/spaces/sequence" && method == "POST" {
        // A drafted entry the person's device signed: appended as this Xenolith, the curator, if
        // the space's chain takes it (the device by the person chain XenoNet sent, presence for
        // what widens), then sent to the members.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let (Some(space), true) = (body["space"].as_str().and_then(|s| xenolith_core::spaces::SpaceId::parse(s).ok()), body["entry"].is_object()) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"space\": \"project:<name>\", \"entry\": {…}}" }));
        };
        let done = app.signers().and_then(|(context, _)| xenolith_core::chains::sequence(&AppPaths::current(), wiki_dir, &space, &body["entry"], context));
        audit::best_effort(
            &AppPaths::current(),
            "space",
            by,
            vec![("space", json!(space.to_string())), ("event", json!("sequence")), ("op", body["entry"]["op"].clone()), ("done", json!(done.is_ok()))],
        );
        if let (true, Some(engine)) = (done.is_ok(), app.sync.get()) {
            engine.changed();
        }
        return match done {
            Ok(v) => {
                entry.result = Some("entry appended".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/sync/invite" && method == "POST" {
        // An invite for one Xenolith to join spaces this one curates (xenolith_net::join): the
        // Shares are appended once its code checks, signed as the owner and the curator.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let level = body["level"].as_str().map_or(Some(xenolith_core::chains::Level::Append), xenolith_core::chains::Level::parse);
        let spaces: Option<Vec<xenolith_core::spaces::SpaceId>> =
            body["spaces"].as_array().map(|a| a.iter().filter_map(Value::as_str).filter_map(|s| xenolith_core::spaces::SpaceId::parse(s).ok()).collect());
        let (Some(spaces), Some(level)) = (spaces.filter(|s| !s.is_empty() && s.len() == body["spaces"].as_array().map_or(0, Vec::len)), level) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"spaces\": [\"project:<name>\"], \"level\": \"read|append|write\"}" }));
        };
        let ttl = body["seconds"].as_i64().map_or(xenolith_net::join::TICKET_MS, |s| s.saturating_mul(1000));
        let Some(engine) = app.sync.get() else {
            return json_reply(409, &json!({ "error": "sync is off until the upgrade from 1.x has run (xenolith upgrade)" }));
        };
        let done = app.owner_key().and_then(|k| engine.invite(&spaces, level, k, ttl));
        audit::best_effort(
            &AppPaths::current(),
            "space",
            by,
            vec![("spaces", json!(spaces.iter().map(ToString::to_string).collect::<Vec<_>>())), ("event", json!("invite")), ("level", json!(level.as_str())), ("done", json!(done.is_ok()))],
        );
        return match done {
            Ok(v) => {
                entry.result = Some("invite made".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/sync/join" && method == "POST" {
        // Joins with an invite and its code (xenolith_net::join): follows what the invite offers,
        // once the inviter proved the code and its answer checked.
        let body: Value = read_body(req).ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
        let at: Option<Vec<std::net::SocketAddr>> = body["at"].as_array().map_or(Some(vec![]), |a| a.iter().map(|x| x.as_str().and_then(|x| x.parse().ok())).collect());
        let (Some(invite), Some(code), Some(at)) = (body["invite"].as_str(), body["code"].as_str(), at) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"invite\": \"xlj1_…\", \"code\": \"…\", \"at\": [\"ip:port\"], \"only\": [\"project:<name>\"], \"all\": false}" }));
        };
        let only: Vec<String> = body["only"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let choice = xenolith_net::join::Choice { at, only, all: body["all"].as_bool().unwrap_or(false) };
        let Some(engine) = app.sync.get() else {
            return json_reply(409, &json!({ "error": "sync is off until the upgrade from 1.x has run (xenolith upgrade)" }));
        };
        let done = engine.join(invite, code, &choice);
        let followed: Vec<Value> = done.as_ref().map(|v| v["followed"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
        audit::best_effort(
            &AppPaths::current(),
            "space",
            by,
            vec![("event", json!("join")), ("spaces", json!(followed.iter().map(|f| f["space"].clone()).collect::<Vec<_>>())), ("done", json!(done.is_ok()))],
        );
        return match done {
            Ok(v) => {
                entry.result = Some("joined".into());
                json_reply(200, &v)
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/upgrade/run" && method == "POST" {
        // The upgrade from 1.x (xenolith_core::upgrade): founds and marks the spaces this Xenolith
        // curates and moves 1.x's copies of followed ones aside, each change recorded so
        // `xenolith upgrade --undo` can take it back. Signed as the owner and the curator.
        let paths = AppPaths::current();
        let done = app.signers().and_then(|(context, owner)| xenolith_core::upgrade::run(&paths, wiki_dir, context, owner, xenolith_core::text::now_ms()));
        let changed = done.as_ref().is_ok_and(|r| r.already.is_none());
        audit::best_effort(&paths, "upgrade", by, vec![("event", json!("run")), ("done", json!(done.is_ok())), ("changed", json!(changed))]);
        return match done {
            Ok(r) => {
                entry.result = Some(if changed { "upgrade ran" } else { "upgrade had run" }.into());
                json_reply(200, &r.to_json())
            }
            Err(e) => json_reply(409, &json!({ "error": e })),
        };
    }
    if path == "/api/note" && method == "POST" {
        // A note from the person (the owner key): the only notes besides an undo request whose
        // source may be "user", which the curator's holds and forget requests trust.
        let Some(body) = read_body(req).ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()) else {
            return json_reply(400, &json!({ "error": "Send JSON: {\"title\": \"...\", \"body\": \"...\"?, \"pages\": [\"<slug>\"]?, \"space\": \"<id>\"?}" }));
        };
        let (mut space, mut dir, by_default) = match note_dir(wiki_dir, body["space"].as_str(), by == "cli") {
            Ok(d) => d,
            Err(r) => return r,
        };
        let note = inbox::NoteInput {
            kind: "log".into(),
            source: "user".into(),
            app: if by == "cli" { "cli" } else { "window" }.into(),
            title: body["title"].as_str().unwrap_or("").into(),
            body: body["body"].as_str().unwrap_or("").into(),
            pages: body.get("pages").cloned().unwrap_or(Value::Null),
            ..Default::default()
        };
        let transport = if by == "cli" { "cli" } else { "ui" };
        let mut submitted =
            if by_default { inbox::submit_note_in_held_space(&dir, &note, transport, "", &inbox::By::Owner(by)) } else { inbox::submit_note(&dir, &note, transport, "", &inbox::By::Owner(by)) };
        if by_default && matches!(&submitted, Err(wiki::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound) {
            // The default's folder went away since it was chosen: the note goes to machine:local,
            // and the default is never started.
            space = xenolith_core::spaces::SpaceId::local();
            dir = wiki_dir.to_path_buf();
            submitted = inbox::submit_note(&dir, &note, transport, "", &inbox::By::Owner(by));
        }
        return match submitted {
            Ok(r) => {
                entry.result = Some("note queued".into());
                audit::best_effort(
                    &AppPaths::current(),
                    "write",
                    by,
                    vec![
                        ("space", json!(space.to_string())),
                        ("note", json!(r.id)),
                        ("duplicate", if r.duplicate { json!(true) } else { Value::Null }),
                        ("content", json!(audit::content_hash(&format!("{}\n{}", note.title, note.body)))),
                        ("transport", json!("window")),
                    ],
                );
                json_reply(201, &json!({ "note": r.id, "duplicate": r.duplicate, "space": space.to_string() }))
            }
            Err(wiki::Error::Wiki(m)) => json_reply(400, &json!({ "error": m })),
            Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if (path == "/api/ask" || path == "/api/ask/cancel") && method == "POST" {
        let Some(body) = read_body(req).ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()) else {
            let msg = if path == "/api/ask" { "Send JSON: {\"question\": \"...\", \"parent\": \"<id>\"?}" } else { "Send JSON: {\"id\": \"<id>\"}" };
            return json_reply(400, &json!({ "error": msg }));
        };
        if path == "/api/ask/cancel" {
            let id = body.get("id").and_then(Value::as_str).unwrap_or("");
            if !asks::is_ask_id(id) {
                return json_reply(400, &json!({ "error": "id: the id of a question" }));
            }
            entry.result = Some("ask cancelled".into());
            return match asks::cancel_ask(wiki_dir, id) {
                Ok(Some(r)) => json_reply(200, &r),
                Ok(None) => json_reply(404, &json!({ "error": "No such question" })),
                Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
            };
        }
        let worker = asks::worker_status(wiki_dir);
        if worker.get("running") != Some(&Value::Bool(true)) {
            return json_reply(503, &json!({ "error": "Asking needs the curator, which runs in the Xenolith tray app. Start the tray (Start menu > Xenolith), then ask again.", "worker": worker }));
        }
        let question = body.get("question").and_then(Value::as_str).unwrap_or("");
        return match asks::create_ask(wiki_dir, question, body.get("parent").unwrap_or(&Value::Null)) {
            Ok(id) => {
                entry.result = Some("ask queued".into());
                json_reply(201, &json!({ "id": id, "worker": worker }))
            }
            Err(wiki::Error::Wiki(m)) => json_reply(400, &json!({ "error": m })),
            Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
        };
    }
    if method != "GET" {
        return json_reply(405, &json!({ "error": "Use GET" }));
    }
    match path {
        "/api/ask" => {
            entry.quiet = true;
            let id = param(query, "id").unwrap_or_default();
            if !asks::is_ask_id(&id) {
                return json_reply(400, &json!({ "error": "id: the id of a question" }));
            }
            let after = int_param(param(query, "after"), 0, 0, 100_000) as usize;
            match asks::read_ask(wiki_dir, &id, after, param(query, "thread").as_deref() == Some("1")) {
                Some(Value::Object(mut a)) => {
                    a.insert("worker".into(), asks::worker_status(wiki_dir));
                    json_reply(200, &Value::Object(a))
                }
                _ => json_reply(404, &json!({ "error": "No such question" })),
            }
        }
        "/api/asks" => {
            entry.quiet = true;
            let max = int_param(param(query, "max"), 30, 1, 100) as usize;
            json_reply(200, &json!({ "asks": asks::list_asks(wiki_dir, max), "worker": asks::worker_status(wiki_dir) }))
        }
        "/api/pages" => {
            let mut pages = wiki::list_pages(wiki_dir).unwrap_or_default();
            pages.sort_by_key(|p| std::cmp::Reverse(p.time));
            json_reply(200, &json!({ "pages": pages.iter().map(page_summary).collect::<Vec<_>>() }))
        }
        "/api/page" => {
            let slug = param(query, "slug").unwrap_or_default();
            if !SLUG_RE.is_match(&slug) {
                return json_reply(400, &json!({ "error": "slug: lowercase letters, digits and hyphens" }));
            }
            match page_detail(wiki_dir, &slug) {
                Some(p) => json_reply(200, &p),
                None => json_reply(404, &json!({ "error": format!("No page \"{slug}\"") })),
            }
        }
        "/api/search" => {
            let q = take_chars(&param(query, "q").unwrap_or_default(), 200);
            let scope = param(query, "scope").filter(|s| ["all", "pages", "log", "notes"].contains(&s.as_str())).unwrap_or_else(|| "all".into());
            let limit = int_param(param(query, "limit"), 20, 1, 50);
            let date = |k: &str| param(query, k).filter(|d| DATE_RE.is_match(d));
            let filters = xenolith_core::search::Filters { since: date("since"), until: date("until"), app: param(query, "app").filter(|a| !a.trim().is_empty()) };
            let results: Vec<Value> =
                if q.trim().is_empty() { vec![] } else { xenolith_core::search::search(wiki_dir, &q, &scope, limit, &filters).unwrap_or_default().iter().map(hit_json).collect() };
            json_reply(200, &json!({ "query": q, "terms": wiki::tokenize(&q), "results": results }))
        }
        "/api/reflection" => json_reply(200, &xenolith_core::reflection::report(&AppPaths::current(), wiki_dir, param(query, "session"))),
        "/api/worker-projects" => json_reply(200, &json!({"projects":xenolith_core::spaces::list(wiki_dir).iter().filter(|s|s.kind=="project").map(ToString::to_string).collect::<Vec<_>>()})),
        "/api/activity" => {
            let days = int_param(param(query, "days"), 14, 1, 90);
            let max = int_param(param(query, "max"), 200, 1, 1000) as usize;
            json_reply(200, &json!({ "days": log_days(wiki_dir, days, max) }))
        }
        "/api/log" => {
            let date = param(query, "date").unwrap_or_default();
            if !DATE_RE.is_match(&date) {
                return json_reply(400, &json!({ "error": "date: YYYY-MM-DD" }));
            }
            match wiki::read_log_day(wiki_dir, &date) {
                Some(text) => json_reply(200, &json!({ "date": date, "entries": parse_log_day(&date, &text) })),
                None => json_reply(404, &json!({ "error": format!("No log for {date}") })),
            }
        }
        "/api/held" => {
            let dir = match held_dir(wiki_dir, param(query, "space").as_deref()) {
                Ok(d) => d,
                Err(r) => return r,
            };
            let wiki_dir = &dir;
            json_reply(
                200,
                &json!({
                    "changes": held::list(wiki_dir),
                    "forget": xenolith_core::forget::requests(wiki_dir, Some(&xenolith_core::paths::AppPaths::current().log_dir)),
                    "approvals": xenolith_core::settings::approvals(wiki_dir).as_str(),
                    "approvalsProblem": xenolith_core::settings::approvals_and_problem(wiki_dir).1,
                    "auto": held::recent_auto(wiki_dir, 7),
                }),
            )
        }
        "/api/settings" => {
            let (approvals, problem) = xenolith_core::settings::approvals_and_problem(wiki_dir);
            json_reply(200, &json!({ "approvals": approvals.as_str(), "problem": problem, "cleanup": cleanup_status(st, wiki_dir) }))
        }
        "/api/models" => json_reply(200, &xenolith_core::models::overview(wiki_dir, &st.config)),
        "/api/cleanup-preview" => {
            // What a schedule means before it is saved: in words, and its next three times.
            match xenolith_core::settings::CleanupSchedule::parse(&param(query, "schedule").unwrap_or_default()) {
                Ok(c) => {
                    let mut at = chrono::Local::now();
                    let mut next = vec![];
                    while let Some(t) = c.cron().and_then(|cron| cron.next(&at)).filter(|_| next.len() < 3) {
                        next.push(local_iso(&t));
                        at = t;
                    }
                    json_reply(200, &json!({ "schedule": c.as_str(), "description": c.describe(), "next": next }))
                }
                Err(why) => json_reply(400, &json!({ "error": why })),
            }
        }
        "/api/note" => {
            let id = param(query, "id").unwrap_or_default();
            if !inbox::is_note_id(&id) {
                return json_reply(400, &json!({ "error": "id: a note id" }));
            }
            let wiki_dir = &match held_dir(wiki_dir, param(query, "space").as_deref()) {
                Ok(d) => d,
                Err(r) => return r,
            };
            match inbox::read_note(wiki_dir, &id) {
                Ok((rel, text)) => {
                    let (status, file) = text.split_once("\n\n").unwrap_or(("", &text));
                    let (meta, body) = xenolith_core::frontmatter::parse(file);
                    json_reply(
                        200,
                        &json!({
                            "id": id, "rel": rel, "status": status, "filed": rel.starts_with(".curator/"),
                            "app": meta.str("app"), "title": meta.str("title"), "submitted": meta.str("submitted"), "kind": meta.str("kind"),
                            "source": inbox::trusted_source(&meta.str("source"), &meta.str("by")), "by": meta.str("by"), "body": body.trim(),
                        }),
                    )
                }
                Err(wiki::Error::Wiki(m)) => json_reply(404, &json!({ "error": m })),
                Err(e) => json_reply(500, &json!({ "error": e.to_string() })),
            }
        }
        "/api/inbox" => {
            let wiki_dir = &match held_dir(wiki_dir, param(query, "space").as_deref()) {
                Ok(d) => d,
                Err(r) => return r,
            };
            let notes: Vec<Value> = inbox::list_notes(wiki_dir)
                .unwrap_or_default()
                .iter()
                .map(|n| {
                    json!({
                        "id": n.id, "app": n.app, "kind": n.kind, "title": n.title, "body": n.body, "submitted": n.submitted,
                        "pages": n.pages, "tags": n.tags, "status": n.status, "attempts": n.attempts, "lastError": n.last_error,
                    })
                })
                .collect();
            json_reply(200, &json!({ "notes": notes, "paused": inbox::is_paused(wiki_dir) }))
        }
        _ => {
            let _ = (collate_cmp("", ""), Map::<String, Value>::new());
            json_reply(404, &json!({ "error": "Not found" }))
        }
    }
}
