//! Delivery: its policy (kept in the store with its audit log), the
//! router that puts messages into live sessions (with its ways
//! in: a listening Stop hook, a Claude Code channel, OpenCode's server,
//! tmux, a headless resume) and Claude Code's channels. The decisions are the engine's cores'; the
//! files, commands, HTTP, timers and events are here, behind the cores'
//! host traits.

use crate::compose::runtime::engine::Side;
use crate::compose::runtime::exec::{self, Spec};
use crate::compose::runtime::runs::{Runner, Turn};
use crate::compose::runtime::Runtime;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_api::cores::{Channels, CoreError, Policy, Router, R};
use xenonet_api::From;
use xenonet_engine::delivery::channel::{Channels as ChannelCore, Push};
use xenonet_engine::delivery::opencode::{self as oc, OpenCode, Posted};
use xenonet_engine::delivery::policy::{self, Fail, Policy as PolicyCore, WakeAllowed};
use xenonet_engine::delivery::resume;
use xenonet_engine::delivery::router::Wake;
use xenonet_engine::delivery::router::{self, Delivery, Router as RouterCore};
use xenonet_engine::delivery::tmux::Tmux;
use xenonet_engine::delivery::usage::plan_usage_in;
use xenonet_engine::delivery::{Delivered, Error, Files};
use xenonet_os::sync::Locked;
use xenonet_store::engine::Shared;
use xenonet_text::text::to_number;
use xenonet_text::time::now_ms;

// ---------- files ----------

/// The disk, with errors worded as `fs` words them.
struct Fs;

impl Files for Fs {
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        crate::compose::runtime::fs::read_text(path).map_err(|e| e.message)
    }
    fn mkdir_all(&mut self, dir: &str) -> Result<(), String> {
        crate::compose::runtime::fs::mkdir_all(dir).map_err(|e| e.message)
    }
    fn write_file(&mut self, path: &str, body: &str, mode: Option<u32>) -> Result<(), String> {
        crate::compose::runtime::fs::write_file(path, body.as_bytes(), mode).map_err(|e| e.message)
    }
    fn append_file(&mut self, path: &str, body: &str, mode: Option<u32>) -> Result<(), String> {
        crate::compose::runtime::fs::append_file(path, body.as_bytes(), mode).map_err(|e| e.message)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        crate::compose::runtime::fs::rename(from, to).map_err(|e| e.message)
    }
}

// ---------- the policy ----------

/// The policy's host: the engine's tables, where each actor's grant keeps
/// its sessions scope by its token's revocation id.
struct Here<'a> {
    store: Option<&'a Shared>,
}

/// The token an actor's grant scopes are kept by: its own token's id, else
/// its gateway token's (an actor that reaches XenoNet only through the
/// gateway).
fn grant_id(store: &Shared, actor: &str) -> Option<String> {
    let slug = actor.strip_prefix("actor:")?;
    let row = store.with(|s| s.actor_row(slug)).ok().flatten()?;
    row.text("token_id").or_else(|| row.text("gateway_id")).map(str::to_string)
}

impl policy::Host for Here<'_> {
    fn now(&mut self) -> f64 {
        now_ms()
    }
    fn sessions_of(&mut self, actor: &str) -> Option<Value> {
        let store = self.store?;
        let token = grant_id(store, actor)?;
        let row = store.with(|s| s.scope(&token)).ok().flatten()?;
        let selector = row.text("sessions")?;
        Some(serde_json::json!({ "selector": selector, "at": row.get("at").to_json(), "expiresAt": row.get("until").to_json() }))
    }
    fn set_sessions(&mut self, actor: &str, scope: Option<&Value>) -> Result<bool, String> {
        let store = self.store.ok_or("there's no store for grants here")?;
        let token = grant_id(store, actor).ok_or_else(|| format!("{actor} has no grant to scope: allow it, or give it a token, first"))?;
        let had = store.with(|s| s.scope(&token)).ok().flatten().is_some_and(|r| r.text("sessions").is_some());
        let row = match scope {
            Some(g) => serde_json::json!({ "token": token, "actor": actor, "sessions": g["selector"], "at": g["at"], "until": g["expiresAt"] }),
            None => serde_json::json!({ "token": token, "actor": actor, "sessions": null, "at": now_ms(), "until": null }),
        };
        store.with(|s| s.put_scope(&row)).map_err(|e| e.to_string())?;
        // The projects it may claim in: its scope's project terms, resolved
        // now through checkouts the person confirmed (every such project
        // when the scope names none), and none once the scope is gone.
        let projects = scope.and_then(|g| g["selector"].as_str().map(str::to_string)).map(|sel| grant_projects_of(store, &sel)).unwrap_or_default();
        store.with(|s| s.set_grant_projects(&token, &projects)).map_err(|e| e.to_string())?;
        Ok(had)
    }
    fn all_sessions(&mut self) -> Vec<(String, Value)> {
        let Some(store) = self.store else { return Vec::new() };
        let rows = store.with(xenonet_store::engine::EngineStore::actor_rows).unwrap_or_default();
        rows.iter().filter_map(|r| r.text("slug").map(|slug| format!("actor:{slug}"))).filter_map(|actor| self.sessions_of(&actor).map(|g| (actor, g))).collect()
    }
}

