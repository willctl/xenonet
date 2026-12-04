//! What a caller that isn't the window is never shown of a guest's reach.
//!
//! A session or an actor that a network not shown everything reached is
//! marked. Whatever it wrote, was told or is doing may be what a guest
//! led it to, so every answer to a caller that isn't XenoNet's window has
//! it replaced, whatever the route (`scrub`), and a read that names a
//! marked session is refused (`names_marked`). New routes are covered
//! because this runs on every reply, not on a list of routes.

use super::rules::GUEST_TITLE;
use crate::ctx::Ctx;
use crate::http::{Reply, ReplyBody, Req};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Keys whose strings are what a session is, not what it said: kept.
const KEPT: [&str; 21] = [
    "id",
    "kind",
    "app",
    "state",
    "host",
    "machine",
    "projectKey",
    "projectId",
    "node",
    "sessionId",
    "nodeId",
    "session",
    "agent",
    "root",
    "cwd",
    "schema",
    "at",
    "ts",
    "lastActive",
    "updatedAt",
    "pid",
];
/// The words a `status` may hold and stay: what a session is doing, not
/// what an actor wrote on its status line.
const STATUSES: [&str; 18] =
    ["idle", "running", "working", "waiting", "stuck", "active", "ended", "ok", "done", "error", "online", "offline", "away", "live", "failed", "started", "refused", "needs-you"];
/// Keys that say whose a record is.
const OWNER: [&str; 12] = ["id", "sessionId", "nodeId", "session", "agent", "actor", "sender", "target", "to", "a", "b", "by"];
/// Keys whose lists or counts are what a session touched: emptied.
const TOUCHED: [&str; 6] = ["edits", "editing", "claims", "files", "paths", "turns"];

/// Whether `id` is a marked session of this machine, asked once.
fn marked(ctx: &Ctx, memo: &mut HashMap<String, bool>, id: &str) -> bool {
    if !(ctx.cores.apps.is_session_id(id) || id.starts_with("actor:") || id.starts_with("agt_")) {
        return false;
    }
    *memo.entry(id.to_string()).or_insert_with(|| {
        let local = if id.starts_with("agt_") { ctx.cores.engine.session_of_agent(id).ok().flatten() } else { None };
        ctx.cores.engine.marked(local.as_deref().unwrap_or(id))
    })
}

/// Whether the caller is XenoNet's own window or tray, who read it all.
pub fn is_the_person(req: &Req) -> bool {
    req.by.window || req.by.tray
}

/// Replaces, in a reply's JSON, what each marked session says about itself
/// with fixed words, and drops what a guest's message said.
pub fn scrub(ctx: &Ctx, v: &mut Value) {
    let mut memo = HashMap::new();
    scrub_with(&mut |id| marked(ctx, &mut memo, id), v);
}

/// `scrub`, for whatever says which ids are marked.
pub fn scrub_with(is_marked: &mut dyn FnMut(&str) -> bool, v: &mut Value) {
    fn walk(is_marked: &mut dyn FnMut(&str) -> bool, v: &mut Value) {
        match v {
            Value::Array(items) => {
                items.retain(|i| i["guest"] != json!(true));
                for i in items.iter_mut() {
                    walk(is_marked, i);
                }
            }
            Value::Object(o) => {
                let owned = OWNER.iter().filter_map(|k| o.get(*k).and_then(Value::as_str)).any(&mut *is_marked);
                let from = o.get("from").and_then(|f| f.as_str().map(str::to_string).or_else(|| f["id"].as_str().map(str::to_string)));
                if owned || o.get("marked") == Some(&json!(true)) || o.get("guest") == Some(&json!(true)) || from.as_deref().is_some_and(&mut *is_marked) {
                    for (k, val) in o.iter_mut() {
                        if TOUCHED.contains(&k.as_str()) {
                            *val = if val.is_number() { json!(0) } else { json!([]) };
                        } else if k == "status" {
                            if !val.as_str().is_some_and(|w| STATUSES.contains(&w)) && !val.is_null() {
                                blank(val);
                            }
                        } else if !KEPT.contains(&k.as_str()) {
                            blank(val);
                        }
                    }
                    o.insert("branch".into(), Value::Null);
                    return;
                }
                for val in o.values_mut() {
                    walk(is_marked, val);
                }
            }
            _ => {}
        }
    }
    /// Every string below becomes the fixed words, and a count stays.
    fn blank(v: &mut Value) {
        match v {
            Value::String(s) => *s = GUEST_TITLE.to_string(),
            Value::Array(a) => a.iter_mut().for_each(blank),
            Value::Object(o) => o.iter_mut().filter(|(k, _)| !KEPT.contains(&k.as_str())).for_each(|(_, x)| blank(x)),
            _ => {}
        }
    }
    walk(is_marked, v);
}

