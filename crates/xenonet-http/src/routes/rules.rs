//! Who may call each route of the local API, in one table (`RULES`), and
//! what it reads or does. `admit` checks a request's row before its
//! handler runs: a route with no row is refused, so a new route can't ship
//! without one.
//!
//! **The credential.** Every row but an open one takes a credential: the
//! API credential from `<runtime>/api-<port>.cred` in
//! `x-xenonet-credential` (the command, the hooks, the MCP servers, the e2e
//! harness), the window key as the `xenonet-window-<port>` cookie Desktop
//! sets or in `x-xenonet-window` (XenoNet's page), or an actor's own token
//! as `Authorization: Bearer`, which is decided as the actor. Without one,
//! or with one that isn't this service's (whatever else came with it), the
//! answer is 401. The file keeps out other accounts and whatever can't
//! read it; an agent on this account can, so the file alone never reads
//! what matters (`Checked`).
//!
//! **Who** (`Who`), checked here unless it says the handler does:
//!
//! - `Open`: no credential; the route has a check of its own (the row says
//!   which). A hook whose process can't be seen is refused, since nothing
//!   else says who sent it.
//! - `Tray`: the tray app's key, from your own process.
//! - `Local`: the file's or the window's credential, never an actor's token.
//! - `Program`: the file's or the window's credential; `Authorization` is
//!   the caller's own, for the service it calls.
//! - `Hook`: a credential; the handler checks the process of the session
//!   the hook's body names.
//! - `Checked(scope)`: a read that matters. The window, the service's own
//!   reads, a session in x-xenonet-agent whose process passes the check,
//!   or your own terminal; decided through xenonet-authz with the process
//!   check as the agent's attestation, where an unchecked caller doesn't
//!   read it. Never an actor's token: actors read through their grants.
//! - `You`: the window, or your own terminal (not from under an agent or
//!   an actor product); never an actor.
//! - `Window`: the window's credential from the window's own process;
//!   never an actor.
//! - `Session`: a session named in x-xenonet-agent, its process checked
//!   here; the handler gets the verdict in `req.by.session`.
//! - `Actor`: an actor's token, which the handler decides as the actor
//!   (ActorCaller, through xenonet-authz), with the right the row's act
//!   names.
//!
//! A row lists the kinds it takes. With a token the caller is the actor,
//! whatever else came with it, so a token opens only the rows that list
//! `Actor`; with x-xenonet-agent, that session; else the window or the
//! file's holder.
//!
//! A layer that's off (actors, remote actors, A2A) answers 503 to anyone
//! with a credential, before who's asking is looked at: it has no routes
//! to guard.
//!
//! **What** (`Doing`): the authz act a route is, where one fits. Reads,
//! messages and handoffs are decided here for the caller found (an
//! actor's are its handler's); starts, answers and claims by the engine,
//! with the run, the ask or the project they're for. A row marked `elsewhere` is the
//! window's alone when it names another machine (`?host=`, or an id that
//! starts with `@`).

use crate::cores::{ok, reason};
use crate::ctx::Ctx;
use crate::http::{decode_uri_component, By, Reply, Req};
use serde_json::{json, Value};
use xenonet_api::cores::door::{Act, Attestation, Caller, ReadScope};

/// The header the file's credential comes in.
pub const CREDENTIAL: &str = "x-xenonet-credential";
/// The header the service's own in-process reads carry.
pub const OWN: &str = "x-xenonet-self";

/// Who may call a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Open(&'static str),
    Tray,
    Local,
    Program,
    Hook,
    Checked(ReadScope),
    You,
    Window,
    Session,
    Actor,
}

/// The acts a row names, by authz's names for them (xenonet-authz's
/// `Action`): the local door decides a message and a handoff; the rest
/// are their handlers'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Message,
    Claim,
    Handoff,
    RegisterActor,
    Start,
    Answer,
}

/// What a route reads or does, as an authz act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    /// No act fits: a setting, a theme, the layout, an integration.
    Nothing,
    /// A read, decided here.
    Read(ReadScope),
    /// A message or a handoff, decided here.
    Act(Action),
    /// A start, an answer or a claim, decided by the engine with the run,
    /// the ask or the project its paths are in.
    Engine(Action),
}

/// One route: its method (`*` for any), its path (`*` is one segment,
/// `**` the rest), who may call it, what it does, and whether it's the
/// window's alone when it names another machine.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub method: &'static str,
    pub path: &'static str,
    pub who: &'static [Who],
    pub act: Doing,
    pub elsewhere: bool,
}

use Doing::{Engine, Nothing, Read};
use ReadScope::{Map, Search, State, Transcripts};
use Who::{Checked, Hook, Local, Open, Program, Session, Tray, Window, You};

const fn r(method: &'static str, path: &'static str, who: &'static [Who], act: Doing) -> Rule {
    Rule { method, path, who, act, elsewhere: false }
}

const fn far(method: &'static str, path: &'static str, who: &'static [Who], act: Doing) -> Rule {
    Rule { method, path, who, act, elsewhere: true }
}

const LOCAL: &[Who] = &[Local];
const YOU: &[Who] = &[You];
const WINDOW: &[Who] = &[Window];
const ACTOR: &[Who] = &[Who::Actor];
const AGENTS: &[Who] = &[Session, Who::Actor];
/// Any local program, never an actor: with a token, the handler's own words
/// say what to do instead.
const PROGRAM_NOT_ACTOR: &[Who] = &[Local, Who::Actor];
const MESSAGE: Doing = Doing::Act(Action::Message);

