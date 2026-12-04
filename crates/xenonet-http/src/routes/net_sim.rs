//! A network across machines, made up, for XenoNet Dev
//! (docs/design/network.md; POST /api/dev/simulate with the net-… kinds).
//! It's a network/state/v1 and the other hosts' agents, so the console's
//! Network panel, Add a machine, the attention strip and the message box
//! can be checked without a second machine. It lives in memory, for the
//! service that made it, and `clear` ends it.
//!
//! While a simulation runs, and only then, this answers for it:
//!
//! - GET /api/net/state, through the core's route (routes/net.rs), which
//!   asks `simulated_net_state` first;
//! - the network's writes from the window (invite, replace, remove,
//!   settings, create, join, leave), on the simulated state;
//! - GET /api/engine/state and GET /api/engine/agents, with the simulated
//!   hosts' agents after this machine's own;
//! - POST /api/actors/you/message to a simulated host's agent, which is
//!   held for it while its host is away;
//! - the person's devices in the state, and revoking one from the window
//!   (POST /api/net/devices/revoke);
//! - a member's feed a fork froze (net-frozen), and unfreezing it from the
//!   window (POST /api/net/feeds/unfreeze);
//! - the services this machine publishes (GET /api/net/svc, and from the
//!   window POST /api/net/svc/publish and svc/unpublish);
//! - GET /api/system?hosts=1, with a made-up reading for each other host,
//!   each its own machine, so the Machines panel's sums aren't this one
//!   counted again;
//! - the window's reads of a simulated host's session (its transcript and
//!   stats), answered with one of this machine's own sessions' as a stand-in,
//!   the way a window read over svc/2 answers, unless its host shares titles
//!   only.
//!
//! With nothing simulated, every one of these is the real route's.

use crate::borrowed::random_uuid;
use crate::cores::CoreError;
use crate::ctx::Ctx;
use crate::http::{Body, Reply, Req};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use xenonet_model::ids::is_host_id;
use xenonet_os::sync::Locked;

/// The simulations, for the console tools' list.
pub const KINDS: [&str; 9] = ["net-none", "net-founder", "net-member", "net-away", "net-invite", "net-mismatch", "net-remote-waiting", "net-approval", "net-frozen"];

const NETWORK_ID: &str = "net_5d1e0c7a9b3f4e2d8c6a1b0f9e7d3c25";
const ROSTER_HEAD: &str = "c2ltdWxhdGVkLXJvc3Rlci1oZWFkLTA0";
const PROPOSAL_ID: &str = "c2ltdWxhdGVkLWFkZC1kZW4tYXMtd2luZG93";
const PERSON_ID: &str = "prs_simulatedpersonofthehomenetwork2";
/// laptop's machine signing key, as a frozen feed names its author.
const LAPTOP_SIGNING: &str = "xns1_simulatedlaptopsigningkeysofhome";
const INVITE_MS: f64 = 10.0 * 60e3;
const MAX_INVITES: usize = 5;
const MAX_TEXT: usize = 16000;
const MINUTE: f64 = 60e3;

struct Sim {
    state: Value,
    agents: Vec<Value>,
    /// Made-up permission prompts of runs on the other machines.
    asks: Vec<Value>,
    /// The services this machine publishes, as `xenonet svc list` has them.
    services: Vec<Value>,
    /// The other networks this machine is in (variant "networks"), as
    /// `networks` lists them after the first.
    others: Vec<Value>,
    /// The relays this machine adds of its own.
    own: Vec<String>,
    /// Xenolith's ask for a grant and the grants given (variant
    /// "xenolith"), as GET /api/net/forwards lists them.
    context: Value,
    /// The other machines share titles only (variant "titles-only").
    titles_only: bool,
    /// How many new network keys this machine was given.
    rekeys: u32,
}

/// A made-up context key's id for the simulated Xenolith.
const LITH_KEY: &str = "xns1_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LITH_ALPN: &str = "xenolith/sync/2";

// What the simulated Xenolith asked: a grant for its key, a minute ago.
fn made_up_context(variant: Option<&str>, now: f64) -> Value {
    let asks = if variant == Some("xenolith") { json!([{ "alpn": LITH_ALPN, "key": LITH_KEY, "actor": "xenolith", "at": now - 60e3 }]) } else { json!([]) };
    json!({ "forwardable": [LITH_ALPN], "socket": null, "forwards": [], "asks": asks, "grants": [], "spaces": [] })
}

// The space the simulated Xenolith curates once it's granted: atlas, the
// standalone owner key's until you make it yours.
fn made_up_space() -> Value {
    json!({ "id": "spc_simulatedatlasspace0000000000", "address": "project:atlas", "about": "name:project:atlas", "owner": format!("key:{LITH_KEY}"), "weaker": true, "networks": [] })
}

// The simulated person's id.
fn served_person(state: &Value) -> String {
    state["person"]["id"].as_str().unwrap_or("prs_simulated").to_string()
}

// The simulated forwards as GET lists them: each space with its offers, as
// the service makes them (compose/context.rs) for these networks.
fn with_offers(sim: &Sim) -> Value {
    let mine: Vec<Value> = served(sim)["networks"].as_array().into_iter().flatten().map(|n| n["id"].clone()).collect();
    let mut out = sim.context.clone();
    if let Some(spaces) = out["spaces"].as_array_mut() {
        for s in spaces {
            let shared: Vec<Value> = s["networks"].as_array().into_iter().flatten().map(|n| n["network"].clone()).collect();
            let offers: Vec<Value> = if s["weaker"] == true {
                vec![json!({ "op": "moveOwner" })]
            } else {
                let share = mine.iter().filter(|n| !shared.contains(n)).map(|n| json!({ "op": "shareNetwork", "network": n, "level": "append", "fromProject": false }));
                let unshare = shared.iter().map(|n| json!({ "op": "unshareNetwork", "network": n, "narrowed": false }));
                share.chain(unshare).collect()
            };
            s["offers"] = Value::Array(offers);
        }
    }
    out
}

/// The state as a simulation serves it: every network in `networks`, the
/// first being the one at the top, and how the relays stand.
fn served(sim: &Sim) -> Value {
    let mut out = sim.state.clone();
    let s = &sim.state;
    let mut nets = Vec::new();
    if s["network"].is_object() {
        let mut first =
            json!({ "id": s["network"]["id"], "name": s["network"]["name"], "host": s["self"]["id"], "relays": [], "mailboxes": [], "sharing": "all", "inContact": true });
        for k in [
            "self",
            "link",
            "hosts",
            "invites",
            "rosterHead",
            "rosterMismatch",
            "frozen",
            "titlesOnly",
            "shareLoad",
            "start",
            "wake",
            "proposals",
            "relays",
            "mailboxes",
            "sharing",
        ] {
            if let Some(v) = s.get(k) {
                first[k] = v.clone();
            }
        }
        nets.push(first);
        nets.extend(sim.others.iter().cloned());
    }
    let lists: Vec<Vec<Value>> = nets.iter().map(|n| n["relays"].as_array().cloned().unwrap_or_default()).collect();
    let every: Vec<Value> = lists.first().map(|f| f.iter().filter(|u| lists.iter().all(|l| l.contains(u))).cloned().collect()).unwrap_or_default();
    let direct: Vec<Value> =
        nets.iter().filter(|n| !n["relays"].as_array().is_some_and(|l| l.iter().any(|u| every.contains(u) || sim.own.iter().any(|o| u == o)))).map(|n| n["id"].clone()).collect();
    out["networks"] = Value::Array(nets);
    out["relaysHere"] = json!({ "url": every.first(), "every": every, "own": sim.own, "choose": [], "directOnly": direct });
    out
}

/// A second network this machine is in, for variant "networks": work, a
/// machine there it alone shares with you, and nothing shared into it yet.
/// For "networks-shared", laptop is in work too: a machine in both.
fn other_network(state: &Value, with_laptop: bool) -> Value {
    let me = state["self"]["id"].as_str().unwrap_or("studio");
    let mut mine = state["hosts"].as_array().and_then(|h| h.iter().find(|x| x["self"] == json!(true)).cloned()).unwrap_or_else(|| json!({ "id": me }));
    mine["founder"] = json!(false);
    let mut lab = mine.clone();
    for (k, v) in [
        ("id", json!("lab")),
        ("keyId", json!(key_id("lab"))),
        ("self", json!(false)),
        ("founder", json!(true)),
        ("agents", json!(0)),
        ("waitsOnYou", json!(0)),
        ("you", json!(false)),
    ] {
        lab[k] = v;
    }
    let mut hosts = vec![mine, lab];
    if let (true, Some(laptop)) = (with_laptop, state["hosts"].as_array().and_then(|h| h.iter().find(|x| x["id"] == "laptop").cloned())) {
        hosts.push(laptop);
    }
    json!({
        "id": "net_7c0ffee000000000000000000000beef",
        "name": "work",
        "host": me,
        "self": { "id": me, "keyId": key_id(me), "window": false, "founder": false, "link2": true },
        "link": { "state": "live", "since": null, "reason": null },
        "hosts": hosts,
        "invites": { "open": [], "burned": [] },
        "rosterMismatch": [],
        "frozen": [],
        "proposals": [],
        "titlesOnly": false,
        "shareLoad": true,
        "start": "you",
        "wake": "consent",
        "relays": [],
        "mailboxes": [],
        "sharing": [],
        "inContact": true,
    })
}

fn sims() -> &'static Mutex<HashMap<usize, Sim>> {
    static SIMS: OnceLock<Mutex<HashMap<usize, Sim>>> = OnceLock::new();
    SIMS.get_or_init(Mutex::default)
}

// A simulation belongs to the service that made it (tests make several).
fn key(ctx: &Ctx) -> usize {
    std::ptr::from_ref(ctx).addr()
}

/// network/state/v1 for a machine on its own.
pub fn alone() -> Value {
    json!({
        "schema": "network/state/v1",
        "network": null,
        "self": null,
        "link": null,
        "hosts": [],
        "rosterHead": null,
        "rosterMismatch": [],
        "titlesOnly": false,
        "shareLoad": true,
    })
}

/// The hook the core's GET /api/net/state asks first: the simulated
/// state while a simulation runs (its lapsed invites gone), else None.
pub fn simulated_net_state(ctx: &Ctx) -> Option<Value> {
    let now = ctx.now();
    let mut all = sims().locked();
    let sim = all.get_mut(&key(ctx))?;
    if let Some(t) = sim.state.pointer_mut("/invites/open").and_then(Value::as_array_mut) {
        t.retain(|t| t["expires"].as_f64().is_some_and(|e| e > now));
    }
    Some(served(sim))
}

/// The simulated hosts' agents, as the engine lists other hosts' agents
/// (by their agt_, with host, seen and waitsOnYou), while a simulation
/// runs.
pub fn simulated_remote_agents(ctx: &Ctx) -> Option<Vec<Value>> {
    sims().locked().get(&key(ctx)).map(|s| s.agents.clone())
}