/// The projects a sessions scope names, resolved now: each `project:`
/// term's (all of them must hold, as they do for sessions), or every
/// project with a confirmed checkout here when the scope names none.
pub fn grant_projects_of(store: &Shared, selector: &str) -> Vec<String> {
    let Some(sel) = xenonet_model::selector::Selector::parse(selector) else { return Vec::new() };
    let db = store.with(|s| s.db().clone());
    let names: Vec<&str> = sel.terms.iter().filter(|t| t.key == "project").map(|t| t.value.as_str()).collect();
    let mut out: Vec<String> = db.confirmed_projects(None).unwrap_or_default().iter().map(|p| p.as_str().to_string()).collect();
    for n in names {
        let named: Vec<String> = db.confirmed_projects(Some(n)).unwrap_or_default().iter().map(|p| p.as_str().to_string()).collect();
        out.retain(|p| named.contains(p));
    }
    out
}

pub struct PolicySide {
    core: Mutex<PolicyCore>,
    store: Option<Shared>,
}

/// A refusal's or error's words.
fn fail_message(f: Fail) -> String {
    match f {
        Fail::Refused { why, .. } | Fail::Error(why) => why,
    }
}

fn core_error(f: Fail) -> CoreError {
    match f {
        Fail::Refused { why, code } => CoreError::of(xenonet_api::cores::Kind::Error, 429, code, why),
        Fail::Error(m) => CoreError::new(m),
    }
}

impl PolicySide {
    /// The policy, kept in `store`'s store; with none, in memory.
    pub fn new(store: Option<Shared>) -> PolicySide {
        let core = PolicyCore::load(store.clone().map(|s| Arc::new(crate::compose::runtime::store::Store(s)) as Arc<dyn xenonet_engine::store::Store>));
        PolicySide { core: Mutex::new(core), store }
    }

    /// The policy, with its host, under its lock. The store's turn comes
    /// first: the policy audits and reads its scopes in the store, and an
    /// entry from another machine asks it inside a store transaction.
    pub fn with<T>(&self, f: impl FnOnce(&mut PolicyCore, &mut dyn policy::Host) -> T) -> T {
        let db = self.store.as_ref().map(|s| s.with(|s| s.db().clone()));
        let _turn = db.as_ref().map(|d| d.hold());
        let mut p = self.core.locked();
        f(&mut p, &mut Here { store: self.store.as_ref() })
    }

    /// `policy.data.consent`.
    pub fn consent(&self) -> Value {
        self.with(|p, _| p.consent())
    }
}

impl policy::Guard for PolicySide {
    fn visible(&self, caller: &str, facts: &Value) -> policy::Result<bool> {
        Ok(self.with(|p, h| p.visible(h, caller, facts)))
    }
    fn check_send(&self, sender: &str, recipients: &[Value], body: &str, depth: f64) -> policy::Result<()> {
        self.with(|p, h| p.check_send(h, sender, recipients, body, depth))
    }
    fn text_for(&self, body: &str, sender: &str, sender_facts: &Value, recipient_facts: &Value) -> (String, usize) {
        policy::text_for(body, sender, sender_facts, recipient_facts)
    }
    fn audit(&self, entry: Value) -> policy::Result<Value> {
        self.with(|p, h| p.audit(h, entry))
    }
}

pub struct PolicyDriver(pub Arc<Runtime>);