/// Every route of the local API. The first row that matches is the
/// route's, so a path's own rows come before a pattern's.
#[rustfmt::skip]
pub const RULES: &[Rule] = &[
    // ---- open: each has a check of its own ----
    r("GET",    "/api/health", &[Open("what this XenoNet is and that it runs, for anything finding it")], Nothing),
    r("GET",    "/api/spotify/callback", &[Open("Spotify sends your browser back here; the sign-in's state, made here, is its check")], Nothing),
    r("POST",   "/api/hook/claude", &[Open("Claude Code's HTTP hooks can't carry a credential; a hook is taken only from the process of the Claude Code session its body names")], Nothing),
    r("POST",   "/api/hook/claude/listen", &[Open("Claude Code's Stop hook, over HTTP; taken only from the process of the session its body names")], Nothing),

    // ---- the tray app, with its own key ----
    r("GET",    "/api/tray/v1/status", &[Tray], Read(Map)),
    r("GET",    "/api/tray/v1/events", &[Tray], Read(Map)),
    r("POST",   "/api/tray/v1/open-console", &[Tray], Nothing),
    // Any other tray path takes the key too, so none can be probed without it.
    r("*",      "/api/tray/**", &[Tray], Nothing),

    // ---- hooks through the xenonet command ----
    r("POST",   "/api/hook/codex", &[Hook], Nothing),
    r("POST",   "/api/hook/grok", &[Hook], Nothing),

    // ---- the map, for any local surface ----
    r("GET",    "/api/graph", LOCAL, Read(Map)),
    r("GET",    "/api/live", LOCAL, Read(Map)),
    r("GET",    "/api/events", WINDOW, Read(Map)),
    r("GET",    "/api/summary", LOCAL, Read(Map)),
    r("GET",    "/api/history", LOCAL, Read(Map)),
    r("GET",    "/api/digest", LOCAL, Read(Map)),
    r("GET",    "/api/daylog", LOCAL, Read(Map)),
    r("GET",    "/api/constellation", LOCAL, Read(Map)),
    r("GET",    "/api/constellation/labels", LOCAL, Read(Map)),
    r("GET",    "/api/sessions", LOCAL, Read(Map)),
    far("GET",  "/api/session/*/stats", LOCAL, Read(Map)),
    far("GET",  "/api/mcp", LOCAL, Read(Map)),
    r("GET",    "/api/system", LOCAL, Read(Map)),
    r("GET",    "/api/spend", LOCAL, Read(Map)),
    r("GET",    "/api/spend/actors", LOCAL, Read(Map)),
    r("POST",   "/api/narrate", LOCAL, Read(Map)),
    r("GET",    "/api/runs/forks", LOCAL, Read(Map)),
    r("GET",    "/api/engine/agents", LOCAL, Read(Map)),
    r("GET",    "/api/engine/who", LOCAL, Read(Map)),

    // ---- reads that matter ----
    far("GET",  "/api/session/*/transcript", &[Checked(Transcripts)], Read(Transcripts)),
    // The edits of two sessions, with their text.
    far("GET",  "/api/collision", &[Checked(Transcripts)], Read(Transcripts)),
    r("GET",    "/api/search", &[Checked(Search)], Read(Search)),
    r("GET",    "/api/handoff", &[Checked(Transcripts)], Read(Transcripts)),
    r("GET",    "/api/engine/state", &[Checked(State)], Read(State)),
    r("GET",    "/api/delivery", &[Checked(State)], Read(State)),

    // ---- the window's console and its settings ----
    r("POST",   "/api/ack", YOU, Nothing),
    r("POST",   "/api/open", YOU, Nothing),
    r("POST",   "/api/handoff", YOU, Doing::Act(Action::Handoff)),
    r("GET",    "/api/layout", LOCAL, Nothing),
    r("POST",   "/api/layout", YOU, Nothing),
    r("DELETE", "/api/layout", YOU, Nothing),
    r("POST",   "/api/logs/page", LOCAL, Nothing),
    r("GET",    "/api/logs", YOU, Nothing),
    r("GET",    "/api/themes", LOCAL, Nothing),
    r("POST",   "/api/themes/copy", LOCAL, Nothing),
    r("POST",   "/api/themes/reveal", LOCAL, Nothing),
    r("GET",    "/api/themes/*", LOCAL, Nothing),
    r("GET",    "/api/theme", LOCAL, Nothing),
    r("POST",   "/api/theme", YOU, Nothing),
    r("GET",    "/api/environment", LOCAL, Nothing),
    r("POST",   "/api/environment", YOU, Nothing),
    r("GET",    "/api/command", LOCAL, Nothing),
    r("POST",   "/api/command", LOCAL, Nothing),
    r("GET",    "/api/drift", LOCAL, Nothing),
    r("POST",   "/api/drift/seen", LOCAL, Nothing),
    r("GET",    "/api/doctor", LOCAL, Nothing),
    r("POST",   "/api/doctor", LOCAL, Nothing),
    r("GET",    "/api/diagnose", LOCAL, Nothing),
    r("POST",   "/api/diagnose/ask", YOU, Nothing),
    r("POST",   "/api/session/rename", YOU, Nothing),
    r("GET",    "/api/workspace/root", LOCAL, Nothing),
    r("POST",   "/api/workspace/root", YOU, Nothing),
    r("DELETE", "/api/workspace/root", YOU, Nothing),
    r("POST",   "/api/workspace/check", LOCAL, Nothing),
    r("GET",    "/api/workspace/roots", LOCAL, Nothing),
    r("PUT",    "/api/workspace/roots", YOU, Nothing),
    r("GET",    "/api/workspace/app-roots", LOCAL, Nothing),
    r("PUT",    "/api/workspace/app-roots", YOU, Nothing),
    // This machine's checkouts; a candidate joins its project only by your
    // word, at the window (a folder that copies a repo's remote mustn't
    // take its project's claims, grants or intents).
    r("GET",    "/api/checkouts", LOCAL, Read(Map)),
    r("POST",   "/api/checkouts/*/confirm", WINDOW, Nothing),
    r("GET",    "/api/projects", LOCAL, Nothing),
    r("POST",   "/api/projects/rule", YOU, Nothing),
    r("DELETE", "/api/projects/rules", YOU, Nothing),
    r("POST",   "/api/projects/rescan", LOCAL, Nothing),
    r("GET",    "/api/projects/codex", LOCAL, Nothing),
    r("POST",   "/api/projects/codex", YOU, Nothing),
    r("DELETE", "/api/projects/codex", YOU, Nothing),
    r("GET",    "/api/identities", LOCAL, Nothing),
    r("GET",    "/api/identities/project", LOCAL, Nothing),
    r("POST",   "/api/identities/name", YOU, Nothing),
    r("POST",   "/api/identities/hidden", YOU, Nothing),
    r("POST",   "/api/identities/pin", YOU, Nothing),
    r("POST",   "/api/identities/rule", YOU, Nothing),
    r("POST",   "/api/identities/rescan", LOCAL, Nothing),
    r("GET",    "/api/spotify", LOCAL, Nothing),
    r("POST",   "/api/spotify/disconnect", YOU, Nothing),
    r("POST",   "/api/spotify/app", WINDOW, Nothing),
    r("POST",   "/api/spotify/connect", WINDOW, Nothing),
    r("POST",   "/api/spotify/settings", WINDOW, Nothing),
    r("POST",   "/api/spotify/player", WINDOW, Nothing),
    r("GET",    "/api/decide", LOCAL, Nothing),
    r("POST",   "/api/decide/key", WINDOW, Nothing),
    r("DELETE", "/api/decide/key", YOU, Nothing),
    r("GET",    "/api/refusals", YOU, Nothing),
    r("POST",   "/api/refusals/context", YOU, Nothing),
    r("GET",    "/api/refusals/*/request", YOU, Nothing),
    r("GET",    "/api/integrations", YOU, Nothing),
    r("GET",    "/api/integrations/history", YOU, Nothing),
    r("GET",    "/api/integrations/pi", YOU, Nothing),
    r("GET",    "/api/integrations/sandbox/review", YOU, Nothing),
    r("POST",   "/api/integrations/route/preview", WINDOW, Nothing),
    r("POST",   "/api/integrations/route/send", WINDOW, Nothing),
    r("POST",   "/api/integrations/route/outcome", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/check", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/preview", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/launch", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/inspect", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/retrieve", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/export", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/forget-review", WINDOW, Nothing),
    r("POST",   "/api/integrations/sandbox/delete", WINDOW, Nothing),
    r("POST",   "/api/integrations/pi/enable", WINDOW, Nothing),
    r("POST",   "/api/integrations/pi/import", WINDOW, Nothing),

    // ---- the engine: sessions through the MCP server, and actors ----
    r("GET",    "/api/engine/connect", LOCAL, Nothing),
    r("POST",   "/api/engine/connect", YOU, Nothing),
    r("DELETE", "/api/engine/connect", YOU, Nothing),
    r("POST",   "/api/engine/whoami", AGENTS, Read(Map)),
    r("POST",   "/api/engine/peers", AGENTS, Read(Map)),
    r("POST",   "/api/engine/who-has", AGENTS, Read(Map)),
    r("POST",   "/api/engine/send", AGENTS, MESSAGE),
    r("POST",   "/api/engine/inbox", AGENTS, Nothing),
    r("POST",   "/api/engine/claim", AGENTS, Engine(Action::Claim)),
    r("POST",   "/api/engine/release", AGENTS, Engine(Action::Claim)),
    r("POST",   "/api/engine/focus", AGENTS, Nothing),
    r("POST",   "/api/engine/channel", AGENTS, Nothing),
    r("POST",   "/api/engine/handoff", AGENTS, Doing::Act(Action::Handoff)),
    r("POST",   "/api/engine/opencode-event", AGENTS, Nothing),

    // ---- starts and the runs XenoNet starts ----
    r("POST",   "/api/start", &[Who::Actor, Session, You], Engine(Action::Start)),
    r("POST",   "/api/runs/permission", AGENTS, Nothing),
    r("GET",    "/api/runs/asks", &[Who::Actor, Window], Read(State)),
    r("POST",   "/api/runs/answer", &[Who::Actor, Window], Engine(Action::Answer)),
    r("GET",    "/api/runs/sign-in", YOU, Nothing),
    r("POST",   "/api/runs/sign-in", YOU, Nothing),
    r("DELETE", "/api/runs/sign-in", YOU, Nothing),
    r("GET",    "/api/runs/sandbox-domains", YOU, Nothing),
    r("PUT",    "/api/runs/sandbox-domains", YOU, Nothing),
    r("DELETE", "/api/runs/sandbox-domains", YOU, Nothing),
    r("GET",    "/api/runs/list", YOU, Nothing),
    r("GET",    "/api/runs/limits", YOU, Nothing),
    r("PUT",    "/api/runs/limits", YOU, Nothing),
    r("DELETE", "/api/runs/limits", YOU, Nothing),
    r("POST",   "/api/runs/stop", YOU, Nothing),
    r("GET",    "/api/cells", YOU, Nothing),
    r("GET",    "/api/runs/evidence", YOU, Nothing),
    r("GET",    "/api/cells/runs", YOU, Nothing),
    r("GET",    "/api/cells/runs/*/diff", YOU, Nothing),
    r("POST",   "/api/cells/runs/*/apply", YOU, Nothing),
    r("POST",   "/api/cells/runs/*/discard", YOU, Nothing),

    // ---- delivery's controls ----
    r("POST",   "/api/delivery/pause", YOU, Nothing),
    r("POST",   "/api/delivery/grant", YOU, Nothing),
    r("POST",   "/api/delivery/revoke", YOU, Nothing),
    r("POST",   "/api/delivery/allow", YOU, Nothing),
    r("POST",   "/api/delivery/disallow", YOU, Nothing),

    // ---- actors ----
    r("POST",   "/api/actors/you/message", WINDOW, MESSAGE),
    r("GET",    "/api/actors/you", LOCAL, Read(Map)),
    r("POST",   "/api/actors/you", WINDOW, Nothing),
    r("DELETE", "/api/actors/you", WINDOW, Nothing),
    r("GET",    "/api/actors", LOCAL, Read(Map)),
    r("POST",   "/api/actors", WINDOW, Doing::Act(Action::RegisterActor)),
    r("GET",    "/api/actors/events", LOCAL, Read(Map)),
    r("POST",   "/api/actors/events", ACTOR, Nothing),
    r("POST",   "/api/actors/register", PROGRAM_NOT_ACTOR, Nothing),
    r("GET",    "/api/actors/me", ACTOR, Nothing),
    r("DELETE", "/api/actors/me", ACTOR, Nothing),
    r("GET",    "/api/actors/me/stream", ACTOR, Nothing),
    r("POST",   "/api/actors/heartbeat", ACTOR, Nothing),
    r("POST",   "/api/actors/targets", ACTOR, Nothing),
    r("GET",    "/api/actors/wakes", YOU, Nothing),
    r("GET",    "/api/actors/requests", WINDOW, Nothing),
    r("POST",   "/api/actors/requests/*", WINDOW, Doing::Act(Action::RegisterActor)),
    r("GET",    "/api/actors/tokens", WINDOW, Nothing),
    r("GET",    "/api/actors/observers", LOCAL, Nothing),
    r("POST",   "/api/actors/observers", YOU, Nothing),
    r("GET",    "/api/actors/gateway", YOU, Nothing),
    r("POST",   "/api/actors/gateway", YOU, Nothing),
    r("POST",   "/api/actors/*/wake/test", YOU, Nothing),
    r("PUT",    "/api/actors/*/wake", WINDOW, Nothing),
    r("DELETE", "/api/actors/*/wake", YOU, Nothing),
    r("POST",   "/api/actors/*/gateway", WINDOW, Doing::Act(Action::RegisterActor)),
    r("DELETE", "/api/actors/*/gateway", YOU, Nothing),
    r("POST",   "/api/actors/*/gateway/ask", PROGRAM_NOT_ACTOR, Nothing),
    r("PUT",    "/api/actors/*/allows", WINDOW, Doing::Act(Action::RegisterActor)),
    r("DELETE", "/api/actors/*/allows", YOU, Nothing),
    r("POST",   "/api/actors/*/token", WINDOW, Doing::Act(Action::RegisterActor)),
    r("GET",    "/api/actors/*", LOCAL, Read(Map)),
    r("DELETE", "/api/actors/*", YOU, Nothing),
    r("GET",    "/api/a2a", YOU, Nothing),
    r("POST",   "/api/a2a", YOU, Nothing),
    // Outbound actors: the window registers them (with presence), and a
    // session hands one work, decided by xenonet-authz's delegate rule.
    r("GET",    "/api/a2a/outbound", YOU, Nothing),
    r("POST",   "/api/a2a/outbound/card", WINDOW, Nothing),
    r("POST",   "/api/a2a/outbound", WINDOW, Nothing),
    r("DELETE", "/api/a2a/outbound/*", YOU, Nothing),
    r("POST",   "/api/a2a/delegate", &[Session], Nothing),

    // ---- the person's intents ----
    // Making and cancelling one signs as you: the window's alone, where your
    // device signs it (anywhere else it would need your presence). Its
    // session, or an actor whose grant names it, reports on one worked
    // here, decided by the engine.
    r("GET",    "/api/intents", YOU, Nothing),
    r("POST",   "/api/intents", WINDOW, Nothing),
    r("POST",   "/api/intents/*/cancel", WINDOW, Nothing),
    r("POST",   "/api/intents/*/note", AGENTS, Nothing),
    r("POST",   "/api/intents/*/done", AGENTS, Nothing),

    // ---- remote actors' connections ----
    r("GET",    "/api/assistant", YOU, Nothing),
    r("GET",    "/api/assistant/places", YOU, Nothing),
    r("GET",    "/api/assistant/audit", YOU, Nothing),
    r("GET",    "/api/assistant/tunnels", YOU, Nothing),
    r("POST",   "/api/assistant/disable", YOU, Nothing),
    r("POST",   "/api/assistant/enable", WINDOW, Nothing),
    r("POST",   "/api/assistant/preview", WINDOW, Nothing),
    r("POST",   "/api/assistant/pair", WINDOW, Doing::Act(Action::RegisterActor)),
    r("POST",   "/api/assistant/*/tunnel", WINDOW, Nothing),
    r("POST",   "/api/assistant/*/tunnel/stop", YOU, Nothing),
    r("POST",   "/api/assistant/*/tunnel/forget", YOU, Nothing),
    r("POST",   "/api/assistant/*/tunnel/*", WINDOW, Nothing),
    r("POST",   "/api/assistant/*/revoke", YOU, Nothing),
    r("POST",   "/api/assistant/*/rotate", WINDOW, Nothing),
    r("POST",   "/api/assistant/*", WINDOW, Doing::Act(Action::RegisterActor)),

    // ---- other machines ----
    r("GET",    "/api/net/state", YOU, Read(State)),
    r("GET",    "/api/net/svc", YOU, Read(State)),
    // The actors forwarding an ALPN over this machine's endpoint, and to whom.
    r("GET",    "/api/net/forwards", YOU, Read(State)),
    // An actor's grant to forward one (Xenolith's): approving its ask is
    // issuing a grant, which asks you; turning it down or taking a grant
    // back narrows.
    r("POST",   "/api/net/forwards/approve", WINDOW, Doing::Act(Action::RegisterActor)),
    // Signing a space's entry as you (Xenolith's draft): your device signs,
    // with your presence where it widens.
    r("POST",   "/api/net/forwards/sign", WINDOW, Nothing),
    r("POST",   "/api/net/forwards/deny", YOU, Nothing),
    r("POST",   "/api/net/forwards/revoke", YOU, Nothing),
    r("POST",   "/api/net/create", YOU, Nothing),
    r("POST",   "/api/net/join", YOU, Nothing),
    r("POST",   "/api/net/leave", YOU, Nothing),
    r("POST",   "/api/net/invite", WINDOW, Nothing),
    r("POST",   "/api/net/remove", YOU, Nothing),
    r("POST",   "/api/net/replace", YOU, Nothing),
    r("POST",   "/api/net/approve", YOU, Nothing),
    r("POST",   "/api/net/svc/publish", WINDOW, Nothing),
    r("POST",   "/api/net/devices/revoke", WINDOW, Nothing),
    r("POST",   "/api/net/feeds/unfreeze", WINDOW, Nothing),
    r("POST",   "/api/net/svc/unpublish", YOU, Nothing),
    r("PUT",    "/api/net/settings", YOU, Nothing),
    r("PUT",    "/api/net/sharing", YOU, Nothing),
    r("POST",   "/api/net/relays", YOU, Nothing),
    r("POST",   "/api/net/mailboxes", YOU, Nothing),
    r("POST",   "/api/net/rekey", WINDOW, Nothing),
    r("*",      "/api/svc/**", &[Program], Nothing),

    // ---- XenoNet Dev (each answers only in a development instance) ----
    r("POST",   "/api/dev/simulate", LOCAL, Nothing),
    r("POST",   "/api/dev/control", LOCAL, Nothing),
    r("POST",   "/api/dev/capture", LOCAL, Nothing),
];

/// The row of `method` `path`, or None.
pub fn rule(method: &str, path: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| (r.method == "*" || r.method == method) && matches(r.path, path))
}