/// Puts the network into one of KINDS: what it made, or None for a kind
/// that isn't one. `you_at` is the host the person is at (this one by
/// default), for net-founder and net-remote-waiting; `variant`
/// "ask", for net-founder, has a run on laptop wait for your Allow or Deny
/// on a permission prompt, and "ask-env" one whose command may read the
/// run's environment, with the Allow card's warning; "titles-only" has the other machines share
/// titles only, so their
/// agents carry no question's text, last message or stuck reason.
pub fn simulate(ctx: &Ctx, kind: &str, you_at: Option<&str>, variant: Option<&str>) -> Option<Value> {
    let (state, agents) = made_up_with(kind, you_at, variant == Some("titles-only"), ctx.now())?;
    let out = json!({
        "ok": true,
        "kind": kind,
        "network": state["network"]["name"],
        "self": state["self"]["id"],
        "hosts": state["hosts"].as_array().map_or(0, Vec::len),
        "agents": agents.len(),
    });
    // "ask": a run XenoNet started on laptop asks to use a tool, for Needs
    // you's Allow and Deny; "ask-env", a tool call that may read the run's
    // environment, with the warning.
    let asks = match variant {
        Some("ask") => vec![made_up_ask(ctx.now(), false)],
        Some("ask-env") => vec![made_up_ask(ctx.now(), true)],
        _ => Vec::new(),
    };
    let others = if matches!(variant, Some("networks" | "networks-shared")) && state["network"].is_object() {
        vec![other_network(&state, variant == Some("networks-shared"))]
    } else {
        Vec::new()
    };
    let context = made_up_context(variant, ctx.now());
    sims().locked().insert(
        key(ctx),
        Sim { state: state.clone(), agents, asks: asks.clone(), services: Vec::new(), others, own: Vec::new(), context, titles_only: variant == Some("titles-only"), rekeys: 0 },
    );
    for a in &asks {
        ctx.broadcast("ask", a);
    }
    ctx.broadcast("net", &state);
    Some(out)
}

/// Ends the simulation; whether one ran.
pub fn clear(ctx: &Ctx) -> bool {
    let had = sims().locked().remove(&key(ctx)).is_some();
    if had {
        ctx.broadcast("net", &alone());
    }
    had
}

/// What a simulation answers while one runs in a development instance.
/// None: nothing is simulated, or this isn't one of its routes, and the
/// real route answers.
pub async fn route(ctx: &Arc<Ctx>, req: &mut Req) -> Result<Option<Reply>, CoreError> {
    let (m, p) = (req.method.clone(), req.path.clone());
    if !ctx.config.dev || simulated_net_state(ctx).is_none() {
        return Ok(None);
    }
    match (m.as_str(), p.as_str()) {
        ("GET", "/api/engine/agents") => {
            let mut list = ctx.cores.engine.agents().await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            list.extend(simulated_remote_agents(ctx).unwrap_or_default());
            Ok(Some(Reply::json(200, Value::Array(list))))
        }
        // The engine's state lists other hosts' agents after this one's.
        ("GET", "/api/engine/state") => {
            let mut state = ctx.cores.engine.snapshot().await.ok().filter(Value::is_object).unwrap_or_else(|| json!({ "agents": [], "messages": [] }));
            let mut list = state["agents"].as_array().cloned().unwrap_or_default();
            list.extend(simulated_remote_agents(ctx).unwrap_or_default());
            state["agents"] = Value::Array(list);
            Ok(Some(Reply::json(200, state)))
        }
        ("POST", "/api/actors/you/message") => message(ctx, req).await,
        ("POST", "/api/start") => start(ctx, req).await,
        ("GET", "/api/runs/asks") => asks(ctx, req, false).await,
        ("POST", "/api/runs/answer") => asks(ctx, req, true).await,
        ("GET", p) if p.starts_with("/api/session/") => window_read(ctx, req).await,
        // This machine's own reading, and a made-up one for each other host
        // the simulation has: one that's away has its last, from when it
        // was last heard from.
        ("GET", "/api/system") if req.param("hosts") == Some("1") => {
            let mut reading = ctx.cores.system.read().await?;
            let Some(state) = simulated_net_state(ctx) else { return Ok(None) };
            let me = state["self"]["id"].clone();
            let now = ctx.now();
            let hosts: Vec<Value> = state["hosts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|h| h["id"] != me)
                .filter_map(|h| {
                    let id = h["id"].as_str()?;
                    let at = if h["online"] == true { now } else { h["seen"].as_f64().unwrap_or(now) };
                    let mut r = made_up_reading(id, at)?;
                    r["host"] = json!(id);
                    Some(r)
                })
                .collect();
            if reading.is_object() {
                reading["hosts"] = Value::Array(hosts);
            }
            Ok(Some(Reply::json(200, reading)))
        }
        ("GET", "/api/net/forwards") => {
            let all = sims().locked();
            let Some(sim) = all.get(&key(ctx)) else { return Ok(None) };
            Ok(Some(Reply::json(200, with_offers(sim))))
        }
        ("GET", "/api/net/svc") => {
            let all = sims().locked();
            let Some(sim) = all.get(&key(ctx)) else { return Ok(None) };
            Ok(Some(Reply::json(200, json!({ "host": sim.state["self"]["id"], "services": sim.services }))))
        }
        (
            "POST",
            "/api/net/invite"
            | "/api/net/replace"
            | "/api/net/remove"
            | "/api/net/create"
            | "/api/net/join"
            | "/api/net/leave"
            | "/api/net/approve"
            | "/api/net/devices/revoke"
            | "/api/net/feeds/unfreeze"
            | "/api/net/svc/publish"
            | "/api/net/svc/unpublish"
            | "/api/net/forwards/approve"
            | "/api/net/forwards/sign"
            | "/api/net/forwards/deny"
            | "/api/net/forwards/revoke"
            | "/api/net/relays"
            | "/api/net/mailboxes"
            | "/api/net/rekey",
        )
        | ("PUT", "/api/net/settings" | "/api/net/sharing") => {
            if !req.by.window {
                return Ok(Some(Reply::coded(403, "yours", req.by.not_window.clone())));
            }
            let body = req.json(16 << 10).await?;
            let now = ctx.now();
            // The lock is let go before every page hears of the change.
            let (reply, changed) = {
                let mut all = sims().locked();
                let Some(sim) = all.get_mut(&key(ctx)) else { return Ok(None) };
                let reply = apply(sim, &p, &body, now);
                let changed = (reply.status < 300).then(|| sim.state.clone());
                (reply, changed)
            };
            if let Some(state) = changed {
                ctx.broadcast("net", &state);
            }
            Ok(Some(reply))
        }
        _ => Ok(None),
    }
}

/// The window's read of a simulated host's session, as svc/2 answers it:
/// a transcript or stats of this machine's first session, under the
/// remote session's id and host; 403 for a transcript while the others
/// share titles only. None for a session that isn't a simulated one.
async fn window_read(ctx: &Ctx, req: &Req) -> Result<Option<Reply>, CoreError> {
    let Some((raw, what)) = req.path.strip_prefix("/api/session/").and_then(|r| r.split_once('/')) else { return Ok(None) };
    let Some(id) = crate::http::decode_uri_component(raw) else { return Ok(None) };
    let (host, titles_only) = {
        let all = sims().locked();
        let Some(sim) = all.get(&key(ctx)) else { return Ok(None) };
        let Some(a) = sim.agents.iter().find(|a| a["id"] == id.as_str()) else { return Ok(None) };
        (a["host"].clone(), sim.titles_only)
    };
    if !req.by.window {
        return Ok(Some(crate::routes::hosts::window_only_reply()));
    }
    let stand_in = ctx.cores.state.nodes()?.into_iter().find(|n| n["kind"] == "session" && n.get("host").is_none_or(Value::is_null));
    let Some(node) = stand_in else { return Ok(Some(Reply::error(404, "XenoNet doesn't know that session"))) };
    let mut body = match what {
        "transcript" if titles_only => return Ok(Some(fail(403, "titles-only", "this machine shares titles only with the network: its transcripts stay on it"))),
        "transcript" => {
            let limit = req.param("limit").and_then(|l| l.parse::<f64>().ok()).unwrap_or(120.0);
            ctx.cores.state.read_transcript(&node, req.param("cursor"), limit).await?
        }
        "stats" => ctx.cores.state.session_stats(node["id"].as_str().unwrap_or_default()).await?.unwrap_or_else(|| json!({})),
        _ => return Ok(None),
    };
    if body.is_object() {
        body["id"] = json!(id);
        body["host"] = host;
    }
    Ok(Some(Reply::json(200, body)))
}

fn fail(status: u16, code: &str, error: impl Into<String>) -> Reply {
    Reply::coded(status, code, error)
}

/// A simulated state with this machine's own agents counted on its own
/// row, as the core counts them.
pub async fn with_own_agents(ctx: &Ctx, mut state: Value) -> Value {
    let own = ctx
        .cores
        .engine
        .agents()
        .await
        .ok()
        .and_then(|v| v.as_array().map(|l| l.iter().filter(|a| !a["id"].as_str().unwrap_or("@").starts_with('@') && a["app"] != "actor").count()));
    let me = state["self"]["id"].clone();
    if let (Some(n), Some(hosts)) = (own, state["hosts"].as_array_mut()) {
        for h in hosts.iter_mut().filter(|h| h["id"] == me) {
            h["agents"] = json!(n);
        }
    }
    state
}

// ---------- the made-up network ----------

struct Machine {
    id: &'static str,
    window: bool,
    founder: bool,
    platform: &'static str,
}

const STUDIO: Machine = Machine { id: "studio", window: true, founder: true, platform: "darwin" };
const LAPTOP: Machine = Machine { id: "laptop", window: true, founder: false, platform: "darwin" };
const RACK: Machine = Machine { id: "rack", window: false, founder: false, platform: "linux" };

/// A made-up key id: xnk1_ and 32 base32 letters, the same for a host each time.
pub fn key_id(host: &str) -> String {
    const B32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let b = host.as_bytes();
    let mut acc: u32 = 7;
    let mut out = String::from("xnk1_");
    for i in 0..32 {
        acc = acc.wrapping_mul(31).wrapping_add(u32::from(b.get(i % b.len().max(1)).copied().unwrap_or(b'x'))).wrapping_add(i as u32);
        out.push(char::from(B32[(acc % 32) as usize]));
    }
    out
}

// A host's agents, as another host's presence would list them, with what
// the console's state adds: each in a clone of a repo (its key) or in a
// folder that isn't one, and what it said last.
fn agents_of(host: &str, now: f64, seen: f64) -> Vec<Value> {
    struct A<'a> {
        local: &'a str,
        app: &'a str,
        title: &'a str,
        status: &'a str,
        project: &'a str,
        repo: bool,
        branch: Option<&'a str>,
        focus: Option<&'a str>,
        said: Option<&'a str>,
        ago: f64,
    }
    let agent = |a: A<'_>| {
        let cwd = if a.repo { format!("~/src/{}", a.project) } else { format!("~/jobs/{}", a.project) };
        json!({
            "id": made_up_agent(host, a.local),
            "host": host,
            "machine": host,
            "app": a.app,
            "title": a.title,
            "status": a.status,
            "project": a.project,
            "branch": a.branch,
            "cwd": cwd,
            "top": if a.repo { json!(cwd) } else { Value::Null },
            "projectKey": if a.repo { json!(format!("prj_acme_{}", a.project)) } else { Value::Null },
            "focus": a.focus,
            "lastActive": now - a.ago,
            "seen": seen,
            "waitsOnYou": false,
            "needsYou": null,
            "question": null,
            "lastMessage": a.said,
            "stuck": null,
            "editing": [],
            "claims": [],
            "reachable": true,
        })
    };
    match host {
        "studio" => vec![agent(A {
            local: "claude:3b9e1d44-5a0c-4f6e-8d21-7c4b9a0e1f52",
            app: "claude",
            title: "Write the release notes",
            status: "working",
            project: "atlas-api",
            repo: true,
            branch: Some("release/2.4"),
            focus: Some("Listing what changed since 2.3"),
            said: Some("The notes for 2.4 are drafted. The migration section is next."),
            ago: 15e3,
        })],
        "laptop" => vec![
            agent(A {
                local: "claude:6f1c2b9e-0d4a-4c1e-9b7a-3e5d2a1f0c11",
                app: "claude",
                title: "Fix the login redirect",
                status: "working",
                project: "atlas-web",
                repo: true,
                branch: Some("fix/login"),
                focus: Some("Moving the redirect after the session check"),
                said: Some("The redirect now waits for the session check."),
                ago: 20e3,
            }),
            agent(A {
                local: "codex:019a7c55-1e2f-7a3b-8c4d-5e6f7a8b9c0d",
                app: "codex",
                title: "Tidy the billing tests",
                status: "idle",
                project: "ledger",
                repo: true,
                branch: Some("main"),
                focus: None,
                said: Some("Merged the two invoice fixtures."),
                ago: 12.0 * MINUTE,
            }),
        ],
        "rack" => vec![agent(A {
            local: "claude:8d0f6a21-7b3c-4e9d-a1f2-5c6e7d8b9a03",
            app: "claude",
            title: "Nightly import of the price lists",
            status: "idle",
            project: "importer",
            repo: false,
            branch: None,
            focus: None,
            said: None,
            ago: 2.0 * 3600e3,
        })],
        _ => vec![],
    }
}