impl Policy for PolicyDriver {
    fn paused(&self) -> R<bool> {
        Ok(self.0.policy.with(|p, _| p.paused()))
    }
    fn grants(&self) -> R<Value> {
        Ok(Value::Array(self.0.policy.with(|p, h| p.grants(h))))
    }
    fn consent(&self) -> R<Value> {
        Ok(self.0.policy.consent())
    }
    fn read_audit(&self, n: f64) -> R<Value> {
        Ok(Value::Array(self.0.policy.with(|p, _| p.read_audit(n))))
    }
    fn set_paused(&self, paused: bool) -> R<Value> {
        self.0.policy.with(|p, h| p.set_paused(h, paused, "you")).map_err(core_error)
    }
    /// A sessions scope for an actor's grant widens what it may do: the
    /// person is asked first, which only the window can do.
    fn grant(&self, actor: &str, scope: &str, ttl_ms: f64, at_window: bool) -> R<Value> {
        let slug = actor.strip_prefix("actor:").unwrap_or(actor);
        let caps: Vec<String> =
            self.0.actors.as_ref().map(|a| a.read(|r| r.info(actor))).and_then(|i| i.get("capabilities").cloned()).and_then(|c| serde_json::from_value(c).ok()).unwrap_or_default();
        let scopes = serde_json::json!({ "sessions": scope });
        crate::compose::runtime::ground::present(
            &self.0,
            at_window,
            slug,
            xenonet_actors::tokens::rights(&caps),
            crate::compose::runtime::grants::scopes_hash(&scopes),
            &format!("let {actor} reach {scope}"),
        )
        .map_err(|why| CoreError::of(xenonet_api::cores::Kind::Error, 403, "presence", why))?;
        self.0.policy.with(|p, h| p.grant(h, actor, scope, Some(ttl_ms), "you")).map_err(core_error)
    }
    fn revoke(&self, actor: &str) -> R<Value> {
        self.0.policy.with(|p, h| p.revoke(h, actor, "you")).map_err(core_error)
    }
    fn allow(&self, session: &str, remote: bool, ttl_ms: f64) -> R<Value> {
        self.0.policy.with(|p, h| p.allow(h, session, remote, Some(ttl_ms), "you")).map_err(core_error)
    }
    fn disallow(&self, session: &str) -> R<()> {
        self.0.policy.with(|p, h| p.disallow(h, session, "you")).map_err(core_error)
    }
}

// ---------- Claude Code's channels ----------

/// The poll waiting for each session: its number, and where its items go.
type Polls = HashMap<String, (u64, tokio::sync::oneshot::Sender<Vec<Value>>)>;

#[derive(Default)]
pub struct ChannelSide {
    core: Mutex<ChannelCore>,
    waiting: Mutex<Polls>,
    polls: std::sync::atomic::AtomicU64,
}

impl ChannelSide {
    pub fn live(&self, agent: &str) -> bool {
        let waiting = self.waiting.locked().contains_key(agent);
        self.core.locked().live(agent, waiting, &mut now_ms)
    }

    /// Hands an item to the session's poll; false when no channel is live.
    pub fn push(&self, agent: &str, item: Value) -> bool {
        let mut waiting = self.waiting.locked();
        let went = self.core.locked().push(agent, item.clone(), waiting.contains_key(agent), &mut now_ms);
        if went == Push::Waiter {
            if let Some((_, tx)) = waiting.remove(agent) {
                self.core.locked().polled(agent, now_ms());
                let _ = tx.send(vec![item]);
            }
        }
        went != Push::NotLive
    }

    /// Waits up to `wait` for items for `agent`; none on time out.
    pub async fn poll(&self, agent: &str, wait: Duration) -> Vec<Value> {
        if let Some(queued) = self.core.locked().poll(agent, now_ms()) {
            return queued;
        }
        let no = self.polls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let (tx, rx) = tokio::sync::oneshot::channel();
        // A poll already waiting for the session ends empty.
        if let Some((_, old)) = self.waiting.locked().insert(agent.to_string(), (no, tx)) {
            let _ = old.send(Vec::new());
        }
        let ms = ChannelCore::wait_ms(wait.as_secs_f64() * 1000.0);
        let ms = if ms.is_nan() { 0.0 } else { ms };
        match tokio::time::timeout(Duration::from_secs_f64(ms / 1000.0), rx).await {
            Ok(Ok(items)) => items,
            _ => {
                let mut w = self.waiting.locked();
                if w.get(agent).is_some_and(|(n, _)| *n == no) {
                    w.remove(agent);
                }
                drop(w);
                self.core.locked().polled(agent, now_ms());
                Vec::new()
            }
        }
    }
}

pub struct ChannelsDriver(pub Arc<Runtime>);

#[async_trait]
impl Channels for ChannelsDriver {
    async fn poll(&self, me: &str, wait: Duration) -> R<Value> {
        Ok(Value::Array(self.0.channels.poll(me, wait).await))
    }
}

// ---------- the router and its ways in ----------

/// Headless resume: the shared runner, and the settings file a resumed
/// Claude Code turn listens with.
pub struct Resumes {
    pub runner: Arc<Runner>,
    pub settings: Option<String>,
}