/// Whether `path` fits `pattern`: segment by segment, `*` any one that
/// isn't empty, `**` one or more to the end.
fn matches(pattern: &str, path: &str) -> bool {
    let mut want = pattern.split('/');
    let mut got = path.split('/');
    loop {
        match (want.next(), got.next()) {
            (None, None) => return true,
            (Some("**"), Some(s)) => return !s.is_empty() || got.next().is_some(),
            (Some("*"), Some(s)) if !s.is_empty() => {}
            (Some(w), Some(s)) if w == s => {}
            _ => return false,
        }
    }
}

/// What a request with no row gets: the not-found of the routes it's
/// among, as their handlers word it.
fn not_found(path: &str) -> Reply {
    let under = |p: &str| path == p || path.starts_with(&format!("{p}/"));
    if under("/api/actors") {
        return Reply::coded(404, "not-found", "XenoNet has no such route for actors");
    }
    if under("/api/assistant") {
        return Reply::coded(404, "not-found", "XenoNet has no such route for remote actors");
    }
    if under("/api/integrations") {
        return Reply::error(404, "No such integration route.");
    }
    Reply::error(404, "not found")
}

/// A layer that's off has no routes to guard: its routes answer so, to
/// anyone with a credential, before who's asking is looked at.
fn off(ctx: &Ctx, path: &str) -> Option<Reply> {
    let under = |p: &str| path == p || path.starts_with(&format!("{p}/"));
    let no = |error: &str| crate::ctx::fail(503, "off", error, &[], &json!({}));
    // The window's message goes to sessions too, actors or none.
    if under("/api/actors") && path != "/api/actors/you/message" && ctx.cores.actors.is_none() {
        return Some(no("Actors are off here (XENONET_ACTORS=off)"));
    }
    if under("/api/assistant") && ctx.cores.connections.is_none() {
        return Some(no("Actors are off here (XENONET_ACTORS=off), and remote actors with them"));
    }
    if path.starts_with("/api/a2a/") && ctx.a2a_out.get().is_none() {
        return Some(no("A2A out isn't here: actors are off"));
    }
    if path == "/api/a2a" && ctx.a2a.get().is_none() {
        return Some(no("A2A isn't here: actors are off"));
    }
    None
}