/// A made-up machine's agent by the agt_ that machine would have made for
/// it: the same for the same machine and session, every run.
pub fn made_up_agent(host: &str, local: &str) -> String {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut out = String::from("agt_");
    for i in 0..32u64 {
        for b in host.bytes().chain([0]).chain(local.bytes()).chain(i.to_le_bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        out.push(char::from(BASE32[(h % 32) as usize]));
    }
    out
}

fn host_row(m: &Machine, online: bool, seen: Option<f64>, agents: usize, you: bool) -> Value {
    json!({
        "id": m.id,
        "keyId": key_id(m.id),
        "window": m.window,
        "founder": m.founder,
        "online": online,
        "seen": seen,
        "agents": agents,
        "waitsOnYou": 0,
        "you": you,
        "platform": m.platform,
        // rack runs an older XenoNet, which says neither: starts there are
        // refused as too old.
        "reach": if m.id == "rack" { Value::Null } else { json!({ "start": "you", "wake": "consent", "pending": [] }) },
        "can": if m.id == "rack" { json!([]) } else { json!(xenonet_model::ops::CAN) },
    })
}

/// A made-up device's id: xns1_ and its machine's key id's letters.
fn device_id(host: &str) -> String {
    format!("xns1_{}", &key_id(host)[5..])
}

/// The person as `me` holds them: one device on each of `machines`, a
/// Mac's biometric and the others' weaker, and the root sealed on the
/// founder's machine, which holds it.
fn person_of(me: &str, machines: &[&Machine]) -> Value {
    let kind = |m: &Machine| if m.platform == "darwin" { "biometric" } else { "weaker" };
    let here = machines.iter().find(|m| m.id == me);
    json!({
        "id": PERSON_ID,
        "owner": true,
        "device": device_id(me),
        "kind": here.map_or("biometric", |m| kind(m)),
        "acts": true,
        "rootSealed": if here.is_some_and(|m| m.founder) { json!(true) } else { Value::Null },
        "devices": machines.iter().map(|m| json!({ "id": device_id(m.id), "label": m.id, "kind": kind(m), "active": true, "here": m.id == me })).collect::<Vec<_>>(),
    })
}

/// The state and the other hosts' agents for `kind`, at `now`.
fn made_up(kind: &str, you_at: Option<&str>, now: f64) -> Option<(Value, Vec<Value>)> {
    made_up_with(kind, you_at, false, now)
}

/// The same, with the other machines sharing titles only when `titles_only`.
fn made_up_with(kind: &str, you_at: Option<&str>, titles_only: bool, now: f64) -> Option<(Value, Vec<Value>)> {
    if kind == "net-none" {
        let mut s = alone();
        s["simulated"] = json!(true);
        return Some((s, vec![]));
    }
    let member = matches!(kind, "net-member" | "net-away");
    if !member && !matches!(kind, "net-founder" | "net-invite" | "net-mismatch" | "net-remote-waiting" | "net-approval" | "net-frozen") {
        return None;
    }
    // studio, the founder, is away: what laptop sends it is held.
    let down = kind == "net-away";
    let me = if member { &LAPTOP } else { &STUDIO };
    let you = you_at.filter(|h| is_host_id(h)).unwrap_or(me.id);
    // From this host: who's online, and when each was last heard from.
    let rack_seen = now - 2.0 * 3600e3;
    let (studio_on, studio_seen) = if down { (false, now - 25.0 * MINUTE) } else { (true, now - 3e3) };
    let laptop_seen = now - 4e3;
    let mut agents = Vec::new();
    let mut hosts = Vec::new();
    for m in [&STUDIO, &LAPTOP, &RACK] {
        let (online, seen) = match m.id {
            _ if m.id == me.id => (true, now),
            "studio" => (studio_on, studio_seen),
            "laptop" => (true, laptop_seen),
            _ => (false, rack_seen),
        };
        let theirs = agents_of(m.id, now, seen);
        let count = theirs.len();
        if m.id != me.id {
            agents.extend(theirs);
        }
        let mut row = host_row(m, online, Some(seen), if m.id == me.id { 0 } else { count }, m.id == you);
        if m.id != me.id {
            // How this machine reaches it: directly, or not at all while
            // it's away, with what waits for it held.
            row["path"] = if online { json!("direct") } else { Value::Null };
            row["held"] = json!(if down && m.id == "studio" { 3 } else { 0 });
        }
        // Where you last worked: a moment ago where you are, and a while
        // ago at the other window hosts, so what waits sounds only there.
        row["youAt"] = if m.id == you {
            json!(now - 20e3)
        } else if m.window {
            json!(now - 40.0 * MINUTE)
        } else {
            Value::Null
        };
        hosts.push(row);
    }
    let mut state = json!({
        "schema": "network/state/v1",
        "network": { "id": NETWORK_ID, "name": "home" },
        "self": { "id": me.id, "keyId": key_id(me.id), "window": me.window, "founder": me.founder, "link2": true },
        "link": { "state": "live", "since": if member { now - 40.0 * MINUTE } else { now - 3.0 * 3600e3 }, "reason": null },
        "hosts": hosts,
        "invites": { "open": [], "burned": [] },
        "rosterHead": ROSTER_HEAD,
        "rosterMismatch": [],
        "titlesOnly": false,
        "shareLoad": true,
        "start": "you",
        "wake": "consent",
        "simulated": true,
        "person": person_of(me.id, &[&STUDIO, &LAPTOP, &RACK]),
    });
    match kind {
        "net-invite" => state["invites"]["open"] = json!([{ "host": "desk", "window": false, "expires": now + 8.5 * MINUTE, "wrong": 0 }]),
        "net-mismatch" => state["rosterMismatch"] = json!(["laptop"]),
        // laptop signed two different entries at one place in its feed:
        // nothing more from it is taken until you unfreeze it.
        "net-frozen" => state["frozen"] = json!([{ "author": LAPTOP_SIGNING, "host": "laptop", "at": { "inc": 1_794_400_000_000_u64, "seq": 7 } }]),
        // laptop, a window host but not the founder, signed den in as a
        // window host: that waits for the founder or a second window host.
        "net-approval" => state["proposals"] = json!([{ "id": PROPOSAL_ID, "op": "add", "host": "den", "window": true, "signers": ["laptop"], "at": now - 40e3 }]),
        // laptop's session waits on you with a question; at net-founder its
        // other one seems stuck too.
        "net-remote-waiting" | "net-founder" => {
            if let Some(a) = agents.iter_mut().find(|a| a["host"] == "laptop" && a["app"] == "claude") {
                a["status"] = json!("waiting");
                a["waitsOnYou"] = json!(true);
                a["needsYou"] = json!("question");
                a["question"] = json!("Should the redirect in <LoginForm> keep the old query string, or drop it?");
                a["since"] = json!(now - 90e3);
                a["focus"] = Value::Null;
            }
            if kind == "net-founder" {
                if let Some(a) = agents.iter_mut().find(|a| a["host"] == "laptop" && a["app"] == "codex") {
                    a["status"] = json!("working");
                    a["lastActive"] = json!(now - 40e3);
                    a["stuck"] = json!(["ran cargo test 3 times in a row"]);
                }
            }
            if let Some(h) = state["hosts"].as_array_mut().and_then(|l| l.iter_mut().find(|h| h["id"] == "laptop")) {
                h["waitsOnYou"] = json!(1);
            }
        }
        _ => {}
    }
    // The other machines share titles only: their agents carry no detail.
    if titles_only {
        for a in &mut agents {
            for k in ["question", "lastMessage", "stuck"] {
                a[k] = Value::Null;
            }
        }
    }
    Some((state, agents))
}

// ---------- each machine's load, made up ----------

/// A made-up machine's reading at `at`, as its load comes on link/2 (no
/// history, no cores), breathing slowly as the demo's own does, each on
/// its own phase: studio an Apple M2 Ultra, laptop an M3 Pro, rack a Linux
/// box with two NVIDIA cards. None for a host the simulation doesn't have.
pub fn made_up_reading(host: &str, at: f64) -> Option<Value> {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    struct Box {
        platform: &'static str,
        arch: &'static str,
        model: &'static str,
        threads: u32,
        ghz: f64,
        ram: f64,
        gpus: &'static [(&'static str, f64, bool)],
        phase: f64,
        cpu: f64,
        gpu: f64,
    }
    let b = match host {
        "studio" => Box {
            platform: "darwin",
            arch: "arm64",
            model: "Apple M2 Ultra",
            threads: 24,
            ghz: 3.5,
            ram: 128.0,
            gpus: &[("Apple M2 Ultra · 76-core GPU", 0.0, true)],
            phase: 0.4,
            cpu: 0.22,
            gpu: 0.31,
        },
        "laptop" => Box {
            platform: "darwin",
            arch: "arm64",
            model: "Apple M3 Pro",
            threads: 12,
            ghz: 4.1,
            ram: 36.0,
            gpus: &[("Apple M3 Pro · 18-core GPU", 0.0, true)],
            phase: 1.9,
            cpu: 0.58,
            gpu: 0.18,
        },
        "rack" => Box {
            platform: "linux",
            arch: "x64",
            model: "AMD EPYC 7313P",
            threads: 32,
            ghz: 3.0,
            ram: 128.0,
            gpus: &[("NVIDIA RTX A4000", 16.0, false), ("NVIDIA RTX A4000", 16.0, false)],
            phase: 3.1,
            cpu: 0.12,
            gpu: 0.64,
        },
        _ => return None,
    };
    let wave = |period: f64, phase: f64| ((at / period) * std::f64::consts::PI * 2.0 + b.phase + phase).sin();
    let share = |v: f64| (v.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
    let cpu = share(b.cpu + 0.12 * wave(37e3, 0.0) + 0.05 * wave(8.3e3, 1.1));
    let mem = share(0.48 + 0.06 * wave(71e3, 0.5));
    let ram = b.ram * GB;
    let gpus: Vec<Value> = b
        .gpus
        .iter()
        .enumerate()
        .map(|(i, (name, vram, shared))| {
            let usage = share(b.gpu + 0.2 * wave(51e3, i as f64 * 1.7) + 0.06 * wave(5.9e3, 0.3));
            let (used, total) = if *shared { ((0.08 + 0.1 * usage) * ram, ram) } else { ((0.3 + 0.4 * usage) * vram * GB, vram * GB) };
            let temp = if *shared { Value::Null } else { json!((48.0 + 30.0 * usage).round()) };
            json!({ "index": i, "name": name, "usage": usage, "memUsed": used.round(), "memTotal": total, "temp": temp, "shared": shared })
        })
        .collect();
    let mut r = json!({
        "at": at,
        "platform": b.platform,
        "arch": b.arch,
        "uptime": 9 * 86400 + 2 * 3600,
        "cpu": { "model": b.model, "threads": b.threads, "ghz": b.ghz, "usage": cpu },
        "memory": { "total": ram, "used": (mem * ram).round() },
        "gpus": gpus,
        "gpu": if b.platform == "darwin" { "ioreg" } else { "nvidia-smi" },
    });
    r["hardware"] = xenonet_os::stats::hardware_of(&r);
    Some(r)
}

// ---------- the network's writes, on the simulated state ----------

fn host_arg(body: &Value) -> &str {
    body.get("host").and_then(Value::as_str).unwrap_or("")
}

