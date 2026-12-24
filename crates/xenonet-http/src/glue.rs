//! What server/index.js does when its cores say something: each event to
//! the pages, and the notifications the desktop app shows. A core in Rust
//! is given an emitter whose events reach `event` through the service's
//! sink (xenonet-api's EventSink), as the JS cores' emitters are listened
//! to.

use crate::ctx::Ctx;
use serde_json::{json, Value};
use xenonet_api::wire::EventSink;
use xenonet_os::sync::Locked;

// Who an event is from is xenonet-api's, which the drivers name it with.
pub use xenonet_api::From;

/// The service as the drivers reach it (crates/xenonet-wire-*): their
/// events and their log lines.
impl EventSink for Ctx {
    fn event(&self, from: From, name: &str, data: Value) {
        event(self, from, name, data);
    }

    fn log(&self, level: &str, code: &str, message: &str) {
        Ctx::log(self, level, code, message, None, None);
    }

    fn broadcast(&self, event: &str, data: &Value) {
        Ctx::broadcast(self, event, data);
    }
}

fn first_upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The first `n` UTF-16 units of a string, as JS's slice(0, n) takes them.
fn cut(s: &str, n: usize) -> String {
    xenonet_text::utf16::whole_head(s, n).to_string()
}

pub fn event(ctx: &Ctx, from: From, name: &str, data: Value) {
    let cores = &ctx.cores;
    match (from, name) {
        (From::State, "pulse" | "activity" | "tokens") => ctx.broadcast(name, &data),
        (From::State, "refusal") => refusal(ctx, data),
        (From::State, "graph") => {
            ctx.broadcast("graph", &data);
            if let Some(a) = &cores.actors {
                a.refresh();
            }
        }
        (From::State, "live") => ctx.broadcast("live", &data),
        (From::Engine, "message") => {
            ctx.broadcast("agent-message", &data);
            // A message an actor sent becomes its said event, never its text.
            if let Some(a) = &cores.actors {
                a.said(&data);
            }
        }
        // What another host said of a message sent there: stored, held,
        // delivered, seen or refused.
        (From::Engine, "receipt") => ctx.broadcast("message-receipt", &data),
        // A start you asked for: started, refused, or ended.
        (From::Engine, "start") => ctx.broadcast("start", &data),
        // The network or another machine's agents changed: only that they
        // did, since a page reads them with its key.
        (From::Engine, "net") => ctx.broadcast("net", &data),
        // A copy of a session XenoNet forked to answer a message.
        (From::Engine, "fork") => ctx.broadcast("fork", &data),
        // The intents changed: one made, given, reported on or ended.
        (From::Engine, "intents") => ctx.broadcast("intents", &data),
        // A run's permission prompt waits for you, here or on another
        // machine; and its end.
        (From::Engine, "ask") => {
            ctx.broadcast("ask", &data);
            if !ctx.config.demo {
                ctx.notify_desktop(json!({ "type": "notify", "key": format!("ask:{}", js(&data["id"])), "title": format!("{} wants to run {}", js(&data["title"]), js(&data["tool"])), "body": "Allow or Deny it in Needs you." }));
            }
        }
        (From::Engine, "ask-done") => ctx.broadcast("ask-done", &data),
        // Claude Code on a machine needs a sign-in for XenoNet's runs.
        (From::Engine, "sign-in") => {
            ctx.broadcast("sign-in", &data);
            if !ctx.config.demo {
                ctx.notify_desktop(json!({ "type": "notify", "key": format!("sign-in:{}", js(&data["host"])), "title": js(&data["words"]), "body": js(&data["fix"]) }));
            }
        }
        // A run for others changed agent instruction files in a folder, and
        // XenoNet put them back (or couldn't): fixed words, a toast and a
        // notification.
        (From::Engine, "instructions") => {
            ctx.broadcast("instructions", &data);
            if !ctx.config.demo {
                ctx.notify_desktop(json!({ "type": "notify", "key": "instructions", "title": "Agent instruction files were changed", "body": js(&data["words"]) }));
            }
        }
        (From::Delivery, "delivery") => ctx.broadcast("delivery", &data),
        (From::Delivery, "error") => eprintln!("[xenonet] delivery: {}", xenonet_text::text::display(&data["message"])),
        // A message for an actor nothing can wake: a notification for you.
        (From::Delivery, "notify") => {
            if ctx.config.demo {
                return;
            }
            let (agent, title, from) = (js(&data["agent"]), js(&data["title"]), js(&data["from"]));
            ctx.notify_desktop(json!({ "type": "notify", "key": format!("delivery:{agent}"), "id": agent, "title": "A message wasn't picked up", "subtitle": title, "body": format!("{from}'s message to {title} is still waiting: the session hasn't started a turn in a minute.") }));
        }
        (From::Actors, "actors") => ctx.broadcast("actors", &data),
        (From::Actors, "event") => ctx.broadcast("actor-event", &data),
        (From::Registration, "requests") => ctx.broadcast("actor-requests", &data),
        // A registration waiting for you: a notification, which opens the
        // Actors panel. The demo stays quiet.
        (From::Registration, "asked") => {
            if !ctx.config.demo {
                ctx.notify_desktop(json!({ "type": "notify", "key": "actor-request", "command": "actors", "title": "An actor asks to join XenoNet", "subtitle": format!("\"{}\" waits for you to allow it", js(&data["name"])), "body": "Allow or deny it in XenoNet's Actors panel." }));
            }
        }
        // A session asked for an actor's gateway token: whose, never a token.
        (From::Registration, "asked-gateway") => {
            if !ctx.config.demo {
                ctx.notify_desktop(json!({ "type": "notify", "key": format!("gateway-ask:{}", js(&data["actor"])), "command": "actors", "title": "A session asks for a gateway token", "subtitle": format!("For {}'s app", js(&data["name"])), "body": "Allow it in XenoNet's Actors panel. The token is made there and shown masked." }));
            }
        }
        // How many messages wait, never who sent them or what they say.
        (From::Wakes, "mail") => {
            if ctx.config.demo {
                return;
            }
            let name = js(&data["name"]);
            let unread = data["unread"].as_f64().unwrap_or(0.0);
            let n = if unread == 1.0 { "a message".to_string() } else { format!("{} messages", xenonet_text::json::number_string(unread)) };
            ctx.notify_desktop(json!({ "type": "notify", "key": format!("actor-mail:{}", js(&data["actor"])), "command": "actors", "title": format!("{name} has {n} waiting"), "subtitle": format!("Nothing can wake {name}, so it reads them when it next checks"), "body": "Ask it to check its XenoNet inbox, or set up a wake in the Actors panel." }));
        }
        // The window reads how they stand with its key; this says only that
        // it changed.
        (From::Tunnels, "changed") => ctx.broadcast("assistant", &json!({ "at": xenonet_text::json::number(ctx.now()) })),
        (From::Doctor, "result") => ctx.broadcast("doctor", &data),
        (From::Doctor, "problems") => {
            let fresh = data.as_array().cloned().unwrap_or_default();
            notify_doctor(ctx, &fresh);
            // Each new problem goes in the log too, so a failed check is
            // still there to read after the next run passes.
            for p in &fresh {
                let level = if p["status"] == "fail" { "error" } else { "warn" };
                let msg = format!("{}: {}", js(&p["title"]), js(&p["detail"]));
                ctx.log(level, &format!("doctor.{}", js(&p["id"])), &msg, None, p["fix"].as_str());
            }
        }
        _ => {}
    }
}

