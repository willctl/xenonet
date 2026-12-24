//! The engine (core/engine/engine.js), connecting agents
//! (core/engine/connect.js), the process checks (core/engine/verify.js over
//! core/procs.js) and a Claude Code channel's queue
//! (core/delivery/channel.js), as the routes call them.

use super::{pending, refused, Pending, R};
use crate::peer::Peer;
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

const ENGINE: &str = "core/engine/engine.js";
const CONNECT: &str = "core/engine/connect.js";
const VERIFY: &str = "core/engine/verify.js";
const CHANNEL: &str = "core/delivery/channel.js";

#[async_trait]
pub trait Engine: Send + Sync {
    /// What the engine wants a hook's agent to hear, or None. `hook`,
    /// `inbox` and `listen` may take the caller's messages: one dropped
    /// before it answers stops waiting, and what it took is unread again.
    async fn hook(&self, _app: &str, _event: Option<&str>, _body: &Value) -> R<Option<Value>> {
        pending(ENGINE)
    }
    /// What the engine does once the service is up, whether or not the actors layer is on: the
    /// checks of runs for others that a stopped service left are taken up again.
    fn resume(&self) {}
    async fn snapshot(&self) -> R<Value> {
        pending(ENGINE)
    }
    async fn agents(&self) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.whoHas(me, path)`, me null for a person asking.
    async fn who_has(&self, _me: Option<&str>, _path: &str) -> R<Value> {
        pending(ENGINE)
    }
    async fn whoami(&self, _me: &str) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.peers(me, { scope })`.
    async fn peers(&self, _me: &str, _scope: &str) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.send(me, { to, text, replyTo }, extra)`: `msg` holds to,
    /// text and replyTo as the route took them; `extra` the envelope.
    async fn send(&self, _me: &str, _msg: Value, _extra: Option<Value>) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.inbox(me, { waitMs })`.
    async fn inbox(&self, _me: &str, _wait: Duration) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.claim(me, { paths, note, minutes })`.
    async fn claim(&self, _me: &str, _args: Value) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.release(me, { paths })`, paths null for all of them.
    async fn release(&self, _me: &str, _paths: Value) -> R<Value> {
        pending(ENGINE)
    }
    async fn set_focus(&self, _me: &str, _text: Value) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.touch(me, { app, cwd, via, pid })`.
    fn touch(&self, _me: &str, _info: Value) -> R<()> {
        pending(ENGINE)
    }
    /// The session an agent of this machine's is (`agt_…` to
    /// `<app>:<vendor id>`), what the edge maps an agent's id to; None for
    /// one that isn't this machine's or isn't known.
    fn session_of_agent(&self, _id: &str) -> R<Option<String>> {
        pending(ENGINE)
    }
    /// Whether a session or actor of this machine is marked: a network not
    /// shown everything reached it, so it may use only what the door allows
    /// a marked caller. Unknown counts as marked.
    fn marked(&self, _id: &str) -> bool {
        false
    }
    /// The machine (its host id) another machine's agent is on, by its
    /// `agt_`: as its presence lists it, else the machine whose feed first
    /// named it. None for this machine's own or an unknown one.
    fn host_of_agent(&self, _id: &str) -> Option<String> {
        None
    }
    /// `engine.view(me)`, the agent as the engine sees it (its title).
    async fn view(&self, _me: &str) -> R<Option<Value>> {
        pending(ENGINE)
    }
    /// `engine.listen(me, { ms })`: a message for a session's Stop hook,
    /// waiting up to `wait`. `{ decision, reason }`, or None.
    async fn listen(&self, _me: &str, _wait: Duration) -> R<Option<Value>> {
        pending(ENGINE)
    }
    /// A handoff (docs/design/network.md, section 11): offered with
    /// `{ to, host, goal, done, next, files, branch, commit }`, taken with
    /// `{ accept }`, or with neither, the ones open to `me`. `extra` holds
    /// the envelope, as send's does.
    async fn handoff(&self, _me: &str, _args: Value, _extra: Option<Value>) -> R<Value> {
        pending(ENGINE)
    }
    /// A new session, here or on another machine (`POST /api/start`): `by`
    /// is who asks ({ kind, id, title }), `req` the request ({ machine?,
    /// folder?, app?, mode?, prompt }), `strong` whether you were checked
    /// by the window key. The first answer: started here, or sent there.
    async fn start(&self, _by: Value, _req: Value, _strong: bool) -> R<Value> {
        pending(ENGINE)
    }
    /// XenoNet's runs' sign-in for `app` (`xenonet runs`; `claude`'s token or
    /// `codex`'s API key): `action` is status, sign-in (with the token or
    /// key you pasted) or forget. Never the token or key back.
    async fn runs_sign_in(&self, _app: &str, _action: &str, _token: &str) -> R<Value> {
        pending(ENGINE)
    }
    /// The domains a sandboxed run that isn't the person's own may reach
    /// (`xenonet runs domains`): `action` is status, set (with `domains`)
    /// or clear. `{ domains }` back.
    async fn runs_sandbox_domains(&self, _action: &str, _domains: Vec<String>) -> R<Value> {
        pending(ENGINE)
    }
    /// What runs here unattended, its limits and its off-switch (`xenonet runs
    /// list|limits|stop`): `action` is list, limits, set-limits (`minutes`,
    /// `steps`), clear-limits, stop (`run`) or stop-all.
    async fn runs_bounds(&self, _action: &str, _body: Value) -> R<Value> {
        pending(ENGINE)
    }
    /// What XenoNet noted of the runs in an app's sandbox as they printed
    /// (`xenonet runs signs`): `{ runs: [{ run, session, signs, kept }] }`.
    async fn run_evidence(&self) -> R<Value> {
        pending(ENGINE)
    }
    /// The person's wall, and the cell prepared behind it if there is one
    /// (`xenonet cells`): `{ wall, supported, prepared, check }`.
    async fn cells(&self) -> R<Value> {
        pending(ENGINE)
    }
    /// What a run in a cell brought back, for you to look at and take in
    /// (`xenonet cells runs|diff|apply|discard`): `action` is `list`, `diff`,
    /// `apply` (with `leaveHeldOut` in `body`) or `discard`, and `id` the run.
    async fn cell_runs(&self, _action: &str, _id: &str, _body: Value) -> R<Value> {
        pending(ENGINE)
    }
    /// A run's permission prompt (the xenonet MCP server's `permission`
    /// tool), from `me`, titled `title`, with how the route's process check
    /// found the caller (`by`): held until you answer. The answer Claude
    /// Code takes; refused (403) for a caller that isn't a run XenoNet
    /// started.
    async fn permission(&self, _me: &str, _title: Option<String>, _body: Value, _by: crate::cores::door::Attestation) -> R<Value> {
        pending(ENGINE)
    }
    /// The permission prompts waiting: this machine's and the others'.
    async fn asks(&self) -> R<Value> {
        pending(ENGINE)
    }
    /// Your Allow or Deny for one: { host }, the machine it's on when it's
    /// another's (where the answer goes), else null.
    async fn answer(&self, _id: &str, _decision: &str) -> R<Value> {
        pending(ENGINE)
    }
    /// This machine's actor's Allow or Deny, by the token it called with:
    /// { host } as `answer` gives it.
    async fn answer_as(&self, _token: &str, _id: &str, _decision: &str) -> R<Value> {
        pending(ENGINE)
    }
    /// What this machine's actor `slug` may Allow of the prompts it
    /// answers (`{ sessions, kinds, until }`), or none (null). Widening
    /// asks for the person there, so `at_window` says it came from the
    /// window.
    async fn actor_allows(&self, _slug: &str, _scope: Value, _at_window: bool) -> R<Value> {
        pending(ENGINE)
    }
    /// Another machine's ask, once the answer's frame is on its way: taken
    /// off this console.
    async fn answer_sent(&self, _id: &str, _decision: &str) -> R<()> {
        pending(ENGINE)
    }
    /// The copies of sessions XenoNet forked to answer messages, each with
    /// the session it came from: { forks: [{ child, parent }] }.
    async fn forks(&self) -> R<Value> {
        pending(ENGINE)
    }
    /// `engine.listening`, the sessions listening after a turn, as
    /// [agent, until] pairs.
    fn listening(&self) -> R<Vec<(String, Value)>> {
        pending(ENGINE)
    }
}