// A made-up invite's code, as `xenonet net invite` shows it.
fn code_words() -> String {
    const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut b = [0u8; 10];
    let _ = getrandom::fill(&mut b);
    let t: String = b.iter().map(|x| char::from(B32[usize::from(x % 32)])).collect();
    format!("{}-{}-{}", &t[0..4], &t[4..8], &t[8..10])
}

// An invite for `host`, kept as open, and the answer that shows it and its
// code once.
fn invite_for(sim: &mut Sim, host: &str, window: bool, now: f64) -> Value {
    let code = code_words();
    let invite = format!("xni2_simulated{}", code.replace('-', "").to_lowercase());
    let expires = now + INVITE_MS;
    if let Some(t) = sim.state.pointer_mut("/invites/open").and_then(Value::as_array_mut) {
        t.push(json!({ "host": host, "window": window, "expires": expires, "wrong": 0 }));
    }
    json!({
        "host": host,
        "window": window,
        "invite": invite,
        "code": code,
        "line": format!("xenonet net join {invite} <code>"),
        "expires": expires,
        "relay": null,
        "lan": false,
        "at": ["192.168.1.20:47861"],
        "simulated": true,
    })
}

fn has_host(state: &Value, host: &str) -> bool {
    state["hosts"].as_array().is_some_and(|l| l.iter().any(|h| h["id"] == host))
}

fn apply(sim: &mut Sim, path: &str, body: &Value, now: f64) -> Reply {
    let in_network = !sim.state["network"].is_null();
    let me = sim.state["self"]["id"].as_str().unwrap_or("").to_string();
    let host = host_arg(body).to_string();
    let outside = || fail(409, "no-network", "This machine isn't in a network yet: start one, or join one, first.");
    match path {
        "/api/net/create" => {
            if in_network {
                return fail(409, "in-network", "This machine is in a network already.");
            }
            let name = body.get("name").and_then(Value::as_str).map_or("", str::trim);
            if name.is_empty() || name.chars().count() > 64 {
                return fail(400, "bad-request", "Give the network a name, up to 64 characters.");
            }
            if !is_host_id(&host) {
                return fail(400, "bad-request", "A machine's id is 2 to 32 lowercase letters, digits and dashes, starting with a letter.");
            }
            let Some((mut state, _)) = made_up("net-founder", None, now) else { return fail(500, "error", "") };
            state["network"]["name"] = json!(name);
            state["self"] = json!({ "id": host, "keyId": key_id(&host), "window": true, "founder": true, "link2": true });
            let mut row = host_row(&STUDIO, true, Some(now), 0, true);
            row["id"] = json!(host);
            row["keyId"] = json!(key_id(&host));
            state["hosts"] = json!([row]);
            state["person"] = person_of(STUDIO.id, &[&STUDIO]);
            state["person"]["device"] = json!(device_id(&host));
            state["person"]["devices"][0]["id"] = json!(device_id(&host));
            state["person"]["devices"][0]["label"] = json!(host);
            // The person's answer to mDNS on the LAN, asked as the network
            // is set up: the machine's, so it stays when none is given.
            state["mdns"] = match body.get("mdns").and_then(Value::as_bool) {
                Some(on) => json!(if on { "on" } else { "off" }),
                None => sim.state.get("mdns").cloned().unwrap_or_else(|| json!("unasked")),
            };
            sim.state = state;
            sim.agents.clear();
            Reply::json(200, sim.state.clone())
        }
        "/api/net/join" => {
            if in_network {
                return fail(409, "in-network", "This machine is in a network already.");
            }
            let invite = body.get("invite").and_then(Value::as_str).map_or("", str::trim);
            let code = body.get("code").and_then(Value::as_str).map_or("", str::trim);
            let shape = code.replace('-', "");
            if !invite.starts_with("xni2_") || shape.len() != 10 || !shape.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return fail(400, "bad-request", "Give the invite and its code, as Add a machine showed them.");
            }
            let Some((state, agents)) = made_up("net-member", None, now) else { return fail(500, "error", "") };
            sim.state = state;
            sim.agents = agents;
            Reply::json(200, sim.state.clone())
        }
        "/api/net/leave" => {
            if !in_network {
                return outside();
            }
            sim.state = alone();
            sim.state["simulated"] = json!(true);
            sim.agents.clear();
            Reply::json(200, sim.state.clone())
        }
        "/api/net/invite" => {
            if !in_network {
                return outside();
            }
            if !is_host_id(&host) {
                return fail(400, "bad-request", "A machine's id is 2 to 32 lowercase letters, digits and dashes, starting with a letter.");
            }
            if has_host(&sim.state, &host) {
                return fail(409, "taken", format!("There's a machine called {host} in the network already. If it was set up again, use Replace on its row."));
            }
            let now_open = sim.state["invites"]["open"].as_array().map_or(0, |t| t.iter().filter(|t| t["expires"].as_f64().is_some_and(|e| e > now)).count());
            if now_open >= MAX_INVITES {
                return fail(429, "too-many", "Five invites are open already. Use one, or let them lapse.");
            }
            let window = body.get("window") == Some(&Value::Bool(true));
            Reply::json(200, invite_for(sim, &host, window, now))
        }
        "/api/net/replace" => {
            if !in_network {
                return outside();
            }
            if host == me {
                return fail(400, "bad-request", "This is the machine you're at. Replace a machine from another one's console.");
            }
            let Some(window) = sim.state["hosts"].as_array().and_then(|l| l.iter().find(|h| h["id"] == host.as_str())).map(|h| h["window"] == true) else {
                return fail(404, "not-found", format!("There's no machine called {host} in the network."));
            };
            let mut out = invite_for(sim, &host, window, now);
            out["replaced"] = json!(host);
            Reply::json(200, out)
        }
        "/api/net/remove" => {
            if !in_network {
                return outside();
            }
            if host == me {
                return fail(400, "bad-request", "To take this machine out of the network, run xenonet net leave on it.");
            }
            if !has_host(&sim.state, &host) {
                return fail(404, "not-found", format!("There's no machine called {host} in the network."));
            }
            if let Some(l) = sim.state["hosts"].as_array_mut() {
                l.retain(|h| h["id"] != host.as_str());
            }
            sim.agents.retain(|a| a["host"] != host.as_str());
            Reply::json(200, json!({ "ok": true, "removed": host }))
        }
        "/api/net/approve" => {
            let id = body.get("id").and_then(Value::as_str).unwrap_or("");
            let Some(list) = sim.state["proposals"].as_array_mut() else { return fail(404, "nothing", "nothing waits for approval by that id") };
            let Some(i) = list.iter().position(|p| p["id"] == id) else { return fail(404, "nothing", "nothing waits for approval by that id") };
            let p = list.remove(i);
            let host = p["host"].as_str().unwrap_or("").to_string();
            if p["op"] == "add" {
                let mut row = host_row(&LAPTOP, true, Some(now), 0, false);
                row["id"] = json!(host);
                row["keyId"] = json!(key_id(&host));
                if let Some(h) = sim.state["hosts"].as_array_mut() {
                    h.push(row);
                }
            }
            Reply::json(200, sim.state.clone())
        }
        // A new network key for this machine: its row in every network
        // shows the new key id.
        "/api/net/rekey" => {
            if !in_network {
                return outside();
            }
            let n = sim.rekeys + 1;
            sim.rekeys = n;
            let id = key_id(&format!("{me}-{n}"));
            sim.state["self"]["keyId"] = json!(id);
            let rows = std::iter::once(&mut sim.state).chain(sim.others.iter_mut()).filter_map(|net| net["hosts"].as_array_mut()).flatten();
            for row in rows.filter(|r| r["id"] == me.as_str()) {
                row["keyId"] = json!(id);
            }
            Reply::json(200, served(sim))
        }
        "/api/net/devices/revoke" => {
            if !in_network {
                return outside();
            }
            let device = body.get("device").and_then(Value::as_str).unwrap_or("");
            if sim.state["person"]["device"] == device {
                return fail(409, "own-device", "that's this machine's own device: revoke it from another machine of yours");
            }
            let Some(d) = sim.state["person"]["devices"].as_array_mut().and_then(|l| l.iter_mut().find(|d| d["id"] == device)) else {
                return fail(404, "no-device", format!("{device} isn't one of your devices"));
            };
            if d["active"] != true {
                return fail(409, "no-change", format!("{device} can't sign already"));
            }
            d["active"] = json!(false);
            Reply::json(200, json!({ "revoked": device }))
        }
        "/api/net/feeds/unfreeze" => {
            if !in_network {
                return outside();
            }
            let author = body.get("author").and_then(Value::as_str).unwrap_or("");
            let Some(list) = sim.state["frozen"].as_array_mut() else { return fail(404, "not-frozen", format!("no feed from {author} is frozen here")) };
            let Some(i) = list.iter().position(|f| f["author"] == author) else { return fail(404, "not-frozen", format!("no feed from {author} is frozen here")) };
            list.remove(i);
            Reply::json(200, json!({ "unfrozen": author, "applied": 0 }))
        }
        "/api/net/svc/publish" => {
            if !in_network {
                return outside();
            }
            let name = body.get("name").and_then(Value::as_str).unwrap_or("");
            let target = body.get("target").and_then(Value::as_str).unwrap_or("");
            let words = |k: &str| body.get(k).and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
            let (paths, hosts) = (words("paths"), words("hosts"));
            let named = name.len() >= 2
                && name.len() <= 32
                && name.starts_with(|c: char| c.is_ascii_lowercase())
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !named {
                return fail(400, "bad-request", "a service's name is 2 to 32 lowercase letters, digits and dashes, starting with a letter");
            }
            if !target.starts_with("http://127.0.0.1:") && !target.starts_with("http://[::1]:") {
                return fail(400, "bad-request", "a service listens on this machine's loopback address, by IP, plain http: http://127.0.0.1:<port>");
            }
            if paths.is_empty() || paths.iter().any(|p| !p.starts_with('/') || !p.ends_with('/')) {
                return fail(400, "bad-request", "say the paths callers may reach, each starting and ending with /, as /sync/v1/");
            }
            if let Some(h) = hosts.iter().find(|h| !has_host(&sim.state, h) || **h == me) {
                return fail(400, "bad-request", format!("{h} isn't another machine in the network"));
            }
            sim.services.retain(|x| x["name"] != name);
            sim.services.push(json!({ "name": name, "target": target, "paths": paths, "hosts": hosts, "at": now }));
            Reply::json(200, json!({ "host": me, "services": sim.services }))
        }
        "/api/net/forwards/approve" | "/api/net/forwards/deny" => {
            let (alpn, key) = (body.get("alpn").and_then(Value::as_str).unwrap_or(""), body.get("key").and_then(Value::as_str).unwrap_or(""));
            let Some(asks) = sim.context["asks"].as_array_mut() else { return fail(500, "error", "") };
            let Some(i) = asks.iter().position(|a| a["alpn"] == alpn && a["key"] == key) else { return fail(404, "not-found", "no ask for a grant for that key waits") };
            if path == "/api/net/forwards/deny" {
                asks.remove(i);
                return Reply::json(200, json!({ "denied": true }));
            }
            let mine: Vec<Value> = served(sim)["networks"].as_array().into_iter().flatten().map(|n| n["id"].clone()).collect();
            let networks: Vec<Value> = body.get("networks").and_then(Value::as_array).cloned().unwrap_or_default();
            if networks.is_empty() {
                return fail(400, "bad-request", "name the networks it may reach (networks: [net_…])");
            }
            if let Some(n) = networks.iter().find(|n| !mine.contains(n)) {
                return fail(400, "bad-request", format!("this machine isn't in {}", n.as_str().unwrap_or("that network")));
            }
            if let Some(a) = sim.context["asks"].as_array_mut() {
                a.remove(i);
            }
            let grant = json!({ "actor": "xenolith", "alpn": alpn, "key": key, "networks": networks, "rights": ["ctx-read", "ctx-append", "ctx-write"], "approved": now, "until": now + 30.0 * 86_400e3, "state": "granted" });
            sim.context["grants"] = json!([grant.clone()]);
            sim.context["spaces"] = json!([made_up_space()]);
            sim.context["forwards"] = json!([{ "alpn": alpn, "actor": "xenolith", "networks": networks, "until": grant["until"], "connections": [] }]);
            Reply::json(200, grant)
        }
        // Signing as you, as the service does it: the space as it then
        // stands, its offers what the window shows next.
        "/api/net/forwards/sign" => {
            let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (id, op, network) = (text("space"), text("op"), text("network"));
            let Some(spaces) = sim.context["spaces"].as_array_mut() else { return fail(500, "error", "") };
            let Some(s) = spaces.iter_mut().find(|s| s["id"] == id.as_str()) else { return fail(409, "refused", format!("this Xenolith doesn't curate {id}")) };
            let shared = |s: &Value| s["networks"].as_array().is_some_and(|l| l.iter().any(|n| n["network"] == network.as_str()));
            match op.as_str() {
                "moveOwner" if s["weaker"] == true => {
                    s["weaker"] = json!(false);
                    s["owner"] = json!(format!("person:{}", served_person(&sim.state)));
                }
                "shareNetwork" if s["weaker"] != true && !network.is_empty() && !shared(s) => {
                    if let Some(l) = s["networks"].as_array_mut() {
                        l.push(json!({ "network": network, "level": body.get("level").and_then(Value::as_str).unwrap_or("append") }));
                    }
                }
                "unshareNetwork" if shared(s) => {
                    if let Some(l) = s["networks"].as_array_mut() {
                        l.retain(|n| n["network"] != network.as_str());
                    }
                }
                _ => return fail(409, "refused", "that isn't one to sign for this space now"),
            }
            Reply::json(200, json!({ "space": s.clone() }))
        }
        "/api/net/forwards/revoke" => {
            let alpn = body.get("alpn").and_then(Value::as_str).unwrap_or("");
            let Some(g) = sim.context["grants"].as_array().and_then(|g| g.iter().find(|g| g["alpn"] == alpn).cloned()) else {
                return fail(404, "not-found", "xenolith has no grant here");
            };
            sim.context["grants"] = json!([]);
            sim.context["forwards"] = json!([]);
            sim.context["spaces"] = json!([]);
            Reply::json(200, json!({ "revoked": g }))
        }
        "/api/net/svc/unpublish" => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or("");
            let had = sim.services.len();
            sim.services.retain(|x| x["name"] != name);
            if sim.services.len() == had {
                return fail(404, "not-published", format!("this machine publishes no service named {name}"));
            }
            Reply::json(200, json!({ "host": me, "services": sim.services }))
        }
        "/api/net/sharing" | "/api/net/relays" => {
            if !in_network {
                return outside();
            }
            // The network named, the first when none is.
            let named = body.get("network").and_then(Value::as_str).unwrap_or("");
            let first = named.is_empty() || sim.state["network"]["id"] == named || sim.state["network"]["name"] == named;
            let at = sim.others.iter().position(|n| n["id"] == named || n["name"] == named);
            if !first && at.is_none() {
                return fail(404, "no-network", format!("this machine isn't in a network named {named}"));
            }
            if path == "/api/net/sharing" {
                let sharing = body.get("sharing").cloned().unwrap_or(Value::Null);
                let ok = sharing == "all"
                    || sharing.as_array().is_some_and(|a| {
                        a.iter().all(|p| p.as_str().is_some_and(|p| p.starts_with("prj_") || p.strip_prefix("actor:").is_some_and(xenonet_model::ids::is_actor_slug)))
                    });
                if !ok {
                    return fail(400, "bad-request", "sharing is \"all\" or a list of project ids (prj_…) and actors (actor:<slug>)");
                }
                match at.filter(|_| !first) {
                    Some(i) => sim.others[i]["sharing"] = sharing,
                    None => sim.state["sharing"] = sharing,
                }
                return Reply::json(200, served(sim));
            }
            let url = body.get("url").and_then(Value::as_str).unwrap_or("").trim().trim_end_matches('/').to_string();
            if !(url == "n0" || url.starts_with("https://") || url.starts_with("http://")) || url.contains(char::is_whitespace) {
                return fail(400, "bad-request", format!("{url} isn't a relay's URL: give an iroh-relay's https:// address, or n0 for n0's public relays"));
            }
            let add = body.get("add") != Some(&Value::Bool(false));
            let edit = |list: &mut Vec<Value>| {
                list.retain(|u| u.as_str() != Some(url.as_str()));
                if add {
                    list.push(json!(url));
                }
            };
            if body.get("mine") == Some(&Value::Bool(true)) {
                sim.own.retain(|u| *u != url);
                if add {
                    sim.own.push(url.clone());
                }
            } else {
                let target = match at.filter(|_| !first) {
                    Some(i) => &mut sim.others[i]["relays"],
                    None => &mut sim.state["relays"],
                };
                let mut list = target.as_array().cloned().unwrap_or_default();
                edit(&mut list);
                *target = Value::Array(list);
            }
            Reply::json(200, served(sim))
        }
        // A member named a mailbox, or taken off: the network's chain, as
        // the service writes it from the window.
        "/api/net/mailboxes" => {
            if !in_network {
                return outside();
            }
            let named = body.get("network").and_then(Value::as_str).unwrap_or("");
            let first = named.is_empty() || sim.state["network"]["id"] == named || sim.state["network"]["name"] == named;
            let at = sim.others.iter().position(|n| n["id"] == named || n["name"] == named);
            if !first && at.is_none() {
                return fail(404, "no-network", format!("this machine isn't in a network named {named}"));
            }
            let net = match at.filter(|_| !first) {
                Some(i) => &mut sim.others[i],
                None => &mut sim.state,
            };
            if !has_host(net, &host) {
                return fail(404, "no-host", format!("{host} isn't in the network"));
            }
            let mut list = net["mailboxes"].as_array().cloned().unwrap_or_default();
            list.retain(|m| m.as_str() != Some(host.as_str()));
            if body.get("add") != Some(&Value::Bool(false)) {
                list.push(json!(host));
            }
            net["mailboxes"] = Value::Array(list);
            Reply::json(200, served(sim))
        }
        "/api/net/settings" => {
            if !in_network {
                return outside();
            }
            if let Some(on) = body.get("titlesOnly").and_then(Value::as_bool) {
                sim.state["titlesOnly"] = json!(on);
            }
            if let Some(on) = body.get("shareLoad").and_then(Value::as_bool) {
                sim.state["shareLoad"] = json!(on);
            }
            if let Some(on) = body.get("mdns").and_then(Value::as_bool) {
                sim.state["mdns"] = json!(if on { "on" } else { "off" });
                return Reply::json(200, served(sim));
            }
            match set_reach(&mut sim.state, body, now) {
                Ok(()) => Reply::json(200, sim.state.clone()),
                Err((status, code, why)) => fail(status, code, why),
            }
        }
        _ => fail(404, "not-found", "not found"),
    }
}