/// The reply a caller that isn't the window gets: its JSON scrubbed. A
/// stream is never one of theirs (its row is the window's).
pub fn reply_for(ctx: &Ctx, req: &Req, mut reply: Reply) -> Reply {
    if is_the_person(req) {
        return reply;
    }
    if let ReplyBody::Full(b) = &reply.body {
        if let Ok(mut v) = xenonet_text::json::parse(&String::from_utf8_lossy(b)) {
            scrub(ctx, &mut v);
            let at = reply.headers.iter().position(|(k, _)| k.eq_ignore_ascii_case("content-length"));
            let data = xenonet_text::json::stringify(&v, 0).into_bytes();
            if let Some(i) = at {
                reply.headers[i].1 = data.len().to_string();
            }
            reply.body = ReplyBody::Full(data.into());
        } else if !b.is_empty() && !req.path.starts_with("/api/svc/") && !reply.header("content-type").is_some_and(|c| c.starts_with("text/html")) {
            // Not JSON, so not scrubbed: only XenoNet's own pages go, and a
            // published service's answer (`/api/svc/`), which is that service's
            // own and not XenoNet's state.
            reply.body = ReplyBody::Full(Vec::new().into());
            if let Some(i) = reply.headers.iter().position(|(k, _)| k.eq_ignore_ascii_case("content-length")) {
                reply.headers[i].1 = "0".into();
            }
        }
    }
    reply
}

/// Whether a read names a marked session (in its path or its query): such
/// a read is the window's.
pub fn names_marked(ctx: &Ctx, req: &Req) -> bool {
    if req.method != "GET" || is_the_person(req) {
        return false;
    }
    let mut memo = HashMap::new();
    let segs = req.path.split('/').filter_map(super::decode_uri_component);
    let query = ["nodeId", "id", "session", "sessionId", "a", "b", "agent"].iter().filter_map(|k| req.param(k).map(str::to_string));
    segs.chain(query).any(|s| marked(ctx, &mut memo, &s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_actors_status_line_and_what_it_owns_are_blanked_and_a_guest_object_with_it() {
        let mut v = json!({
            "actors": [
                { "id": "actor:wren", "status": "SNTL7Q status", "name": "SNTL7Q name" },
                { "id": "actor:plain", "status": "reviewing the diff", "name": "Plain" }
            ],
            "events": [
                { "actor": "actor:wren", "detail": "SNTL7Q detail", "kind": "status" },
                { "sender": "claude:m", "text": "SNTL7Q text" },
                { "target": "claude:m", "note": "SNTL7Q note" },
                { "to": "claude:m", "body": "SNTL7Q body" },
                { "a": "claude:m", "b": "claude:p", "files": ["SNTL7Q.ts"], "note": "SNTL7Q collision" },
                { "by": "claude:m", "note": "SNTL7Q by" }
            ],
            "box": { "guest": true, "text": "SNTL7Q guest object", "id": "x" },
            "session": { "id": "claude:m", "status": "running", "lastMessage": "SNTL7Q last" }
        });
        scrub_with(&mut |id| matches!(id, "actor:wren" | "claude:m"), &mut v);
        let out = v.to_string();
        assert!(!out.contains("SNTL7Q"), "{out}");
        assert!(out.contains("reviewing the diff") && out.contains("Plain"), "an unmarked actor's status stays: {out}");
        assert_eq!(v["session"]["status"], "running", "an enum status of a marked session stays");
    }
}