pub struct RouterSide {
    pub core: RouterCore,
    timers: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    opencode: OpenCode,
    tmux: Tmux,
    pub resume: Option<Resumes>,
}

impl RouterSide {
    /// `state_dir` is where the runs' logs go, and `db` where their records
    /// are kept.
    pub fn new(demo: bool, listen_file: Option<String>, state_dir: &std::path::Path, db: Option<Arc<xenonet_store::Db>>) -> RouterSide {
        RouterSide {
            core: RouterCore::default(),
            timers: Mutex::new(HashMap::new()),
            opencode: OpenCode::new(10e3),
            tmux: Tmux { off: cfg!(windows) },
            // Made-up sessions are never resumed.
            resume: (!demo).then(|| Resumes { runner: Runner::new(Some(state_dir.to_path_buf()), db), settings: listen_file }),
        }
    }

    /// The latest deliveries, as JSON.
    pub fn list(&self, n: usize) -> Vec<Value> {
        self.core.list(n)
    }
}

/// The router's collaborators: the clock, the plan readings, the network's
/// reach, the events and timers, the engine, the policy, the channels and
/// the ways in.
pub struct RouterHost<'a> {
    pub w: &'a Runtime,
    /// Who was listening when the message was sent, for a route that runs
    /// after it (route()); None asks the engine now.
    pub listening: Option<&'a [String]>,
    /// For a message from another machine, the machine and the network it
    /// came in: what its wake is decided on.
    pub via: Option<Via>,
}

/// The machine a message came from, by its host id in the network it came
/// in, and that network.
pub struct Via {
    pub host: String,
    pub network: String,
}

impl<'a> RouterHost<'a> {
    pub fn of(w: &'a Runtime) -> Self {
        RouterHost { w, listening: None, via: None }
    }

    /// A wake of `agent` by the machine the message came from, decided like
    /// any act from another machine, in the network it came in (`decide`
    /// with `Door::Network`). With `consenting`, the session's consent is
    /// taken as given, so the answer is whether the network sees the
    /// session; without, whether the network's wake setting lets it alone.
    fn decides_wake(&self, via: &Via, agent: &str, consenting: bool) -> bool {
        xenonet_net::ground::within(&via.network, || {
            let Some(mut g) = crate::compose::runtime::ground::ground(self.w, None) else { return false };
            let (Ok(session), Ok(host)) = (xenonet_authz::SessionId::new(agent), crate::compose::runtime::ground::machine(&via.host)) else { return false };
            g.place(self.w, agent);
            if consenting {
                g.consents.insert(agent.to_string(), xenonet_authz::Consent { here: true, actors: true });
            }
            let request =
                crate::compose::runtime::ground::remote(&g, xenonet_authz::Principal::Machine { id: host }, xenonet_authz::Resource::Session(session), xenonet_authz::Act::Wake);
            crate::compose::runtime::ground::judge(&g, &request, None).is_ok()
        })
    }
}

fn windows() -> bool {
    cfg!(windows)
}

/// A provider's plan as the wake budget reads it, from the live snapshot's
/// limits.
fn usage(w: &Runtime, app: &str) -> Option<f64> {
    usage_in(w, app, None)
}