/// A permission prompt of a made-up run on laptop, as its machine would
/// send it (asks.rs); `env`, one that may read the run's environment.
fn made_up_ask(now: f64, env: bool) -> Value {
    let (input, warning) = if env { ("printenv | grep -i token", json!(xenonet_model::starts::ENV_WARNING)) } else { ("cargo test --package billing", Value::Null) };
    json!({
        "id": format!("ask_{}", random_uuid()),
        "host": "laptop",
        "here": false,
        "session": "claude:0190d3e0-0000-7000-8000-00000000a5c1",
        "run": format!("run_{}", random_uuid()),
        "title": "laptop · Tidy the billing tests",
        "tool": "Bash",
        "input": input,
        "warning": warning,
        "at": (now - 20e3) as i64,
        "until": (now + 580e3) as i64,
        "simulated": true,
    })
}

/// The permission prompts waiting, with the made-up ones; and your answer
/// to a made-up one, which goes nowhere but takes it off. Anything else is
/// the real route's, with its body put back.
async fn asks(ctx: &Arc<Ctx>, req: &mut Req, answer: bool) -> Result<Option<Reply>, CoreError> {
    if !answer {
        if !req.by.window {
            return Ok(Some(Reply::coded(403, "yours", req.by.not_window.clone())));
        }
        let mut real = ctx.cores.engine.asks().await.unwrap_or_else(|_| json!({ "asks": [] }));
        let made: Vec<Value> = sims().locked().get(&key(ctx)).map(|s| s.asks.clone()).unwrap_or_default();
        if let Some(list) = real["asks"].as_array_mut() {
            list.extend(made);
        }
        return Ok(Some(Reply::json(200, real)));
    }
    let bytes = req.bytes(4 << 10).await?;
    let body = xenonet_text::json::parse(&String::from_utf8_lossy(&bytes)).unwrap_or(Value::Null);
    let id = body.get("ask").and_then(Value::as_str).unwrap_or("").to_string();
    let decision = body.get("decision").and_then(Value::as_str).unwrap_or("").to_string();
    let made = sims().locked().get(&key(ctx)).is_some_and(|s| s.asks.iter().any(|a| a["id"] == id.as_str()));
    if !made {
        req.body = Body::Bytes(bytes);
        return Ok(None);
    }
    if !req.by.window {
        return Ok(Some(Reply::coded(403, "yours", req.by.not_window.clone())));
    }
    if !matches!(decision.as_str(), "allow" | "deny") {
        return Ok(Some(Reply::coded(400, "bad-request", "the answer is allow or deny")));
    }
    if let Some(s) = sims().locked().get_mut(&key(ctx)) {
        s.asks.retain(|a| a["id"] != id.as_str());
    }
    ctx.broadcast("ask-done", &json!({ "op": "done", "id": id, "decision": decision, "simulated": true }));
    Ok(Some(Reply::json(200, json!({ "ok": true, "ask": id, "decision": decision, "host": "laptop", "simulated": true }))))
}