const NO_CREDENTIAL: &str =
    "XenoNet's API takes a credential: XenoNet's own programs read it from api-<port>.cred in its runtime folder (x-xenonet-credential), its window has its own, and an actor brings its token";
const ACTOR_WINDOW: &str = "this is for XenoNet's own window, and an actor can't do it";
const ACTOR_YOURS: &str = "this is yours to do, and an actor can't do it";
const ACTOR_LOCAL: &str = "an actor's token doesn't open this: an actor reads and acts only through the routes its grant covers";
const NO_SESSION: &str = "say which session is calling, in x-xenonet-agent (claude:<session id> or codex:<thread id>)";
const NOT_WINDOW: &str = "this is for XenoNet's own window, and the request didn't come with its key";

fn refused(status: u16, code: &str, error: impl Into<String>) -> Reply {
    Reply::coded(status, code, error)
}

/// The credentials a request came with, as they check out, and whether
/// one it came with isn't this service's (a wrong one is refused, whatever
/// else came with it).
struct Creds {
    window: bool,
    file: bool,
    own: bool,
    token: bool,
    wrong: bool,
}

/// The window key in the page's cookie, `xenonet-window-<port>`.
fn cookie_key(req: &Req, port: u16) -> Option<&str> {
    let name = format!("xenonet-window-{port}");
    req.header("cookie")?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
}