/// The same for a session in a folder she named: that folder's own plan.
fn usage_in(w: &Runtime, app: &str, root: Option<&str>) -> Option<f64> {
    let limits = match w.state().live_snapshot() {
        Ok(s) => s.get("limits").cloned().unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    plan_usage_in(&limits, app, root, now_ms())
}

fn store_error(e: xenonet_store::sql::SqlError) -> Error {
    Error(e.message().to_string())
}

/// `resume_deliver` for a test to call: the turn a wake or a copy runs.
#[doc(hidden)]
pub fn resume_turn(w: &Runtime, agent: &str, cwd: Option<&str>, input: &str, fork: bool) -> Delivered {
    resume_deliver(w, agent, cwd, input, fork)
}

/// A turn resumed for a session (or, `fork`, a copy of it) with the
/// message as its prompt: where it runs, or why it couldn't.
fn resume_deliver(w: &Runtime, agent: &str, cwd: Option<&str>, input: &str, fork: bool) -> Delivered {
    let Some(r) = &w.router.resume else { return Err("there's no resume here".into()) };
    // What happened in a cell is never taken up again here, whatever else
    // is known of the session.
    crate::compose::runtime::sandbox::refuse_cell(w, agent)?;
    // A session a guest network reached is never copied: the copy would
    // carry its context, and the mark is only as durable as the fork list.
    if fork && matches!(crate::compose::runtime::taint::state(w, agent), crate::compose::runtime::taint::Taint::Marked(_)) {
        return Err("a session a partly shared network reached is never copied".into());
    }
    let settings = r.settings.as_deref();
    let mut plans = ResumePlan { r };
    // A copy of a Claude Code session a process holds, or a turn of one
    // whose process has gone.
    let plan = if fork { resume::plan_fork(&mut plans, agent, settings, cwd) } else { resume::plan(&mut plans, agent, settings, cwd) };
    let (app, args) = plan.map_err(str::to_string)?;
    // A session started sandboxed is resumed, or copied, sandboxed: if its
    // sandbox can't be made again, the turn isn't run bare.
    let sandboxed = crate::compose::runtime::sandbox::for_turn(w, agent)?;
    // A session a guest network reached has no turn but a sandboxed one.
    if sandboxed.is_none() && matches!(crate::compose::runtime::taint::state(w, agent), crate::compose::runtime::taint::Taint::Marked(_)) {
        return Err("a session a guest network reached is run only in its sandbox, and this one has none: start a new session yourself".into());
    }
    // How the session was placed by its start, the rule read again, and the
    // folder it was found in: a turn is run as the start was, or not at all.
    let placed = crate::compose::runtime::accounts::for_turn(w, &app, agent, cwd, sandboxed.is_some())?;
    // A copy of a sandboxed or placed session is given its own id before it
    // runs, and kept as sandboxed, marked and placed in the store first:
    // waiting for its stream to name it would leave a copy whose run a
    // restart interrupted with no record and no mark, to be resumed bare.
    let args = match (fork && app == "claude", sandboxed.is_some() || placed != crate::compose::runtime::accounts::Placed::default()) {
        (true, true) => {
            let id = crate::compose::runtime::starts::uuid()?;
            let child = format!("{app}:{id}");
            if let Some(rec) = &sandboxed {
                crate::compose::runtime::sandbox::fork_named(w, &child, rec)?;
            }
            crate::compose::runtime::accounts::fork_named(w, &child, &placed)?;
            crate::compose::runtime::taint::inherit(w, &child, agent)?;
            crate::compose::runtime::starts::note_fork(w, &child, agent);
            resume::with_session_id(args, &id)
        }
        _ => args,
    };
    let mut args = args;
    args.extend(placed.deny.iter().cloned());
    let mut guarded = false;
    let (args, own_env, temp) = match &sandboxed {
        Some(rec) => {
            // A turn of a session a guest network reached is run as a run
            // for others is: not in the permission mode its own transcript
            // was left in.
            let mut rec = rec.clone();
            if rec.for_others.is_none() && matches!(crate::compose::runtime::taint::state(w, agent), crate::compose::runtime::taint::Taint::Marked(_)) {
                rec.for_others = Some("a guest network".into());
            }
            guarded = rec.for_others.is_some();
            let imports = crate::compose::runtime::sandbox::imports_for(w, &rec);
            let turn = crate::compose::runtime::sandbox::turn(w, &app, &rec, &imports, &crate::compose::runtime::starts::uuid()?, args)?;
            (turn.args, turn.env, turn.temp)
        }
        None => (args, Vec::new(), None),
    };
    let mut env: Vec<(String, String)> = if sandboxed.is_some() { crate::compose::runtime::sandbox::env(w) } else { resume::resume_env(w.starts.environment()) };
    env.retain(|(k, _)| !own_env.iter().any(|(o, _)| o == k));
    env.extend(own_env);
    // A session found in a folder she named, or placed in one by a rule, runs
    // in that folder with its own sign-in, whether it is resumed, copied or
    // woken.
    resume::in_root(&mut env, &app, placed.root.as_deref());
    // An app whose runs sign in (Claude Code) does with the token you gave
    // XenoNet's runs, and asks its permission prompts of you through this
    // XenoNet's server, waiting a minute past the hold for your answer, as
    // a start does.
    let ways = xenonet_engine::delivery::apps::of(&app).unwrap_or_default();
    let sign_in = crate::compose::runtime::accounts::sign_in(w, &app, ways.sign_in, placed.root.is_some() || placed.ruled, &mut env);
    if let Some(v) = ways.tool_timeout {
        env.retain(|(k, _)| k != v);
        env.push((v.into(), crate::compose::runtime::starts::mcp_tool_timeout_ms(w).to_string()));
    }
    let server = xenonet_engine::delivery::setup::mcp_server_name(f64::from(w.setup.port));
    let mut args = resume::with_permission_tool(&app, args, &server);
    let key = if fork { format!("fork:{agent}") } else { agent.to_string() };
    let cwd = cwd.unwrap_or_default();
    let mut input = input.to_string();
    // Grok Build reads its prompt from a file of XenoNet's.
    let prompt_file = if args.last().map(String::as_str) == Some("--prompt-file") {
        let f = crate::compose::runtime::starts::prompt_file(w, &input)?;
        args.push(f.clone());
        input.clear();
        Some(f)
    } else {
        None
    };
    let watch = sandboxed.as_ref().map(|r| crate::compose::runtime::sandbox::watch(w, r, temp.as_ref()));
    let limits = xenonet_engine::delivery::limits::Limits::default();
    let turn = Turn { key: &key, app: &app, args: &args, cwd, env: &env, text: input, sign_in: sign_in.as_deref(), temp, limits, watch };
    let folder = sandboxed.as_ref().map_or("", |r| r.folder.as_str());
    let instructions = crate::compose::runtime::instructions::before(guarded, &[folder, cwd], &w.setup.home)?;
    match crate::compose::runtime::starts::run_turn(w, &r.runner, turn) {
        Ok(pid) => {
            if let Some(snap) = instructions {
                crate::compose::runtime::instructions::after(w, &r.runner, &key, pid, snap);
            }
            crate::compose::runtime::starts::after_resume(w, &r.runner, &app, &key, pid, fork.then_some(agent), prompt_file, sandboxed);
            Ok(if fork { format!("pid {pid}, a copy of the session") } else { format!("pid {pid}") })
        }
        Err(why) => {
            if let Some(snap) = &instructions {
                crate::compose::runtime::instructions::release(snap);
            }
            if let Some(f) = prompt_file {
                let _ = std::fs::remove_file(f);
            }
            Err(why)
        }
    }
}

/// What a resume's plan asks: the runner, and the disk.
struct ResumePlan<'a> {
    r: &'a Resumes,
}