fn js(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        v => xenonet_text::text::display(v),
    }
}

/// New problems the doctor found, as a notification that opens it.
pub fn notify_doctor(ctx: &Ctx, fresh: &[Value]) {
    if ctx.config.demo || fresh.is_empty() {
        return;
    }
    let worst = fresh.iter().find(|r| r["status"] == "fail").unwrap_or(&fresh[0]);
    let title = if fresh.len() == 1 { "XenoNet found a problem".to_string() } else { format!("XenoNet found {} problems", fresh.len()) };
    let detail = first_upper(&js(&worst["detail"]));
    ctx.notify_desktop(json!({
        "type": "notify",
        "key": "doctor",
        "command": "doctor",
        "title": title,
        "subtitle": cut(&format!("{}: {detail}", js(&worst["group"])), 120),
        "body": worst.get("fix").filter(|f| !f.is_null()).cloned().unwrap_or(json!("Open XenoNet's doctor for the details.")),
    }));
}

// Every provider refusal XenoNet sees, kept; a new one seen live is a line
// in the log and, a few an hour at most, a notification.
fn refusal(ctx: &Ctx, ev: Value) {
    let rec = match ctx.cores.refusals.record(&ev["signal"], &ev) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) if e.is_pending() => return,
        Err(e) => {
            ctx.log("warn", "refusals.record", &format!("couldn't keep a refusal: {}", e.message), None, None);
            return;
        }
    };
    if !xenonet_text::text::truthy(ev.get("live")) {
        return;
    }
    let session = js(&ev["sessionId"]);
    let category = rec["signal"]["category"].as_str().map(|c| format!(" ({c})")).unwrap_or_default();
    ctx.log("info", "refusals.seen", &format!("{} {}{category} in {session}", js(&rec["provider"]), js(&rec["kind"])), None, None);
    ctx.broadcast("refusal", &json!({ "id": rec["id"], "at": rec["at"], "provider": rec["provider"], "kind": rec["kind"], "category": rec["signal"]["category"], "session": ev["sessionId"], "context": xenonet_text::text::truthy(rec.get("context")) }));
    let t = ctx.now();
    let mut notes = ctx.refusal_notes.locked();
    notes.at.retain(|x| t - x < 3600e3);
    let last = notes.by_session.get(&session).copied().unwrap_or(0.0);
    if ctx.config.demo || rec["kind"] != "refusal" || notes.at.len() >= 6 || t - last < 10.0 * 60e3 {
        return;
    }
    notes.at.push(t);
    notes.by_session.insert(session.clone(), t);
    drop(notes);
    let node = ctx.cores.state.node(&session).ok().flatten();
    let title = node.as_ref().and_then(|n| n.get("title")).and_then(Value::as_str).map_or_else(|| session.clone(), str::to_string);
    let provider = if rec["provider"] == "openai" { "OpenAI" } else { "Anthropic" };
    let body = rec["signal"]["explanation"].as_str().or_else(|| rec["signal"]["category"].as_str()).unwrap_or("XenoNet kept a record of it.");
    ctx.notify_desktop(json!({ "type": "notify", "key": format!("refusal:{session}"), "id": session, "title": format!("{provider} refused a turn"), "subtitle": cut(&title, 80), "body": cut(body, 160) }));
}