impl Creds {
    fn of(ctx: &Ctx, req: &Req) -> Creds {
        let key = &ctx.window_key;
        let (header, cookie) = (req.header("x-xenonet-window"), cookie_key(req, ctx.config.port));
        let (file, own) = (req.header(CREDENTIAL), req.header(OWN));
        let wrong = header.is_some_and(|h| !key.matches(Some(h)))
            || cookie.is_some_and(|c| !key.matches(Some(c)))
            || file.is_some_and(|f| !ctx.api_key.matches(Some(f)))
            || own.is_some_and(|o| !ctx.self_key.matches(Some(o)));
        Creds {
            window: key.matches(header) || key.matches(cookie),
            file: ctx.api_key.matches(file),
            own: ctx.self_key.matches(own),
            token: req.header("authorization").is_some(),
            wrong,
        }
    }
}

/// Whether a request names another machine: `?host=`, or an id (in the
/// path, or `?a=` / `?b=`) that starts with `@`.
fn names_elsewhere(ctx: &Ctx, req: &Req) -> bool {
    // An agent by an agt_ that isn't this machine's is another machine's;
    // an id that starts with @ is another machine's node.
    let far = |s: &str| {
        decode_uri_component(s)
            .is_some_and(|d| d.starts_with('@') || (xenonet_model::ids::AgentId::parse(&d).is_ok() && ctx.cores.engine.session_of_agent(&d).ok().flatten().is_none()))
    };
    req.param("host").is_some_and(|h| !h.is_empty()) || ["a", "b"].iter().any(|k| req.param(k).is_some_and(far)) || req.path.split('/').any(far)
}

/// Decides `act` for `caller` at this machine's local door (the
/// composition root's, through xenonet-authz): Ok, or why not.
fn decide(ctx: &Ctx, caller: &Caller, act: Act) -> Result<(), String> {
    ctx.cores.door.decide(caller, act, ctx.now())
}

fn act_of(doing: Doing) -> Option<Act> {
    match doing {
        Read(scope) => Some(Act::Read(scope)),
        Doing::Act(Action::Message) => Some(Act::Message),
        Doing::Act(Action::Handoff) => Some(Act::Handoff),
        _ => None,
    }
}

/// How a session's verdict counts: checked, unless the check passed
/// because nothing could be seen.
pub(crate) fn attestation_of(verdict: &Value) -> Attestation {
    if verdict.get("checked") == Some(&Value::Bool(false)) {
        Attestation::Unchecked
    } else {
        Attestation::ProcessChecked
    }
}

fn scope_words(scope: ReadScope) -> &'static str {
    match scope {
        Map => "the map",
        Transcripts => "what sessions said",
        Search => "a search of what sessions said",
        State => "this machine's messages, deliveries and network",
    }
}

/// The routes a throwaway test service (docs/design/test-identity.md) opens
/// to the API credential alone, as if from the window: forming and leaving
/// a network of test machines, which asks the person where there is one.
/// Then relays, mailboxes and sharing, which widen what the network
/// reaches and so ask the test person too. Never another row; `PUT
/// settings` with `start` set to `delegate`, which issues a person's
/// delegation, and a relay named `n0`, which is n0's public relays, are
/// refused in the handler.
#[cfg(feature = "throwaway")]
pub const THROWAWAY_ROUTES: [(&str, &str); 10] = [
    ("POST", "/api/net/create"),
    ("POST", "/api/net/join"),
    ("POST", "/api/net/invite"),
    ("POST", "/api/net/approve"),
    ("POST", "/api/net/leave"),
    ("POST", "/api/net/remove"),
    ("PUT", "/api/net/settings"),
    ("POST", "/api/net/relays"),
    ("POST", "/api/net/mailboxes"),
    ("PUT", "/api/net/sharing"),
];

/// What a marked caller is told.
pub const MARKED_WORDS: &str =
    "a network that isn't shown everything reached this session, so it may only look around, message and answer within what that network is shown, accept a handoff and ask the person: ask the person to do anything else";

/// The routes a marked session or actor may use: nothing else (a start, a
/// delegation, an intent, a claim or a focus note, a handoff offer's other
/// routes, reads of what sessions said) is open to it.
pub const MARKED_MAY: &[(&str, &str)] = &[
    ("POST", "/api/engine/whoami"),
    ("POST", "/api/engine/peers"),
    ("POST", "/api/engine/who-has"),
    ("POST", "/api/engine/send"),
    ("POST", "/api/engine/inbox"),
    ("POST", "/api/engine/release"),
    ("POST", "/api/engine/handoff"),
    ("POST", "/api/engine/channel"),
    ("POST", "/api/runs/permission"),
    ("GET", "/api/actors/me"),
    ("GET", "/api/actors/me/stream"),
    ("POST", "/api/actors/heartbeat"),
];

pub fn marked_may(method: &str, path: &str) -> bool {
    MARKED_MAY.iter().any(|(m, p)| *m == method && *p == path)
}

/// The session or actor a request says it is: x-xenonet-agent (an agt_ is
/// mapped to its session) or an actor's token. Not yet checked: a request
/// that names a marked caller is held to the marked rules either way.
fn named_caller(ctx: &Ctx, req: &Req) -> Option<String> {
    if let Some(n) = req.header("x-xenonet-agent") {
        let n = if n.starts_with("agt_") { ctx.cores.engine.session_of_agent(n).ok().flatten()? } else { n.to_string() };
        return Some(n);
    }
    let token = req.header("authorization").and_then(|raw| xenonet_api::bearer::bearer_of(raw).map(str::to_string))?;
    let auth = ctx.cores.registration.as_ref()?.authenticate(&token);
    (auth["ok"] == json!(true)).then(|| auth["id"].as_str().map(str::to_string)).flatten()
}