impl resume::Host for ResumePlan<'_> {
    fn running(&mut self, key: &str) -> bool {
        self.r.runner.running(key)
    }
    fn exists(&mut self, path: &str) -> bool {
        std::path::Path::new(path).exists()
    }
}

/// A command for the ways in: its output, or Err when it failed to run or
/// failed.
fn run_quiet(cmd: &str, args: &[&str], ms: u64, max: usize) -> Result<String, String> {
    let mut s = Spec::new(cmd, &args.iter().map(|a| (*a).to_string()).collect::<Vec<_>>(), ms);
    s.max = max;
    exec::run(&s).map_err(|f| f.message)
}

/// ps and the files of /proc, as finding OpenCode's servers reads them.
struct Ps;

impl oc::System for Ps {
    fn run(&mut self, cmd: &str, args: &[&str]) -> String {
        run_quiet(cmd, args, 3000, 4 << 20).unwrap_or_default()
    }
    fn read_file(&mut self, path: &str) -> Option<String> {
        std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
    }
    fn readdir(&mut self, path: &str) -> Option<Vec<String>> {
        xenonet_os::paths::read_dir_sorted(std::path::Path::new(path)).ok().map(|ents| ents.into_iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    }
    fn readlink(&mut self, path: &str) -> Option<String> {
        std::fs::read_link(path).ok().map(|t| t.to_string_lossy().into_owned())
    }
}

/// OpenCode's servers, found and asked: the clock, the processes, and HTTP.
struct OpenCodeHost<'a> {
    w: &'a Runtime,
}

impl OpenCodeHost<'_> {
    fn fetch(&self, method: &str, url: &str, body: Option<String>, ms: f64) -> Result<xenonet_os::net::Fetched, String> {
        let headers = if body.is_some() { vec![("content-type".to_string(), "application/json".to_string())] } else { Vec::new() };
        let timeout = Duration::from_secs_f64(ms.max(0.0) / 1000.0);
        self.w.block_on(xenonet_os::net::fetch(method, url, &headers, body.map(String::into_bytes), timeout))
    }
}

impl oc::Host for OpenCodeHost<'_> {
    fn now(&mut self) -> f64 {
        now_ms()
    }
    fn processes(&mut self) -> Vec<oc::Proc> {
        oc::open_code_processes(&mut Ps, windows())
    }
    fn ports(&mut self, pid: f64) -> Vec<f64> {
        oc::listening_ports(&mut Ps, pid, crate::compose::runtime::platform())
    }
    fn get(&mut self, url: &str, ms: f64) -> Option<Value> {
        let r = self.fetch("GET", url, None, ms).ok().filter(xenonet_os::net::Fetched::ok)?;
        xenonet_text::json::parse(&r.text()).ok()
    }
    fn locked(&mut self, url: &str, ms: f64) -> bool {
        self.fetch("GET", url, None, ms).is_ok_and(|r| r.status == 401)
    }
    fn post(&mut self, url: &str, body: &str) -> Result<Posted, String> {
        let r = self.fetch("POST", url, Some(body.to_string()), 3000.0)?;
        Ok(Posted { status: f64::from(r.status) })
    }
}