#[async_trait]
pub trait Connect: Send + Sync {
    async fn preview(&self) -> R<Value> {
        pending(CONNECT)
    }
    async fn apply(&self, _apps: Value) -> R<Value> {
        pending(CONNECT)
    }
    /// XenoNet out of the apps named, or of every one (null).
    async fn remove(&self, _apps: Value) -> R<Value> {
        pending(CONNECT)
    }
    /// XenoNet's hooks and its MCP server out of the folder `root`, which
    /// she named for `app` and has taken away. `{ app, root, hooks:
    /// "removed" }`.
    async fn remove_root(&self, _app: &str, _root: &str) -> R<Value> {
        pending(CONNECT)
    }
    /// Whether connect's own Claude Code hook for `event` is in Claude
    /// Code's settings, so the copy XenoNet's plugin posts stands by. None
    /// is, until connect is there.
    async fn hook_connected(&self, _event: &str) -> R<bool> {
        Ok(false)
    }
}

/// The process checks: each answers `{ ok, reason?, … }` for the process
/// at the other end of `peer`. One that can't run refuses.
#[async_trait]
pub trait Verify: Send + Sync {
    /// `verify.check(socket, id, { hook })`.
    async fn check(&self, _peer: Peer, _id: &str, _hook: bool) -> Value {
        refused(VERIFY)
    }
    async fn person(&self, _peer: Peer) -> Value {
        refused(VERIFY)
    }
    async fn window(&self, _peer: Peer) -> Value {
        refused(VERIFY)
    }
    /// The connected Desktop's own process (None when it went).
    async fn desktop(&self, _peer: Option<Peer>) -> Value {
        refused(VERIFY)
    }
    /// The tray app's own process, connecting to the component socket:
    /// XenoNet Tray.app in /Applications or `home`'s Applications folder.
    async fn tray(&self, _peer: Peer, _home: &str) -> Value {
        refused(VERIFY)
    }
    /// `verify.actor(socket, { slug, product }, { pid })`.
    async fn actor(&self, _peer: Peer, _slug: &str, _product: Value, _pid: Value) -> Value {
        refused(VERIFY)
    }
    /// `verify.register(socket, { product, pid })`.
    async fn register(&self, _peer: Peer, _product: Value, _pid: Value) -> Value {
        refused(VERIFY)
    }
    async fn asker(&self, _peer: Peer) -> Value {
        refused(VERIFY)
    }
    /// Which process is at the other end, as a key for the bad tokens'
    /// rates ("?" when it can't tell).
    async fn peer(&self, _peer: Peer) -> String {
        "?".into()
    }
    /// `verify.state`: what it refused because it couldn't see who sent it.
    fn state(&self) -> Value {
        Value::Null
    }
}