/// Checks a request against its row before its handler runs, and fills
/// in `req.by`: Ok to go on, or the refusal to answer.
pub async fn admit(ctx: &Ctx, req: &mut Req) -> Result<(), Reply> {
    let Some(row) = rule(&req.method, &req.path) else { return Err(not_found(&req.path)) };
    let has = |w: Who| row.who.contains(&w);
    if row.who.iter().any(|w| matches!(w, Open(_))) {
        return Ok(());
    }
    if has(Tray) {
        return tray(ctx, req).await.map(|()| req.by.tray = true);
    }
    let creds = Creds::of(ctx, req);
    let program_only = row.who.iter().all(|w| matches!(w, Program | Hook));
    if creds.wrong || !(creds.window || creds.file || creds.own || (creds.token && !program_only)) {
        return Err(refused(401, "credential", NO_CREDENTIAL));
    }
    if let Some(r) = off(ctx, &req.path) {
        return Err(r);
    }
    // A marked session or actor (a network not shown everything reached it)
    // may use only the routes `MARKED_MAY` lists: everything else, new
    // routes included, is refused to it before its row is looked at.
    if !row.who.iter().all(|w| matches!(w, Program | Hook)) {
        if let Some(id) = named_caller(ctx, req) {
            if !marked_may(&req.method, &req.path) && ctx.cores.engine.marked(&id) {
                return Err(refused(403, "marked", MARKED_WORDS));
            }
        }
    }
    let mut by = By { not_window: NOT_WINDOW.into(), ..By::default() };
    if creds.window {
        if creds.token {
            by.not_window = ACTOR_WINDOW.into();
        } else {
            let seen = ctx.cores.verify.window(req.peer).await;
            by.window = ok(&seen);
            if !by.window {
                by.not_window = reason(&seen);
            }
        }
    }
    // A throwaway test service takes the API credential alone, from its own
    // container, for the routes that form its network. Only `by.window` is
    // set: nothing else about who is calling changes.
    #[cfg(feature = "throwaway")]
    if ctx.config.throwaway && creds.file && !creds.token && !creds.wrong && THROWAWAY_ROUTES.iter().any(|(m, p)| *m == req.method && *p == req.path) {
        by.window = true;
    }
    if row.elsewhere && !by.window && names_elsewhere(ctx, req) {
        return Err(crate::routes::hosts::window_only_reply());
    }
    let caller = who(ctx, req, row, &creds, &mut by).await?;
    // The act, for whoever isn't an actor: an actor's is its handler's.
    if let (Some(caller), Some(act)) = (caller, act_of(row.act)) {
        if let Err(why) = decide(ctx, &caller, act) {
            return Err(refused(403, "not-allowed", why));
        }
    }
    req.by = by;
    Ok(())
}

/// Who the caller is by the row's kinds: the caller authz decides the act
/// for (None for an actor, whose handler decides), or the refusal.
async fn who(ctx: &Ctx, req: &Req, row: &Rule, creds: &Creds, by: &mut By) -> Result<Option<Caller>, Reply> {
    let has = |w: Who| row.who.contains(&w);
    let checked = row.who.iter().find_map(|w| if let Checked(s) = w { Some(*s) } else { None });
    // With a token, the caller is the actor.
    if creds.token && !row.who.iter().all(|w| matches!(w, Program | Hook)) {
        if has(Who::Actor) {
            return Ok(None);
        }
        if has(Local) {
            return Err(refused(403, "not-allowed", ACTOR_LOCAL));
        }
        return Err(refused(403, "yours", if has(Window) && !has(You) { ACTOR_WINDOW } else { ACTOR_YOURS }));
    }
    // A session that says who it is, checked against its process.
    if (has(Session) || checked.is_some()) && !creds.token {
        // An agent's own id (agt_…) is mapped to its session at the edge.
        let named = req.header("x-xenonet-agent").map(str::to_string);
        let named = match named {
            Some(n) if n.starts_with("agt_") => ctx.cores.engine.session_of_agent(&n).ok().flatten(),
            n => n,
        };
        if let Some(me) = named.filter(|m| ctx.cores.apps.is_session_id(m)) {
            let verdict = ctx.cores.verify.check(req.peer, &me, false).await;
            if !ok(&verdict) {
                return Err(Reply::send(403, &json!({ "error": verdict.get("reason").cloned().unwrap_or(Value::Null) }), &[]));
            }
            let attestation = attestation_of(&verdict);
            by.session = Some((me.clone(), verdict));
            if has(Session) || checked.is_some() {
                return Ok(Some(Caller::Agent(me, attestation)));
            }
        }
    }
    if has(Local) || has(Program) || has(Hook) {
        return Ok(Some(if by.window || creds.own { Caller::Machine } else { Caller::Agent(String::new(), Attestation::Unchecked) }));
    }
    if by.window && (has(Window) || has(You) || checked.is_some()) {
        return Ok(Some(Caller::Machine));
    }
    if let Some(scope) = checked {
        if creds.own {
            return Ok(Some(Caller::Machine));
        }
        let you = ctx.cores.verify.person(req.peer).await;
        if ok(&you) {
            return Ok(Some(Caller::Machine));
        }
        let caller = Caller::Agent(String::new(), Attestation::Unchecked);
        let why = decide(ctx, &caller, Act::Read(scope)).err().unwrap_or_default();
        return Err(refused(
            403,
            "checked",
            format!("{why}: {} reads only from XenoNet's window, a session XenoNet can check (x-xenonet-agent), or your own terminal, and {}", scope_words(scope), reason(&you)),
        ));
    }
    if has(You) {
        let you = ctx.cores.verify.person(req.peer).await;
        return if ok(&you) { Ok(Some(Caller::Machine)) } else { Err(refused(403, "yours", reason(&you))) };
    }
    if has(Window) {
        return Err(refused(403, "yours", by.not_window.clone()));
    }
    // An actor's row without its token: the handler says it takes one,
    // and a session's row without a session says which it needs.
    if has(Who::Actor) {
        return Ok(None);
    }
    Err(Reply::error(400, NO_SESSION))
}