/// tmux and ps.
struct TmuxShell;

impl xenonet_engine::delivery::tmux::Shell for TmuxShell {
    fn exec(&mut self, cmd: &str, args: &[&str]) -> Option<String> {
        run_quiet(cmd, args, 3000, 1 << 20).ok()
    }
}

impl router::Host for RouterHost<'_> {
    fn now(&mut self) -> f64 {
        now_ms()
    }
    fn usage(&mut self, app: &str) -> Option<f64> {
        usage(self.w, app)
    }
    fn usage_of(&mut self, agent: &str) -> Option<f64> {
        let app = agent.split(':').next().unwrap_or("");
        // A session in a folder she named spends that folder's plan. One whose
        // folder can't be told (an id in two folders, a folder she hasn't
        // named) reads as a plan used up, so no wake is made for it, rather
        // than as the app's own, whose plan it may not spend.
        match crate::compose::runtime::accounts::session_root(self.w, app, agent) {
            Ok(root) => usage_in(self.w, app, root.as_deref()),
            Err(_) => Some(1.0),
        }
    }
    fn wake_setting(&mut self, agent: &str) -> Wake {
        match &self.via {
            None => Wake::parse(&crate::compose::runtime::network::net(self.w).reach().wake),
            Some(via) if self.decides_wake(via, agent, false) => Wake::Network,
            Some(_) => Wake::Consent,
        }
    }
    fn shown(&mut self, agent: &str) -> bool {
        self.via.as_ref().is_none_or(|via| self.decides_wake(via, agent, true))
    }
    fn notify(&mut self, notice: Value) {
        self.w.emit(From::Delivery, "notify", notice);
    }
    fn emit(&mut self, record: Value) {
        self.w.emit(From::Delivery, "delivery", record);
    }
    fn arm(&mut self, key: &str, ms: f64) {
        let w = self.w;
        let k = key.to_string();
        let t = w.after(ms, move |w| {
            w.router.timers.locked().remove(&k);
            let _ = w.router.core.expire(&mut RouterHost::of(w), &k);
        });
        if let Some(old) = w.router.timers.locked().insert(key.to_string(), t) {
            old.abort();
        }
    }
    fn clear(&mut self, key: &str) {
        if let Some(t) = self.w.router.timers.locked().remove(key) {
            t.abort();
        }
    }

    fn view(&mut self, id: &str) -> Option<Value> {
        self.w.engine.view(&Side::new(self.w, None).collaborators(), id).ok()
    }
    fn listening(&mut self, id: &str) -> bool {
        self.listening.map_or_else(|| self.w.mail.listening_has(id), |l| l.iter().any(|x| x == id))
    }
    fn contact_pid(&mut self, agent: &str) -> Option<f64> {
        self.w.store.with(|s| s.contact(agent)).ok().flatten().and_then(|r| r.num("pid"))
    }
    fn take(&mut self, agent: &str, id: &Value, now: f64) -> xenonet_engine::delivery::Result<bool> {
        self.w.store.with(|s| s.mark_seen(agent, &[to_number(Some(id))], now)).map(|taken| !taken.is_empty()).map_err(store_error)
    }
    fn put_back(&mut self, agent: &str, id: &Value) -> xenonet_engine::delivery::Result<()> {
        crate::compose::runtime::engine::put_back(self.w, agent, std::slice::from_ref(id)).map_err(store_error)
    }

    fn consented(&mut self, session: &str, remote: bool) -> bool {
        self.w.policy.with(|p, h| p.consented(h, session, remote))
    }
    fn consent_sessions(&mut self) -> Vec<String> {
        match self.w.policy.consent() {
            Value::Object(m) => m.keys().cloned().collect(),
            _ => Vec::new(),
        }
    }
    fn wake_allowed(&mut self, sender: &str, target: &str, usage: Option<f64>) -> WakeAllowed {
        self.w.policy.with(|p, h| p.wake_allowed(h, sender, target, usage))
    }
    fn spend_wake(&mut self, sender: &str, target: &str) {
        self.w.policy.with(|p, h| p.spend_wake(h, sender, target));
    }
    fn audit(&mut self, entry: Value) -> xenonet_engine::delivery::Result<()> {
        self.w.policy.with(|p, h| p.audit(h, entry)).map(|_| ()).map_err(|f| Error(fail_message(f)))
    }

    fn channel_live(&mut self, agent: &str) -> bool {
        self.w.channels.live(agent)
    }
    fn channel_push(&mut self, agent: &str, item: Value) -> bool {
        self.w.channels.push(agent, item)
    }
    fn opencode_info(&mut self, id: &str) -> Option<Value> {
        self.w.router.opencode.info(&mut OpenCodeHost { w: self.w }, id, windows())
    }
    fn opencode_deliver(&mut self, id: &str, body: &str) -> Delivered {
        self.w.router.opencode.deliver(&mut OpenCodeHost { w: self.w }, id, body, windows()).unwrap_or_else(|e| Err(e.0))
    }
    fn tmux_deliver(&mut self, pid: f64, body: &str) -> Delivered {
        self.w.router.tmux.deliver(&mut TmuxShell, pid, body).unwrap_or_else(|e| Err(e.0))
    }
    fn resumes(&mut self) -> bool {
        self.w.router.resume.is_some()
    }
    fn ended_for_good(&mut self, agent: &str) -> Option<String> {
        self.w.router.resume.as_ref().and_then(|r| r.runner.for_good(agent))
    }
    fn resume_deliver(&mut self, agent: &str, cwd: Option<&str>, body: &str, fork: bool) -> Delivered {
        resume_deliver(self.w, agent, cwd, body, fork)
    }
    fn acp_holds(&mut self, agent: &str) -> bool {
        self.w.acp.get().is_some_and(|a| a.holds(agent))
    }
    fn acp_deliver(&mut self, agent: &str, id: &str, from: &str, verified: Option<&str>, text: &str, user: bool) -> Delivered {
        let Some(a) = self.w.acp.get() else { return Err("XenoNet holds no session open over ACP here".into()) };
        a.deliver(agent, crate::compose::runtime::acp::Message { id, from, verified, text, user })
    }
}