/// A start on a made-up machine, from the window, answered as the real
/// one would be: refused at once when the machine is away or its XenoNet
/// too old (rack's), else sent; then, as the start event, started a
/// moment later and ended a few seconds after. A start here, or anything
/// that isn't the window's, goes on to the real route, with its body put
/// back.
async fn start(ctx: &Arc<Ctx>, req: &mut Req) -> Result<Option<Reply>, CoreError> {
    let bytes = req.bytes(64 << 10).await?;
    let body = xenonet_text::json::parse(&String::from_utf8_lossy(&bytes)).unwrap_or(Value::Null);
    let machine = body.get("machine").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(state) = simulated_net_state(ctx) else { return Ok(None) };
    let row = state["hosts"].as_array().and_then(|l| l.iter().find(|h| h["id"] == machine.as_str() && h["self"] != true).cloned());
    let Some(row) = row.filter(|_| !machine.is_empty() && state["self"]["id"] != machine.as_str()) else {
        req.body = Body::Bytes(bytes);
        return Ok(None);
    };
    if !req.by.window {
        return Ok(Some(Reply::coded(403, "yours", req.by.not_window.clone())));
    }
    let prompt = body.get("prompt").and_then(Value::as_str).map_or("", str::trim);
    if prompt.is_empty() {
        return Ok(Some(Reply::coded(400, "bad-request", "say what the new session should do: a prompt")));
    }
    if row["online"] != true {
        return Ok(Some(Reply::coded(409, "refused", format!("{machine} is offline, so nothing was started: a start is never kept for later"))));
    }
    if !row["can"].as_array().is_some_and(|c| c.iter().any(|x| x == "start")) {
        return Ok(Some(Reply::coded(409, "refused", format!("{machine}'s XenoNet is too old to start sessions: update it there"))));
    }
    // A machine in several of this machine's networks isn't guessed at: the
    // request names the one it goes through, as the service asks.
    let with: Vec<Value> =
        state["networks"].as_array().into_iter().flatten().filter(|n| n["hosts"].as_array().is_some_and(|l| l.iter().any(|h| h["id"] == machine.as_str()))).cloned().collect();
    if with.len() > 1 {
        let named = body.get("network").and_then(Value::as_str).map_or("", str::trim);
        if named.is_empty() {
            let names = with.iter().map(|n| format!("{} ({})", n["name"].as_str().unwrap_or(""), n["id"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ");
            return Ok(Some(Reply::coded(409, "refused", format!("{machine} is in several of this machine's networks ({names}): say which with network"))));
        }
        if !with.iter().any(|n| n["id"] == named || n["name"] == named) {
            return Ok(Some(Reply::coded(409, "refused", format!("{machine} isn't in a network of yours called {named}"))));
        }
    }
    let app = body.get("app").and_then(Value::as_str).filter(|a| ["claude", "codex", "grok"].contains(a)).unwrap_or("claude").to_string();
    let folder = body.get("folder").and_then(Value::as_str).filter(|f| !f.is_empty()).unwrap_or("~").to_string();
    let request = format!("msg_{}", random_uuid());
    let session = (app != "codex").then(|| format!("{app}:{}", random_uuid()));
    {
        let c = ctx.clone();
        let (machine, folder, session) = (machine.clone(), folder, session);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            let started = json!({ "session": session, "folder": folder });
            let words = xenonet_model::starts::answer_words("started", &machine, &started);
            c.broadcast(
                "start",
                &json!({ "state": "started", "host": machine, "session": session, "folder": folder, "words": words, "at": xenonet_text::json::number(c.now()), "simulated": true }),
            );
            tokio::time::sleep(std::time::Duration::from_millis(4000)).await;
            let ended = json!({ "session": session, "exit": 0, "minutes": 0 });
            let words = xenonet_model::starts::answer_words("ended", &machine, &ended);
            c.broadcast("start", &json!({ "state": "ended", "host": machine, "session": session, "exit": 0, "minutes": 0, "words": words, "at": xenonet_text::json::number(c.now()), "simulated": true }));
        });
    }
    Ok(Some(Reply::json(
        200,
        json!({ "request": request, "host": machine, "state": "sent", "way": format!("sent to {machine}: the answer comes as a message, started or refused, and again when the session ends"), "simulated": true }),
    )))
}

/// Who may start and wake sessions, set in the simulated state: this
/// machine's at once; another's (`host`) as that machine would take it
/// (the network chain's settings entries): narrowing at once, widening to network (or, for
/// a start, to delegate) at once from the founder, else waiting for a
/// second window host, which the made-up laptop is when this machine is
/// studio.
fn set_reach(state: &mut Value, body: &Value, now: f64) -> Result<(), (u16, &'static str, String)> {
    let text = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
    let me = state["self"]["id"].as_str().unwrap_or("").to_string();
    let bad = |k: &str, v: &str, allowed: &[&str]| (!allowed.contains(&v)).then(|| (400, "bad-request", format!("{k} is one of {}", allowed.join(", "))));
    for (k, allowed) in [("start", &xenonet_model::ops::STARTS[..]), ("wake", &xenonet_model::ops::WAKES[..])] {
        if let Some(e) = text(k).and_then(|v| bad(k, &v, allowed)) {
            return Err(e);
        }
    }
    let host = text("host").filter(|h| *h != me);
    let Some(host) = host else {
        for k in ["start", "wake"] {
            if let Some(v) = text(k) {
                state[k] = json!(v);
                if k == "start" {
                    let at = now as i64;
                    state["delegated"] = if v == "delegate" { json!({ "by": me, "at": at }) } else { Value::Null };
                }
                if let Some(row) = state["hosts"].as_array_mut().and_then(|l| l.iter_mut().find(|h| h["id"] == me.as_str())) {
                    row["reach"][k] = json!(v);
                    if k == "start" {
                        note_delegated(&mut row["reach"], &v, &me, now);
                    }
                }
            }
        }
        return Ok(());
    };
    if state["self"]["window"] != true {
        return Err((403, "not-window", "another machine's settings are changed from a window host".into()));
    }
    let founder = state["self"]["founder"] == true;
    let Some(row) = state["hosts"].as_array_mut().and_then(|l| l.iter_mut().find(|h| h["id"] == host.as_str())) else {
        return Err((404, "no-host", format!("{host} isn't in the network")));
    };
    if row["reach"].is_null() {
        // An older XenoNet ignores the frame: nothing changes there.
        return Ok(());
    }
    if let Some(id) = text("approve") {
        let pending = row["reach"]["pending"].as_array().cloned().unwrap_or_default();
        if let Some(w) = pending.iter().find(|w| w["id"] == id.as_str()) {
            let setting = w["setting"].as_str().unwrap_or("start").to_string();
            let value = w["value"].as_str().unwrap_or("network").to_string();
            row["reach"][setting.as_str()] = json!(value);
            if setting == "start" {
                note_delegated(&mut row["reach"], &value, &me, now);
            }
            row["reach"]["pending"] = json!(pending.into_iter().filter(|w| w["id"] != id.as_str()).collect::<Vec<_>>());
        }
        return Ok(());
    }
    for k in ["start", "wake"] {
        let Some(v) = text(k) else { continue };
        let mut pending: Vec<Value> = row["reach"]["pending"].as_array().cloned().unwrap_or_default().into_iter().filter(|w| w["setting"] != k).collect();
        let rank = |v: &str| match (k, v) {
            (_, "network") => 2,
            ("start", "delegate") => 3,
            ("start", "you") => 1,
            _ => 0,
        };
        let had = row["reach"][k].as_str().unwrap_or("").to_string();
        if rank(&v) < 2 || rank(&v) <= rank(&had) || founder {
            row["reach"][k] = json!(v);
            if k == "start" {
                note_delegated(&mut row["reach"], &v, &me, now);
            }
        } else {
            pending.push(json!({ "id": format!("wid_{k}_{}", now as i64), "setting": k, "value": v, "by": me, "at": now as i64 }));
        }
        row["reach"]["pending"] = json!(pending);
    }
    Ok(())
}

/// A simulated machine's reach once its start is `start`: who put it on
/// delegate and when, while it is; nothing once it isn't.
fn note_delegated(reach: &mut Value, start: &str, by: &str, now: f64) {
    if start == "delegate" {
        reach["delegated"] = json!({ "by": by, "at": now as i64 });
    } else if let Some(o) = reach.as_object_mut() {
        o.remove("delegated");
    }
}

// You, writing to a simulated host's agent from the window: checked as
// the real route checks the window, then held for its host while it's
// away. Anything else goes on to the real route, with its body put back.
async fn message(ctx: &Ctx, req: &mut Req) -> Result<Option<Reply>, CoreError> {
    let bytes = req.bytes(16 << 10).await?;
    let body = xenonet_text::json::parse(&String::from_utf8_lossy(&bytes)).unwrap_or(Value::Null);
    let to = body.get("to").and_then(Value::as_str).unwrap_or("").to_string();
    let host = simulated_remote_agents(ctx).and_then(|l| l.into_iter().find(|a| a["id"] == to.as_str())).and_then(|a| a["host"].as_str().map(str::to_string));
    let Some(host) = host else {
        req.body = Body::Bytes(bytes);
        return Ok(None);
    };
    if !req.by.window {
        return Ok(Some(Reply::coded(403, "yours", req.by.not_window.clone())));
    }
    let text = body.get("text").and_then(Value::as_str).map_or("", str::trim);
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return Ok(Some(Reply::coded(400, "bad-request", "say what to tell it: text, up to 16,000 characters")));
    }
    let state = {
        let mut all = sims().locked();
        let Some(sim) = all.get_mut(&key(ctx)) else { return Ok(None) };
        let row = sim.state["hosts"].as_array_mut().and_then(|l| l.iter_mut().find(|h| h["id"] == host.as_str()));
        let reachable = row.as_ref().is_some_and(|h| h["online"] == true);
        if let Some(h) = row.filter(|_| !reachable) {
            h["held"] = json!(h["held"].as_u64().unwrap_or(0) + 1);
        }
        (reachable, sim.state.clone())
    };
    ctx.broadcast("net", &state.1);
    Ok(Some(Reply::json(
        200,
        json!({ "ok": true, "mid": format!("msg_{}", random_uuid()), "to": to, "host": host, "state": if state.0 { "stored" } else { "queued" }, "simulated": true }),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cores::{Cores, Verify};
    use crate::http::Peer;
    use async_trait::async_trait;

    const HOST_KEYS: [&str; 10] = ["id", "keyId", "window", "founder", "online", "seen", "agents", "waitsOnYou", "you", "platform"];

    fn key_ok(k: &Value) -> bool {
        k.as_str().is_some_and(|s| s.len() == 37 && s.starts_with("xnk1_") && s[5..].bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)))
    }

    // What network/state/v1 requires, as far as these states use it.
    fn well_formed(s: &Value) {
        for k in ["schema", "network", "self", "link", "hosts", "rosterHead", "rosterMismatch", "titlesOnly"] {
            assert!(s.get(k).is_some(), "{k} is there");
        }
        assert_eq!(s["schema"], "network/state/v1");
        if s["network"].is_null() {
            assert!(s["self"].is_null() && s["hosts"].as_array().unwrap().is_empty());
            return;
        }
        let id = s["network"]["id"].as_str().unwrap();
        assert!(id.len() == 36 && id.starts_with("net_") && id[4..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert!(key_ok(&s["self"]["keyId"]));
        let me = &s["self"]["id"];
        let hosts = s["hosts"].as_array().unwrap();
        assert_eq!(hosts.iter().filter(|h| &h["id"] == me).count(), 1, "this host is listed once");
        for h in hosts {
            for k in HOST_KEYS {
                assert!(h.get(k).is_some(), "a host's {k}");
            }
            assert!(is_host_id(h["id"].as_str().unwrap()) && key_ok(&h["keyId"]));
        }
        let l = &s["link"];
        assert!(["off", "live", "removed"].contains(&l["state"].as_str().unwrap()));
        for k in ["since", "reason"] {
            assert!(l.get(k).is_some());
        }
        for k in ["open", "burned"] {
            assert!(s["invites"][k].is_array());
        }
    }

    #[test]
    fn every_kind_is_a_well_formed_state_with_other_hosts_agents() {
        for kind in KINDS {
            let (s, agents) = made_up(kind, None, 1.8e12).unwrap();
            well_formed(&s);
            let me = s["self"]["id"].as_str().unwrap_or("");
            for a in &agents {
                assert!(xenonet_model::ids::AgentId::parse(a["id"].as_str().unwrap()).is_ok(), "{kind}: {a}");
                let host = a["host"].as_str().unwrap();
                assert!(host != me && has_host(&s, host), "{kind}: {a}");
                assert!(a["app"] == "claude" || a["app"] == "codex");
            }
            let ids: std::collections::BTreeSet<&str> = agents.iter().filter_map(|a| a["id"].as_str()).collect();
            assert_eq!(ids.len(), agents.len(), "each its own agt_");
        }
        assert!(made_up("net-nope", None, 0.0).is_none());
    }

    #[test]
    fn each_kind_shows_what_it_says() {
        let now = 1.8e12;
        let (f, _) = made_up("net-founder", None, now).unwrap();
        assert_eq!(f["self"], json!({ "id": "studio", "keyId": key_id("studio"), "window": true, "founder": true, "link2": true }));
        let row = |s: &Value, id: &str| s["hosts"].as_array().unwrap().iter().find(|h| h["id"] == id).cloned().unwrap();
        assert_eq!((row(&f, "rack")["online"].clone(), row(&f, "studio")["you"].clone()), (json!(false), json!(true)));
        let (m, agents) = made_up("net-member", None, now).unwrap();
        assert_eq!((m["self"]["id"].clone(), m["self"]["founder"].clone(), row(&m, "laptop")["you"].clone()), (json!("laptop"), json!(false), json!(true)));
        assert!(agents.iter().any(|a| a["host"] == "studio"));
        let (d, _) = made_up("net-away", None, now).unwrap();
        assert_eq!((d["link"]["state"].clone(), row(&d, "studio")["held"].clone(), row(&d, "studio")["path"].clone()), (json!("live"), json!(3), Value::Null));
        assert_eq!(row(&d, "studio")["online"], false);
        assert_eq!(made_up("net-invite", None, now).unwrap().0["invites"]["open"][0]["host"], "desk");
        assert_eq!(made_up("net-mismatch", None, now).unwrap().0["rosterMismatch"], json!(["laptop"]));
        let (w, agents) = made_up("net-remote-waiting", Some("laptop"), now).unwrap();
        let waiting: Vec<&Value> = agents.iter().filter(|a| a["waitsOnYou"] == true).collect();
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0]["host"] == "laptop" && waiting[0]["app"] == "claude" && waiting[0]["question"].is_string());
        assert_eq!((row(&w, "laptop")["waitsOnYou"].clone(), row(&w, "laptop")["you"].clone(), row(&w, "studio")["you"].clone()), (json!(1), json!(true), json!(false)));
        assert!(row(&w, "laptop")["youAt"].as_f64().unwrap() > row(&w, "studio")["youAt"].as_f64().unwrap(), "you worked at laptop last");
        // Repo keys for the map's projects, and a folder that isn't a repo.
        assert!(agents.iter().any(|a| a["projectKey"] == "prj_acme_atlas-web") && agents.iter().any(|a| a["host"] == "rack" && a["projectKey"].is_null()));
        // net-founder has a question and a stuck session on laptop; with
        // titles only, neither's text.
        let (_, agents) = made_up("net-founder", None, now).unwrap();
        assert!(agents.iter().any(|a| a["question"].is_string()) && agents.iter().any(|a| a["stuck"].is_array()));
        let (_, agents) = made_up_with("net-founder", None, true, now).unwrap();
        assert!(agents.iter().all(|a| a["question"].is_null() && a["lastMessage"].is_null() && a["stuck"].is_null()));
        assert!(agents.iter().any(|a| a["waitsOnYou"] == true), "it still waits");
        assert_eq!(made_up("net-none", None, now).unwrap().0["network"], Value::Null);
        let (a, _) = made_up("net-approval", None, now).unwrap();
        assert_eq!((a["proposals"][0]["host"].clone(), a["proposals"][0]["signers"].clone()), (json!("den"), json!(["laptop"])));
    }

    #[test]
    fn a_frozen_feed_is_unfrozen_by_its_author_once() {
        let now = 1.8e12;
        let mut s = sim("net-frozen");
        well_formed(&s.state);
        assert_eq!(s.state["frozen"][0]["host"], "laptop");
        assert_eq!(apply(&mut s, "/api/net/feeds/unfreeze", &json!({ "author": "xns1_nope" }), now).status, 404);
        assert_eq!(apply(&mut s, "/api/net/feeds/unfreeze", &json!({ "author": LAPTOP_SIGNING }), now).status, 200);
        assert_eq!(s.state["frozen"], json!([]));
        assert_eq!(apply(&mut s, "/api/net/feeds/unfreeze", &json!({ "author": LAPTOP_SIGNING }), now).status, 404, "once");
    }

    #[test]
    fn an_approval_by_its_id_adds_the_window_host() {
        let now = 1.8e12;
        let mut s = sim("net-approval");
        assert_eq!(apply(&mut s, "/api/net/approve", &json!({ "id": "nope" }), now).status, 404);
        let r = apply(&mut s, "/api/net/approve", &json!({ "id": PROPOSAL_ID }), now);
        assert_eq!(r.status, 200);
        well_formed(&s.state);
        assert_eq!(s.state["proposals"], json!([]));
        assert!(has_host(&s.state, "den"));
    }

    #[test]
    fn a_device_is_revoked_once_never_this_machines_and_a_service_published_and_taken_off() {
        let now = 1.8e12;
        let mut s = sim("net-founder");
        let laptop = device_id("laptop");
        assert_eq!(apply(&mut s, "/api/net/devices/revoke", &json!({ "device": device_id("studio") }), now).status, 409, "this machine's own");
        assert_eq!(apply(&mut s, "/api/net/devices/revoke", &json!({ "device": laptop }), now).status, 200);
        assert_eq!(apply(&mut s, "/api/net/devices/revoke", &json!({ "device": laptop }), now).status, 409, "once");
        let d = s.state["person"]["devices"].as_array().unwrap().iter().find(|d| d["id"] == laptop.as_str()).unwrap().clone();
        assert_eq!(d["active"], false);
        let publish = |s: &mut Sim, body: Value| apply(s, "/api/net/svc/publish", &body, now).status;
        assert_eq!(publish(&mut s, json!({ "name": "files", "target": "http://127.0.0.1:4790", "paths": ["/sync/v1/"] })), 200);
        assert_eq!(publish(&mut s, json!({ "name": "files", "target": "http://example.com", "paths": ["/sync/v1/"] })), 400);
        assert_eq!(publish(&mut s, json!({ "name": "files", "target": "http://127.0.0.1:4790", "paths": ["/sync/v1/"], "hosts": ["nowhere"] })), 400);
        assert_eq!(s.services.len(), 1);
        assert_eq!(apply(&mut s, "/api/net/svc/unpublish", &json!({ "name": "files" }), now).status, 200);
        assert_eq!(s.services, Vec::<Value>::new());
    }

    fn sim(kind: &str) -> Sim {
        let (state, agents) = made_up(kind, None, 1.8e12).unwrap();
        Sim {
            state,
            agents,
            asks: Vec::new(),
            services: Vec::new(),
            others: Vec::new(),
            own: Vec::new(),
            context: made_up_context(Some("xenolith"), 0.0),
            titles_only: false,
            rekeys: 0,
        }
    }

    #[test]
    fn invites_once_each_and_never_for_a_machine_thats_there() {
        let now = 1.8e12;
        let mut s = sim("net-founder");
        let r = apply(&mut s, "/api/net/invite", &json!({ "host": "desk", "window": true }), now);
        assert_eq!(r.status, 200);
        let t = r.body_json();
        let code = t["code"].as_str().unwrap();
        let invite = t["invite"].as_str().unwrap();
        assert!(code.len() == 12 && code.as_bytes()[4] == b'-' && code.as_bytes()[9] == b'-');
        assert_eq!(t["line"], format!("xenonet net join {invite} <code>"));
        assert_eq!(s.state["invites"]["open"], json!([{ "host": "desk", "window": true, "expires": now + INVITE_MS, "wrong": 0 }]));
        assert!(!s.state.to_string().contains(code), "the state never holds the code");
        assert_eq!(apply(&mut s, "/api/net/invite", &json!({ "host": "laptop" }), now).status, 409);
        assert_eq!(apply(&mut s, "/api/net/invite", &json!({ "host": "Desk!" }), now).status, 400);
        for h in ["a1", "a2", "a3", "a4"] {
            assert_eq!(apply(&mut s, "/api/net/invite", &json!({ "host": h }), now).status, 200);
        }
        assert_eq!(apply(&mut s, "/api/net/invite", &json!({ "host": "a5" }), now).status, 429);
        let mut alone = sim("net-none");
        assert_eq!(apply(&mut alone, "/api/net/invite", &json!({ "host": "desk" }), now).status, 409);
    }

    #[test]
    fn start_and_wake_here_and_on_another_machine_as_it_would_take_them() {
        let now = 1_000_000.0;
        let reach = |s: &Sim, host: &str| s.state["hosts"].as_array().unwrap().iter().find(|h| h["id"] == host).unwrap()["reach"].clone();
        // Here, at once.
        let mut s = sim("net-founder");
        let st = apply(&mut s, "/api/net/settings", &json!({ "start": "network", "wake": "network" }), now).body_json();
        assert_eq!((st["start"].clone(), st["wake"].clone()), (json!("network"), json!("network")));
        assert_eq!(apply(&mut s, "/api/net/settings", &json!({ "start": "everyone" }), now).status, 400);
        // studio is the founder: laptop's start widens at once.
        apply(&mut s, "/api/net/settings", &json!({ "host": "laptop", "start": "network" }), now);
        assert_eq!(reach(&s, "laptop")["start"], "network");
        // rack's XenoNet says nothing of its reach: it takes none.
        assert_eq!(apply(&mut s, "/api/net/settings", &json!({ "host": "rack", "start": "off" }), now).status, 200);
        assert!(reach(&s, "rack").is_null());
        // At laptop, a window host but not the founder, a widening of
        // studio's waits, and a narrowing doesn't.
        let mut m = sim("net-member");
        apply(&mut m, "/api/net/settings", &json!({ "host": "studio", "wake": "network" }), now);
        assert_eq!((reach(&m, "studio")["wake"].clone(), reach(&m, "studio")["pending"][0]["by"].clone()), (json!("consent"), json!("laptop")));
        apply(&mut m, "/api/net/settings", &json!({ "host": "studio", "start": "off" }), now);
        assert_eq!(reach(&m, "studio")["start"], "off");
        let id = reach(&m, "studio")["pending"][0]["id"].as_str().unwrap().to_string();
        apply(&mut m, "/api/net/settings", &json!({ "host": "studio", "approve": id }), now);
        assert_eq!((reach(&m, "studio")["wake"].clone(), reach(&m, "studio")["pending"].clone()), (json!("network"), json!([])));
    }

    #[test]
    fn a_second_network_is_listed_and_its_sharing_and_relays_are_its_own() {
        let mut s = sim("net-founder");
        s.others.push(other_network(&s.state, false));
        let st = served(&s);
        let nets = st["networks"].as_array().unwrap();
        assert_eq!((nets.len(), nets[0]["sharing"].clone(), nets[1]["sharing"].clone()), (2, json!("all"), json!([])));
        // Sharing into work, by name, leaves the first as it was.
        let st = apply(&mut s, "/api/net/sharing", &json!({ "network": "work", "sharing": ["prj_web"] }), 0.0).body_json();
        assert_eq!((st["networks"][0]["sharing"].clone(), st["networks"][1]["sharing"].clone()), (json!("all"), json!(["prj_web"])));
        assert_eq!(apply(&mut s, "/api/net/sharing", &json!({ "sharing": ["web"] }), 0.0).status, 400, "a project is a prj_ id");
        assert_eq!(apply(&mut s, "/api/net/sharing", &json!({ "network": "elsewhere", "sharing": "all" }), 0.0).status, 404);
        // A relay into the first network: it's no relay every network lists.
        let st = apply(&mut s, "/api/net/relays", &json!({ "url": "https://relay.example.net" }), 0.0).body_json();
        assert_eq!(st["networks"][0]["relays"], json!(["https://relay.example.net"]));
        assert_eq!(st["relaysHere"]["every"], json!([]));
        let st = apply(&mut s, "/api/net/relays", &json!({ "url": "https://relay.example.net", "network": "work" }), 0.0).body_json();
        assert_eq!(st["relaysHere"]["every"], json!(["https://relay.example.net"]), "both list it now");
        let st = apply(&mut s, "/api/net/relays", &json!({ "url": "https://mine.example.net", "mine": true }), 0.0).body_json();
        assert_eq!((st["relaysHere"]["own"].clone(), st["networks"][0]["relays"].as_array().map(Vec::len)), (json!(["https://mine.example.net"]), Some(1)));
        assert_eq!(apply(&mut s, "/api/net/relays", &json!({ "url": "relay.example.net" }), 0.0).status, 400);
        // A mailbox named in work, then taken off.
        let st = apply(&mut s, "/api/net/mailboxes", &json!({ "host": "lab", "network": "work" }), 0.0).body_json();
        assert_eq!((st["networks"][0]["mailboxes"].clone(), st["networks"][1]["mailboxes"].clone()), (json!([]), json!(["lab"])));
        let st = apply(&mut s, "/api/net/mailboxes", &json!({ "host": "lab", "network": "work", "add": false }), 0.0).body_json();
        assert_eq!(st["networks"][1]["mailboxes"], json!([]));
        assert_eq!(apply(&mut s, "/api/net/mailboxes", &json!({ "host": "nowhere" }), 0.0).status, 404);
        // A new network key: this machine's rows show it in each network.
        let had = s.state["self"]["keyId"].clone();
        let st = apply(&mut s, "/api/net/rekey", &json!({}), 0.0).body_json();
        assert_ne!(st["self"]["keyId"], had);
        let mine = |n: &Value| n["hosts"].as_array().unwrap().iter().find(|h| h["id"] == st["self"]["id"]).unwrap()["keyId"].clone();
        assert_eq!((mine(&st["networks"][0]), mine(&st["networks"][1])), (st["self"]["keyId"].clone(), st["self"]["keyId"].clone()));
    }

    #[test]
    fn remove_replace_settings_create_join_and_leave() {
        let now = 1.8e12;
        let mut s = sim("net-founder");
        assert_eq!(apply(&mut s, "/api/net/remove", &json!({ "host": "studio" }), now).status, 400);
        assert_eq!(apply(&mut s, "/api/net/remove", &json!({ "host": "nope" }), now).status, 404);
        assert_eq!(apply(&mut s, "/api/net/remove", &json!({ "host": "rack" }), now).status, 200);
        assert!(!has_host(&s.state, "rack") && !s.agents.iter().any(|a| a["host"] == "rack"));
        let r = apply(&mut s, "/api/net/replace", &json!({ "host": "laptop" }), now).body_json();
        assert_eq!((r["replaced"].clone(), r["window"].clone()), (json!("laptop"), json!(true)));
        assert_eq!(apply(&mut s, "/api/net/settings", &json!({ "titlesOnly": true }), now).body_json()["titlesOnly"], true);
        assert_eq!(apply(&mut s, "/api/net/create", &json!({ "name": "x", "host": "desk" }), now).status, 409);
        assert_eq!(apply(&mut s, "/api/net/leave", &json!({}), now).body_json()["network"], Value::Null);
        let made = apply(&mut s, "/api/net/create", &json!({ "name": "home", "host": "desk" }), now).body_json();
        well_formed(&made);
        assert_eq!((made["self"]["id"].clone(), made["hosts"].as_array().unwrap().len()), (json!("desk"), 1));
        assert_eq!(apply(&mut s, "/api/net/invite", &json!({ "host": "laptop" }), now).status, 200, "an invite at once: no address to set first");
        apply(&mut s, "/api/net/leave", &json!({}), now);
        assert_eq!(apply(&mut s, "/api/net/join", &json!({ "invite": "xni2_x", "code": "nope" }), now).status, 400);
        assert_eq!(apply(&mut s, "/api/net/join", &json!({ "address": "gw.home.lan:47850", "ticket": "KX7Q-49MZ-T2" }), now).status, 400, "no tickets");
        let joined = apply(&mut s, "/api/net/join", &json!({ "invite": "xni2_x", "code": "KX7Q-49MZ-T2" }), now).body_json();
        well_formed(&joined);
        assert_eq!(joined["self"]["id"], "laptop");
    }

    struct Window;
    #[async_trait]
    impl Verify for Window {
        async fn window(&self, _peer: Peer) -> Value {
            json!({ "ok": true })
        }
    }

    /// A request as rules.rs admits it, or its refusal's status.
    async fn admitted(ctx: &Ctx, mut req: Req) -> Result<Req, u16> {
        match crate::routes::rules::admit(ctx, &mut req).await {
            Ok(()) => Ok(req),
            Err(r) => Err(r.status),
        }
    }

    fn dev_ctx() -> Arc<Ctx> {
        let mut cores = Cores::pending(false, false);
        cores.verify = Arc::new(Window);
        // The local door and the registry as the composition root wires them.
        cores.door = xenonet_door::local();
        cores.apps = xenonet_platforms::registry();
        let home = |k: &str| (k == "HOME" || k == "USERPROFILE").then(|| "/home/nova".to_string());
        let mut config = crate::config::Config::from(&["--demo".to_string(), "--dev".to_string()], &home);
        config.dev = true;
        let tmp = std::env::temp_dir().join(format!("xenonet-net-sim-test-{}", std::process::id()));
        config.state_dir = tmp.join("state").to_string_lossy().into_owned();
        config.cache_dir = tmp.join("cache").to_string_lossy().into_owned();
        Arc::new(Ctx::new(config, "0.0.0".into(), cores, xenonet_os::log::Log::new(None, "service", None, None, "/home/nova", 1 << 20)))
    }

    #[tokio::test]
    async fn the_state_route_answers_the_simulation_until_clear_and_the_real_state_after() {
        let ctx = dev_ctx();
        let key = ctx.window_key.reveal().to_string();
        let get = |ctx: Arc<Ctx>| {
            let key = key.clone();
            async move {
                let mut req = admitted(&ctx, Req::fake("GET", "/api/net/state", &[("x-xenonet-window", key.as_str())], None)).await.unwrap();
                assert!(route(&ctx, &mut req).await.unwrap().is_none(), "never this one's");
                crate::routes::net::route(&ctx, &mut req).await.unwrap().unwrap()
            }
        };
        // Nothing simulated: the core's route, here with no network to read.
        assert_eq!(get(ctx.clone()).await.status, 503);
        assert!(simulate(&ctx, "net-founder", None, None).is_some());
        assert_eq!(get(ctx.clone()).await.body_json()["network"]["name"], "home");
        // Simulated or not, the state is the owner's: no credential, no
        // state, and with the file's but no person, none either.
        assert_eq!(admitted(&ctx, Req::fake("GET", "/api/net/state", &[], None)).await.err(), Some(401));
        let file = ctx.api_key.reveal().to_string();
        assert_eq!(admitted(&ctx, Req::fake("GET", "/api/net/state", &[("x-xenonet-credential", file.as_str())], None)).await.err(), Some(403));
        assert!(simulated_net_state(&ctx).is_some());
        // The engine's state and its list have the other hosts' agents.
        for path in ["/api/engine/state", "/api/engine/agents"] {
            let got = route(&ctx, &mut Req::fake("GET", path, &[], None)).await.unwrap().unwrap().body_json();
            let list = if path.ends_with("state") { got["agents"].clone() } else { got };
            assert!(list.as_array().unwrap().iter().any(|a| a["host"] == "laptop"), "{path}");
        }
        // Another service's simulation is its own.
        assert!(simulated_net_state(&dev_ctx()).is_none());
        assert!(clear(&ctx) && !clear(&ctx));
        assert_eq!(get(ctx.clone()).await.status, 503);
        // Nothing simulated: the rest is the real routes'.
        assert!(route(&ctx, &mut Req::fake("POST", "/api/net/invite", &[], Some("{}"))).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_machine_on_its_own_is_served_as_network_state_v1_has_it_with_no_invites() {
        let ctx = dev_ctx();
        simulate(&ctx, "net-none", None, None).unwrap();
        for _ in 0..2 {
            let s = simulated_net_state(&ctx).unwrap();
            assert!(s.get("invites").is_none(), "reading it leaves nothing behind: {s}");
        }
        clear(&ctx);
    }

    #[tokio::test]
    async fn writes_and_messages_are_the_windows_and_a_message_to_a_host_thats_away_waits() {
        let ctx = dev_ctx();
        simulate(&ctx, "net-away", None, None).unwrap();
        let key = ctx.window_key.reveal().to_string();
        let with_key = [("x-xenonet-window", key.as_str())];
        let file = ctx.api_key.reveal().to_string();
        let invite = |headers: &[(&str, &str)]| Req::fake("POST", "/api/net/invite", headers, Some(r#"{"host":"desk"}"#));
        assert_eq!(admitted(&ctx, invite(&[("x-xenonet-credential", file.as_str())])).await.err(), Some(403), "the window's");
        assert_eq!(route(&ctx, &mut admitted(&ctx, invite(&with_key)).await.unwrap()).await.unwrap().unwrap().status, 200);
        assert_eq!(simulated_net_state(&ctx).unwrap()["invites"]["open"][0]["host"], "desk");
        let to = simulated_remote_agents(&ctx).unwrap().into_iter().find(|a| a["host"] == "studio").unwrap()["id"].clone();
        let body = json!({ "to": to, "text": "Hold the release until the tests pass" }).to_string();
        let msg = |headers: &[(&str, &str)]| Req::fake("POST", "/api/actors/you/message", headers, Some(&body));
        assert_eq!(route(&ctx, &mut msg(&[])).await.unwrap().unwrap().status, 403);
        let sent = route(&ctx, &mut admitted(&ctx, msg(&with_key)).await.unwrap()).await.unwrap().unwrap().body_json();
        assert_eq!((sent["state"].clone(), sent["host"].clone()), (json!("queued"), json!("studio")));
        assert!(sent["mid"].as_str().unwrap().starts_with("msg_"));
        let held = simulated_net_state(&ctx).unwrap()["hosts"].as_array().unwrap().iter().find(|h| h["id"] == "studio").unwrap()["held"].clone();
        assert_eq!(held, 4, "held for studio");
        // A message for anyone else goes on to the real route, its body whole.
        let mut other = admitted(&ctx, Req::fake("POST", "/api/actors/you/message", &with_key, Some(r#"{"to":"actor:wren","text":"hi"}"#))).await.unwrap();
        assert!(route(&ctx, &mut other).await.unwrap().is_none());
        assert_eq!(other.json(1024).await.unwrap()["to"], "actor:wren");
        clear(&ctx);
    }

    #[test]
    fn each_made_up_machine_has_a_load_of_its_own_that_fits_system_v1() {
        let now = 1_800_000_000_000.0;
        let mut threads = Vec::new();
        for host in ["studio", "laptop", "rack"] {
            let r = made_up_reading(host, now).unwrap();
            assert!(xenonet_schema::typed::fits::<xenonet_model::system::System>(&r), "{host}: {r}");
            threads.push(r["cpu"]["threads"].as_u64().unwrap());
        }
        assert_eq!(threads, [24, 12, 32], "each its own machine");
        assert_eq!(made_up_reading("rack", now).unwrap()["gpus"].as_array().unwrap().len(), 2);
        assert!(made_up_reading("desk", now).is_none());
    }

    #[test]
    fn the_made_up_xenolith_is_granted_and_its_space_made_yours_shared_and_unshared() {
        let now = 1.8e12;
        let mut s = sim("net-founder");
        let net = served(&s)["networks"][0]["id"].as_str().unwrap().to_string();
        let ask = json!({ "alpn": LITH_ALPN, "key": LITH_KEY, "networks": [net] });
        assert_eq!(
            apply(&mut s, "/api/net/forwards/approve", &json!({ "alpn": LITH_ALPN, "key": LITH_KEY, "networks": ["net_elsewhere"] }), now).status,
            400,
            "a network this machine isn't in"
        );
        assert_eq!(apply(&mut s, "/api/net/forwards/approve", &ask, now).status, 200);
        let id = with_offers(&s)["spaces"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(with_offers(&s)["spaces"][0]["offers"], json!([{ "op": "moveOwner" }]));
        let sign = |s: &mut Sim, op: &str| apply(s, "/api/net/forwards/sign", &json!({ "space": id, "op": op, "network": net }), now).status;
        assert_eq!(sign(&mut s, "shareNetwork"), 409, "the owner key's space shares into no network");
        assert_eq!(sign(&mut s, "moveOwner"), 200);
        assert_eq!(sign(&mut s, "shareNetwork"), 200);
        assert_eq!(with_offers(&s)["spaces"][0]["offers"][0]["op"], "unshareNetwork");
        assert_eq!(sign(&mut s, "unshareNetwork"), 200);
        assert_eq!(apply(&mut s, "/api/net/forwards/revoke", &json!({ "alpn": LITH_ALPN }), now).status, 200);
        assert_eq!(with_offers(&s)["spaces"], json!([]));
    }
}