/// The tray's routes: its key, never an actor's token, from your own
/// process.
async fn tray(ctx: &Ctx, req: &Req) -> Result<(), Reply> {
    let no = |error: &str| Reply::send(403, &json!({ "error": error, "code": "tray" }), &[]);
    if req.header("authorization").is_some() {
        return Err(no("this is for XenoNet's tray app, and an actor can't use it"));
    }
    if !ctx.tray_key.matches(req.header("x-xenonet-tray")) {
        return Err(no("this is for XenoNet's tray app, and the request didn't come with its key"));
    }
    let you = ctx.cores.verify.person(req.peer).await;
    if !ok(&you) {
        return Err(refused(403, "yours", reason(&you)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "throwaway")]
    use crate::config::Config;
    #[cfg(feature = "throwaway")]
    use std::sync::Arc;

    #[test]
    fn patterns_fit_segment_by_segment() {
        assert!(matches("/api/actors/*/wake", "/api/actors/wren/wake"));
        assert!(!matches("/api/actors/*/wake", "/api/actors//wake"), "a segment isn't empty");
        assert!(!matches("/api/actors/*", "/api/actors/wren/wake"));
        assert!(matches("/api/svc/**", "/api/svc/desk/notes/a/b"));
        assert!(matches("/api/svc/**", "/api/svc/desk"));
        assert!(!matches("/api/svc/**", "/api/svc/"));
        assert!(!matches("/api/graph", "/api/graph/"));
    }

    #[test]
    fn every_route_has_one_first_row_and_a_path_without_one_is_refused() {
        assert_eq!(rule("GET", "/api/actors/you").unwrap().who, &[Local]);
        assert_eq!(rule("POST", "/api/actors/you/message").unwrap().who, &[Window]);
        assert_eq!(rule("GET", "/api/actors/wren").unwrap().act, Read(Map));
        assert_eq!(rule("GET", "/api/cells").unwrap().who, &[You], "the person's wall is the person's to read, and not from under an agent");
        for (m, p) in [
            ("GET", "/api/runs/evidence"),
            ("GET", "/api/cells/runs"),
            ("GET", "/api/cells/runs/cell_x/diff"),
            ("POST", "/api/cells/runs/cell_x/apply"),
            ("POST", "/api/cells/runs/cell_x/discard"),
        ] {
            assert_eq!(rule(m, p).unwrap().who, &[You], "{m} {p}: what a cell brought back is the person's to look at and take in, never an agent's");
        }
        // A sign-in, for either app (Codex's is the same route, with app=codex), is the person's own and never an agent's.
        for m in ["GET", "POST", "DELETE"] {
            assert_eq!(rule(m, "/api/runs/sign-in").unwrap().who, &[You], "{m}: the key or token XenoNet's runs sign in with is the person's to give, and not from under an agent");
        }
        // What bounds a run, and what stops it, is out of reach of every run.
        for (m, p) in [("GET", "/api/runs/list"), ("GET", "/api/runs/limits"), ("PUT", "/api/runs/limits"), ("DELETE", "/api/runs/limits"), ("POST", "/api/runs/stop")] {
            assert_eq!(rule(m, p).unwrap().who, &[You], "{m} {p}: the limits on runs and the off-switch are the person's, and not from under an agent");
        }
        assert_eq!(rule("POST", "/api/assistant/gr_0123456789abcdef01234567/tunnel/stop").unwrap().who, &[You]);
        assert_eq!(rule("POST", "/api/assistant/gr_0123456789abcdef01234567/tunnel/start").unwrap().who, &[Window]);
        assert_eq!(rule("PATCH", "/api/svc/desk/notes/x").unwrap().who, &[Program]);
        assert_eq!(rule("POST", "/api/checkouts/chk_x/confirm").unwrap().who, &[Window], "a checkout joins its project by the person's word alone");
        assert_eq!(rule("GET", "/api/net/forwards").unwrap().who, &[You], "who forwards what is the owner's to read");
        assert_eq!(rule("POST", "/api/net/forwards/approve").unwrap().who, &[Window], "a forward grant is issued at the window alone");
        assert_eq!(rule("POST", "/api/net/forwards/approve").unwrap().act, Doing::Act(Action::RegisterActor));
        assert_eq!(rule("POST", "/api/net/forwards/revoke").unwrap().who, &[You]);
        assert_eq!(rule("POST", "/api/net/forwards/sign").unwrap().who, &[Window], "the person's device signs at the window alone");
        // No row, no route: a path made up now, or a method a path doesn't take.
        assert!(rule("GET", "/api/brand-new").is_none());
        assert!(rule("PUT", "/api/graph").is_none());
        assert!(rule("GET", "/api/projects/rules").is_none());
        assert_eq!(not_found("/api/actors/x/y/z").body_json()["code"], "not-found");
        assert_eq!(not_found("/api/brand-new").body_json(), json!({ "error": "not found" }));
        // Every row says who; the open ones are these, each with its reason.
        assert!(RULES.iter().all(|r| !r.who.is_empty()));
        let open: Vec<&str> = RULES.iter().filter(|r| r.who.iter().any(|w| matches!(w, Open(why) if !why.is_empty()))).map(|r| r.path).collect();
        assert_eq!(open, ["/api/health", "/api/spotify/callback", "/api/hook/claude", "/api/hook/claude/listen"]);
        // Rows are each other's only once: no row is shadowed by one above it.
        for (i, row) in RULES.iter().enumerate() {
            let probe = row.path.replace("**", "x/y").replace('*', "x");
            let method = if row.method == "*" { "GET" } else { row.method };
            let first = RULES.iter().position(|r| (r.method == "*" || r.method == method) && matches(r.path, &probe)).unwrap();
            assert!(first == i || RULES[first].path != row.path, "{} {} is shadowed by row {first}", row.method, row.path);
        }
    }

    #[test]
    fn another_machine_is_named_by_host_an_agt_not_its_own_or_an_at_id() {
        let ctx = Ctx::for_tests(crate::cores::Cores::pending(true, true));
        let named = |target: &str| names_elsewhere(&ctx, &Req::fake("GET", target, &[], None));
        assert!(named("/api/session/agt_abcdefghijklmnopqrstuvwxyz234567/transcript"), "an agt_ this machine doesn't have");
        assert!(named("/api/mcp?server=x&host=desk"));
        assert!(!named("/api/mcp?server=x&host="));
        assert!(named("/api/session/%40desk%3Aclaude%3Aabc/transcript"));
        assert!(named("/api/collision?a=%40desk:claude:a&b=claude:b"));
        assert!(!named("/api/session/claude%3Aabc/transcript"));
    }

    #[test]
    fn the_cookie_is_found_by_its_port() {
        let req = Req::fake("GET", "/api/graph", &[("cookie", "a=b; xenonet-window-47840=k1;xenonet-window-47842=k2")], None);
        assert_eq!(cookie_key(&req, 47842), Some("k2"));
        assert_eq!(cookie_key(&req, 47840), Some("k1"));
        assert_eq!(cookie_key(&req, 1), None);
    }

    #[cfg(feature = "throwaway")]
    /// A service in the throwaway mode (or not), and a request with its
    /// API credential, the one a program in the container holds.
    fn throwaway_ctx(on: bool) -> Arc<Ctx> {
        let mut config = Config::from(&["--demo".to_string()], &|k: &str| (k == "HOME" || k == "USERPROFILE").then(|| "/home/nova".to_string()));
        config.throwaway = on;
        Arc::new(Ctx::new(config, "0.0.0".into(), crate::cores::Cores::pending(true, true), xenonet_os::log::Log::new(None, "service", None, None, "/home/nova", 1 << 20)))
    }

    #[cfg(feature = "throwaway")]
    async fn admitted(ctx: &Ctx, method: &str, path: &str, extra: &[(&str, &str)]) -> Result<Req, Reply> {
        let mut headers = vec![(CREDENTIAL, ctx.api_key.reveal())];
        headers.extend_from_slice(extra);
        let mut req = Req::fake(method, path, &headers, None);
        admit(ctx, &mut req).await.map(|()| req)
    }

    #[cfg(feature = "throwaway")]
    #[tokio::test]
    async fn in_the_throwaway_mode_the_api_credential_alone_reaches_the_listed_net_routes_as_the_window() {
        let ctx = throwaway_ctx(true);
        for (method, path) in THROWAWAY_ROUTES {
            let req = admitted(&ctx, method, path, &[]).await.unwrap_or_else(|_| panic!("{method} {path} is open to the credential in the mode"));
            assert!(req.by.window, "{method} {path} asks the person, so it takes the window's word");
        }
        // Without the mode the same call is refused as it is today.
        let plain = throwaway_ctx(false);
        for (method, path) in THROWAWAY_ROUTES {
            assert!(admitted(&plain, method, path, &[]).await.is_err(), "{method} {path} stays the person's with no mode");
        }
    }

    #[cfg(feature = "throwaway")]
    #[tokio::test]
    async fn the_throwaway_mode_opens_nothing_else_and_nothing_to_another_credential() {
        let ctx = throwaway_ctx(true);
        for (method, path) in [
            ("POST", "/api/runs/sign-in"),
            ("GET", "/api/cells"),
            ("POST", "/api/doctor"),
            ("POST", "/api/net/rekey"),
            ("POST", "/api/net/forwards/approve"),
            ("POST", "/api/net/forwards/sign"),
            ("POST", "/api/net/replace"),
            ("POST", "/api/net/svc/publish"),
            ("POST", "/api/assistant/gr_0123456789abcdef01234567/tunnel/start"),
        ] {
            let by = admitted(&ctx, method, path, &[]).await.map(|r| r.by.window);
            assert!(!matches!(by, Ok(true)), "{method} {path} isn't opened by the mode");
        }
        // A token with it, or a wrong credential, opens nothing.
        let (method, path) = THROWAWAY_ROUTES[0];
        let with_token = admitted(&ctx, method, path, &[("authorization", "Bearer x")]).await.map(|r| r.by.window);
        assert!(!matches!(with_token, Ok(true)), "an actor's token never takes the window's word");
        let mut req = Req::fake(method, path, &[(CREDENTIAL, "not-the-credential")], None);
        assert!(admit(&ctx, &mut req).await.is_err());
        let mut req = Req::fake(method, path, &[], None);
        assert!(admit(&ctx, &mut req).await.is_err(), "no credential at all");
    }

    #[cfg(feature = "throwaway")]
    #[tokio::test]
    async fn the_throwaway_mode_opens_relays_mailboxes_and_sharing_to_the_credential_alone() {
        let ctx = throwaway_ctx(true);
        for (method, path) in [("POST", "/api/net/relays"), ("POST", "/api/net/mailboxes"), ("PUT", "/api/net/sharing")] {
            assert!(THROWAWAY_ROUTES.contains(&(method, path)), "{method} {path} is listed");
            let req = admitted(&ctx, method, path, &[]).await.unwrap_or_else(|_| panic!("{method} {path} is open to the credential in the mode"));
            assert!(req.by.window, "{method} {path} takes the window's word");
            let with_token = admitted(&ctx, method, path, &[("authorization", "Bearer x")]).await.map(|r| r.by.window);
            assert!(!matches!(with_token, Ok(true)), "{method} {path}: a token never takes the window's word");
            let mut wrong = Req::fake(method, path, &[(CREDENTIAL, "not-the-credential")], None);
            assert!(admit(&ctx, &mut wrong).await.is_err(), "{method} {path}: a wrong credential");
            assert!(admitted(&throwaway_ctx(false), method, path, &[]).await.is_err(), "{method} {path}: no mode, no change");
        }
    }

    #[cfg(feature = "throwaway")]
    #[test]
    fn the_throwaway_list_is_net_routes_the_person_alone_does() {
        for (method, path) in THROWAWAY_ROUTES {
            assert!(path.starts_with("/api/net/"), "{path}");
            let row = rule(method, path).unwrap_or_else(|| panic!("{method} {path} has a row"));
            assert!(row.who.iter().all(|w| matches!(w, You | Window)), "{method} {path} is the person's today");
            assert_eq!(row.act, Nothing, "{method} {path} names no authz act of its own");
        }
    }
}

/// What a session that asks for a read is not shown of what a partly
/// shared network reached: whether the caller is a session (the window
/// keeps everything), and the redactions themselves.
pub fn agent_caller(req: &Req) -> bool {
    req.by.session.is_some() && !req.by.window
}

/// The words a marked session's title and the reads of it give instead.
pub const GUEST_TITLE: &str = "a session a guest network reached";

/// The engine's state for an agent: a guest's messages are left out, and a
/// marked session is shown without what it wrote about itself.
pub fn redact_state(v: &mut Value, marked: impl Fn(&str) -> bool) {
    if let Some(m) = v["messages"].as_array_mut() {
        m.retain(|m| m["guest"] != json!(true));
    }
    for a in v["agents"].as_array_mut().into_iter().flatten() {
        if a["id"].as_str().is_some_and(&marked) || a["marked"] == json!(true) {
            a["title"] = json!(GUEST_TITLE);
            for k in ["focus", "branch", "cwd", "project", "question", "lastMessage", "stuck"] {
                a[k] = Value::Null;
            }
            a["claims"] = json!([]);
            a["editing"] = json!(0);
        }
    }
}

/// Search hits and delivery records of marked sessions are left out of an
/// agent's reads: `fields` name where a record says which session it is of.
pub fn without_marked(list: &mut Value, fields: &[&str], marked: impl Fn(&str) -> bool) {
    if let Some(a) = list.as_array_mut() {
        a.retain(|r| !fields.iter().any(|f| r[*f].as_str().is_some_and(&marked)));
    }
}

#[cfg(test)]
mod guest_reads {
    use super::*;

    #[test]
    fn an_agents_reads_leave_out_a_guests_messages_and_marked_sessions() {
        let marked = |id: &str| id == "claude:m";
        let mut v = json!({
            "agents": [{ "id": "claude:m", "title": "do the guest's thing", "focus": "x", "branch": "b", "claims": [{}], "editing": 2 }, { "id": "claude:p", "title": "tidy", "branch": "main" }],
            "messages": [{ "id": 1, "text": "from a guest", "guest": true }, { "id": 2, "text": "hello" }],
        });
        redact_state(&mut v, marked);
        assert!(!v.to_string().contains("guest's thing") && !v.to_string().contains("from a guest"), "{v}");
        assert_eq!((v["agents"][0]["title"].as_str(), v["agents"][0]["branch"].clone()), (Some(GUEST_TITLE), Value::Null));
        assert_eq!((v["agents"][1]["title"].as_str(), v["messages"][0]["text"].as_str()), (Some("tidy"), Some("hello")), "the control");
        let mut hits = json!([{ "sessionId": "claude:m", "snippet": "secret" }, { "sessionId": "claude:p", "snippet": "fine" }]);
        without_marked(&mut hits, &["sessionId"], marked);
        assert_eq!(hits.as_array().map(Vec::len), Some(1));
        assert_eq!(hits[0]["snippet"], "fine");
    }
}
