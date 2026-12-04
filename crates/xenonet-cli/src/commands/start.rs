//! xenonet start (docs/guide/network.md, "Starting sessions"): a new
//! Claude Code, Codex or Grok Build session, here or on another machine of
//! the network, with a first prompt, through the local service's
//! /api/start. It's yours: the service refuses it from under an agent,
//! which asks with the xenonet MCP server's start_session tool instead.

use crate::args::Flags;
use crate::js::{str, t};
use crate::out::{c, json, print, Done, Fail};
use crate::reach::need;
use serde_json::{json, Map, Value};

pub const HELP: &str = include_str!("help/start.txt");

pub fn run(args: &[String], flags: &Flags) -> Done {
    let prompt = args.join(" ");
    if prompt.trim().is_empty() {
        return Err(Fail::new("say what the new session should do: xenonet start [--on <machine>] \"<prompt>\"", 2));
    }
    let mut body = Map::new();
    body.insert("prompt".into(), json!(prompt));
    for (flag, key) in [("on", "machine"), ("in", "folder"), ("app", "app"), ("mode", "mode"), ("network", "network")] {
        if let Some(v) = flags.text(flag) {
            body.insert(key.into(), json!(v));
        }
    }
    // How confined the run is: --confine off, vendor or cell, and --allow
    // for the domains vendor may reach (comma-separated; none by default).
    // --sandbox says vendor and --no-sandbox says off. Left out, the service
    // decides: vendor with no domains, or off with words where the app has
    // no sandbox to drive on that machine.
    let older = if flags.is_true("sandbox") {
        Some("vendor")
    } else if flags.is_false("sandbox") {
        Some("off")
    } else {
        None
    };
    let level = flags.text("confine");
    if let Some(l) = &level {
        if !["off", "vendor", "cell"].contains(&l.as_str()) {
            return Err(Fail::new(format!("--confine is off, vendor or cell, not {l}"), 2));
        }
    }
    match (level.as_deref(), older) {
        (Some(a), Some(b)) if a != b => {
            return Err(Fail::new(format!("--confine {a} and {} say different things: use --confine alone", if b == "vendor" { "--sandbox" } else { "--no-sandbox" }), 2))
        }
        (Some(l), _) | (None, Some(l)) => {
            body.insert("confine".into(), json!(l));
        }
        (None, None) => {}
    }
    if let Some(d) = flags.text("allow") {
        let domains: Vec<&str> = d.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
        body.insert("domains".into(), json!(domains));
    }
    let s = need(flags)?;
    let v: Value = s.request("POST", "/api/start", Some(&Value::Object(body)), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    if str(&v, "state") == Some("sent") {
        print(format!("{} sent to {}: XenoNet says here when it starts, or why it didn't, and again when it ends", c::green("✓"), t(&v, "host")));
        return Ok(0);
    }
    let sandboxed =
        v.get("sandbox").and_then(|s| s.get("words")).and_then(Value::as_str).or_else(|| v.get("unconfined").and_then(Value::as_str)).map(|w| format!(". {w}")).unwrap_or_default();
    let session = str(&v, "session").map_or_else(|| "a Codex session (its id comes when Codex names it)".to_string(), str::to_string);
    print(format!("{} started {session} in {}, pid {}{sandboxed}", c::green("✓"), t(&v, "folder"), t(&v, "pid")));
    Ok(0)
}