/// A message routed: each of its sessions' way in tried. What failed goes
/// out as the router's error event. `listening` is who was listening when it
/// was sent: a listening hook can take the message and go before the route
/// runs.
pub fn route(w: &Runtime, m: &Value, listening: &[String]) {
    let via = match (m["host"].as_str(), m["network"].as_str()) {
        (Some(host), Some(network)) => Some(Via { host: host.to_string(), network: network.to_string() }),
        _ => None,
    };
    let mut h = RouterHost { w, listening: Some(listening), via };
    if let Err(e) = w.router.core.route(&mut h, m) {
        w.emit(From::Delivery, "error", serde_json::json!({ "message": e.0 }));
    }
}

/// Messages the engine says a session has seen.
pub fn seen(w: &Runtime, agent: &str, ids: &[Value]) {
    w.router.core.seen(&mut RouterHost::of(w), agent, ids);
}

/// A hook from the session.
pub fn contact(w: &Runtime, agent: &str) {
    w.router.core.contact(&mut RouterHost::of(w), agent);
}

pub struct RouterDriver(pub Arc<Runtime>);

impl Router for RouterDriver {
    fn usage(&self, app: &str) -> R<Value> {
        Ok(usage(&self.0, app).map_or(Value::Null, xenonet_text::json::number))
    }
    fn list(&self, n: usize) -> R<Value> {
        Ok(Value::Array(self.0.router.core.list(n)))
    }
}

impl Delivery for RouterDriver {
    fn known(&self) -> Vec<String> {
        self.0.router.core.known(&mut RouterHost::of(&self.0))
    }
    fn reaches(&self, id: &str) -> bool {
        self.0.router.core.reaches(&mut RouterHost::of(&self.0), id)
    }
    fn resumable(&self, view: &Value) -> bool {
        self.0.router.core.resumable(&mut RouterHost::of(&self.0), view)
    }
    fn wake(&self, from: &str, agent: &str) -> WakeAllowed {
        self.0.router.core.wake(&mut RouterHost::of(&self.0), from, agent)
    }
    fn way(&self, me: &str, recipient: &Value) -> Option<&'static str> {
        self.0.router.core.way(&mut RouterHost::of(&self.0), me, recipient)
    }
    fn describe(&self, id: &str) -> Option<Value> {
        self.0.router.core.describe(&mut RouterHost::of(&self.0), id)
    }
}

/// The settings a Claude Code session starts with to listen after its
/// turns (writeListenSettings), written to the state folder: their file.
pub fn listen_settings(dir: &str, port: u16) -> Result<String, String> {
    xenonet_engine::delivery::setup::write_listen_settings(&mut Fs, dir, f64::from(port), 300.0).map_err(|e| e.0)
}