#[async_trait]
pub trait Channels: Send + Sync {
    /// Messages for a Claude Code channel session, waiting up to `wait`.
    async fn poll(&self, _me: &str, _wait: Duration) -> R<Value> {
        pending(CHANNEL)
    }
}

/// The engine's database (core/engine/store.js), for what the service keeps
/// in it itself: the gateway's settings, and when actors' tokens were made.
pub trait EngineStore: Send + Sync {
    /// `store.meta(key)`.
    fn meta(&self, _key: &str) -> R<Option<String>> {
        pending("core/engine/store.js")
    }
    fn set_meta(&self, _key: &str, _value: &str) -> R<()> {
        pending("core/engine/store.js")
    }
    /// `store.actorTokenTimes()`: `{ slug, hasToken, at, hasGateway, gatewayAt }`.
    fn actor_token_times(&self) -> R<Vec<Value>> {
        pending("core/engine/store.js")
    }
    /// `store.expiredActorTokens()`, for the doctor: `[{ slug, name }]`.
    fn expired_actor_tokens(&self) -> R<Value> {
        pending("core/engine/store.js")
    }
    /// `store.waitingActorRequests(now)`, for the connections' taken slugs.
    fn waiting_actor_requests(&self, _now: f64) -> R<Vec<Value>> {
        pending("core/engine/store.js")
    }
    /// `store.connection(id)`: a connection's row (its transport_kind).
    fn connection(&self, _id: &str) -> R<Option<Value>> {
        pending("core/engine/store.js")
    }
    /// The store itself, xenonet-engine's `store::Shared` as `Any`, for the
    /// cores in other crates that keep their tables in engine.sqlite as the
    /// JS's did (the remote actors' connections and grants, their audit,
    /// the tunnels' bindings), which take it whole. None until it's in Rust.
    fn native(&self) -> Option<std::sync::Arc<dyn std::any::Any + Send + Sync>> {
        None
    }
}

impl Engine for Pending {}
impl EngineStore for Pending {}
impl Connect for Pending {}
impl Verify for Pending {}
impl Channels for Pending {}
