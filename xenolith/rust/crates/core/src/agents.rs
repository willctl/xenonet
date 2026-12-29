//! The agents the curator and Ask can run: the person's own Codex CLI and Claude Code.
//!
//! The model's name says which one runs it, so choosing a model is the whole choice. Finding the
//! programs, asking whether each is signed in and running one with nothing of the person's setup in
//! it is xenonet-harness's, which knows how each is called. This module is what Xenolith adds: where
//! config.json says they are, the default when nobody chose, what is wrong and the way out in the
//! person's words, and what the curator last found.
//!
//! `<cli> login status` says a sign-in is there, not that it still works. So a run that is refused
//! is remembered (`Refused`) until the sign-in changes, someone asks to look again, or a quarter of
//! an hour has passed; otherwise the curator would believe the program and fail again at once.
//!
//! What it finds goes into .curator/agents.json, for the service (another account on Windows) and
//! the window.

use crate::reqlog::clip_str;
use crate::text::now_ms;
use crate::wiki::{atomic_write, read_if_exists};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use xenonet_harness::{Call, Event, Failure, Kind, McpServer, Place, Program};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Harness {
    Claude,
    Codex,
}

/// In the order the default prefers them.
pub const HARNESSES: [Harness; 2] = [Harness::Claude, Harness::Codex];

impl Harness {
    /// Which program a model is for. One that neither runs counts as Codex's, so that it can still be
    /// shown; `run_model` refuses it.
    pub fn of_model(model: &str) -> Harness {
        xenonet_harness::of_model(model).and_then(|p| Harness::parse(p.id())).unwrap_or(Harness::Codex)
    }

    /// The program itself, as xenonet-harness knows it.
    fn program(self) -> &'static dyn Program {
        xenonet_harness::by_id(self.as_str()).expect("xenonet-harness knows both")
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        }
    }

    pub fn parse(s: &str) -> Option<Harness> {
        HARNESSES.into_iter().find(|h| h.as_str() == s)
    }

    /// The program's name, for the person.
    pub fn name(self) -> &'static str {
        self.program().name()
    }

    /// The account its sign-in is for.
    pub fn account(self) -> &'static str {
        self.program().account()
    }

    /// The model used when nobody chose one and this program is the one that can run.
    pub fn default_model(self) -> &'static str {
        match self {
            Harness::Claude => "claude-sonnet-5-6",
            Harness::Codex => "gpt-6.1-sol",
        }
    }

    pub fn other(self) -> Harness {
        match self {
            Harness::Claude => Harness::Codex,
            Harness::Codex => Harness::Claude,
        }
    }

    fn at(self) -> usize {
        self as usize
    }
}

/// Where the programs are, from config.json. "off" as a path: never use that program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentCfg {
    pub codex_path: String,
    /// The curator's own CODEX_HOME, so the person's config, rules and history stay out of it.
    pub codex_home: PathBuf,
    /// The person's CODEX_HOME, whose sign-in the curator uses when it has none of its own.
    pub codex_user_home: PathBuf,
    pub claude_path: String,
    /// The person's Claude Code folder when it is not ~/.claude (CLAUDE_CONFIG_DIR).
    pub claude_config_dir: Option<PathBuf>,
}

impl AgentCfg {
    /// config.json `section` ("curator", "ask") over `base`, or over the defaults.
    pub fn from_config(config: &Value, section: &str, paths: &crate::paths::AppPaths, base: Option<&AgentCfg>) -> Self {
        let c = &config[section];
        let s = |k: &str| c[k].as_str().filter(|v| !v.is_empty()).map(String::from);
        let env_dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = crate::paths::home_dir(&crate::paths::process_env());
        let codex_home = s("codexHome").map(PathBuf::from).or_else(|| base.map(|b| b.codex_home.clone())).unwrap_or_else(|| paths.curator_codex_home());
        AgentCfg {
            codex_path: s("codexPath")
                .or_else(|| base.map(|b| b.codex_path.clone()))
                .or_else(|| config["codexPath"].as_str().filter(|v| !v.is_empty()).map(String::from))
                .unwrap_or_else(|| "codex".into()),
            codex_user_home: s("codexUserHome")
                .map(PathBuf::from)
                .or_else(|| base.map(|b| b.codex_user_home.clone()))
                .or_else(|| env_dir("CODEX_HOME").filter(|h| *h != codex_home))
                .unwrap_or_else(|| home.join(".codex")),
            codex_home,
            claude_path: s("claudePath").or_else(|| base.map(|b| b.claude_path.clone())).unwrap_or_else(|| "claude".into()),
            claude_config_dir: s("claudeConfigDir").map(PathBuf::from).or_else(|| base.and_then(|b| b.claude_config_dir.clone())).or_else(|| env_dir("CLAUDE_CONFIG_DIR")),
        }
    }

    fn configured(&self, h: Harness) -> &str {
        match h {
            Harness::Claude => &self.claude_path,
            Harness::Codex => &self.codex_path,
        }
    }

    fn off(&self, h: Harness) -> bool {
        self.configured(h).eq_ignore_ascii_case("off")
    }

    /// The program: where config.json says, else on the PATH, else in the usual places.
    pub fn program(&self, h: Harness) -> Option<PathBuf> {
        if self.off(h) { None } else { h.program().find(&self.place(h)) }
    }

    /// Where a program is and whose folders it uses, for xenonet-harness.
    fn place(&self, h: Harness) -> Place {
        let (config_dir, persons_dir) = match h {
            Harness::Claude => (self.claude_config_dir.clone(), None),
            Harness::Codex => (Some(self.codex_home.clone()), Some(self.codex_user_home.clone())),
        };
        Place {
            path: Some(self.configured(h).into()),
            home: crate::paths::home_dir(&crate::paths::process_env()),
            config_dir,
            persons_dir,
            node: std::env::var_os("XENOLITH_NODE").filter(|n| !n.is_empty()).map(PathBuf::from),
            env: vec![],
        }
    }

    /// Signs in to a program, on this terminal.
    pub fn sign_in(&self, h: Harness, program: &Path) -> std::io::Result<std::process::ExitStatus> {
        h.program().sign_in(&self.place(h), program)
    }

    fn stamp(&self, h: Harness) -> String {
        h.program().credentials(&self.place(h)).iter().map(|f| file_stamp(f)).collect::<Vec<_>>().join("|")
    }
}

/// When a file last changed, as a signature ("" when it is not there).
pub fn file_stamp(p: &Path) -> String {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string()).unwrap_or_default()
}

// ---------------------------------------------------------------- what each program can do now

/// Why a program can't run a model now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// config.json turns it off.
    Off,
    Missing,
    SignedOut,
    /// It says it is signed in, but its last run was refused.
    Refused,
}

impl Trouble {
    pub fn as_str(self) -> &'static str {
        match self {
            Trouble::Off => "off",
            Trouble::Missing => "missing",
            Trouble::SignedOut => "signed_out",
            Trouble::Refused => "refused",
        }
    }

    fn parse(s: &str) -> Option<Trouble> {
        [Trouble::Off, Trouble::Missing, Trouble::SignedOut, Trouble::Refused].into_iter().find(|t| t.as_str() == s)
    }

    /// What is wrong with `h`, as the end of a sentence about the curator.
    pub fn describe(self, h: Harness) -> String {
        match self {
            Trouble::Off => format!("{} is turned off in config.json", h.name()),
            Trouble::Missing => format!("{} is not installed, or not where Xenolith looks", h.name()),
            Trouble::SignedOut => format!("signed out of {}", h.account()),
            Trouble::Refused => format!("signed out of {}: its sign-in was refused", h.account()),
        }
    }
}

/// Where the installed `xenolith` is, for the installer, which runs from a folder that goes away.
static INSTALLED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn installed_at(xenolith: &Path) {
    let _ = INSTALLED.set(xenolith.to_path_buf());
}

/// `xenolith` as a person types it in a terminal: the installed one, or the one beside this program,
/// since the installer puts it on nobody's PATH.
pub fn xenolith() -> String {
    command_for(INSTALLED.get())
}

fn command_for(installed: Option<&PathBuf>) -> String {
    if let Some(program) = installed.filter(|p| p.is_file()) {
        return in_a_shell(program, &crate::paths::home_dir(&crate::paths::process_env()));
    }
    static CMD: LazyLock<String> = LazyLock::new(|| {
        let beside = || std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(exe("xenolith"))));
        let here = beside().filter(|p| p.is_file());
        here.map(|p| in_a_shell(&p, &crate::paths::home_dir(&crate::paths::process_env()))).unwrap_or_else(|| "xenolith".into())
    });
    CMD.clone()
}

fn in_a_shell(p: &Path, home: &Path) -> String {
    let full = p.to_string_lossy();
    if cfg!(windows) {
        return if full.contains(' ') { format!("& \"{full}\"") } else { full.into_owned() };
    }
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    let quoted = |s: &str| s.replace(['\\', '"', '$', '`'], "?");
    match p.strip_prefix(home).ok().map(|r| r.to_string_lossy()) {
        Some(r) if plain(&r) => format!("~/{r}"),
        Some(r) => format!("\"$HOME/{}\"", quoted(&r)),
        None if plain(&full) => full.into_owned(),
        None => format!("\"{}\"", quoted(&full)),
    }
}

/// What is wrong with the program a role uses, and the shortest way out, for the heartbeat, Ask and
/// the command. The window and the tray offer the same as buttons (attention.rs).
pub fn advice(states: &States, h: Harness) -> Option<String> {
    let t = state(states, h).trouble?;
    let first = match t {
        Trouble::SignedOut | Trouble::Refused => format!("Sign in with `{} sign-in {}`", xenolith(), h.as_str()),
        Trouble::Missing => format!("Install {}", h.name()),
        Trouble::Off => format!("Turn {} on", h.name()),
    };
    let or = if state(states, h.other()).ready() {
        format!("use {}, which is ready: `{} models set curator {}`", h.other().name(), xenolith(), h.other().default_model())
    } else {
        "choose another model (window > Status > Models)".into()
    };
    Some(format!("{}. {first}, or {or}", t.describe(h)))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentState {
    pub path: Option<String>,
    /// None: it can run.
    pub trouble: Option<Trouble>,
    /// Codex: uses the person's own sign-in rather than one of the curator's.
    pub shared: bool,
}

impl AgentState {
    pub fn ready(&self) -> bool {
        self.trouble.is_none()
    }
}

/// [Claude, Codex], by `Harness as usize`.
pub type States = [AgentState; 2];

struct Refused {
    at: i64,
    stamp: String,
}

#[derive(Default)]
struct Inner {
    states: Option<States>,
    looked_at: i64,
    signature: String,
    refused: [Option<Refused>; 2],
    listed_at: i64,
}

const REFUSAL_LASTS_MS: i64 = 15 * 60_000;

/// The programs as this process knows them, shared by its curators and Ask.
pub struct Agents {
    pub cfg: AgentCfg,
    /// The shared context folder to publish to (its root, not a space's folder).
    root: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// One look at a time; `inner` stays free meanwhile, so a slow program holds up no heartbeat.
    looking: Mutex<()>,
}

impl std::fmt::Debug for Agents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agents").field("cfg", &self.cfg).finish_non_exhaustive()
    }
}

impl Agents {
    pub fn new(cfg: AgentCfg, root: Option<PathBuf>) -> Arc<Agents> {
        Arc::new(Agents { cfg, root, inner: Mutex::new(Inner::default()), looking: Mutex::new(()) })
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Changes when someone signs in or out, or asks for another look (`ask_to_look`).
    pub fn signature(&self) -> String {
        let asked = self.root.as_ref().map(|r| file_stamp(&look_file(r))).unwrap_or_default();
        format!("{}#{}#{asked}", self.cfg.stamp(Harness::Claude), self.cfg.stamp(Harness::Codex))
    }

    /// What this process last found, if it looked.
    pub fn known(&self) -> Option<States> {
        self.inner.lock().unwrap().states.clone()
    }

    /// Looks at both programs, unless the last look is younger than `max_age_ms` and no sign-in
    /// changed since. Publishes what it found.
    pub fn look(&self, max_age_ms: i64) -> States {
        let _one = self.looking.lock().unwrap();
        let signature = self.signature();
        let mut g = self.inner.lock().unwrap();
        if let Some(s) = g.states.as_ref().filter(|_| g.signature == signature && now_ms() - g.looked_at < max_age_ms) {
            return s.clone();
        }
        let asked = |s: &str| s.rsplit('#').next().unwrap_or("").to_string();
        if asked(&g.signature) != asked(&signature) {
            g.refused = [None, None]; // someone asked to look again: believe the programs once more
        }
        for h in HARNESSES {
            if g.refused[h.at()].as_ref().is_some_and(|r| r.stamp != self.cfg.stamp(h) || now_ms() - r.at > REFUSAL_LASTS_MS) {
                g.refused[h.at()] = None;
            }
        }
        let refused = [g.refused[0].is_some(), g.refused[1].is_some()];
        drop(g);
        let states = std::thread::scope(|s| {
            let claude = s.spawn(|| self.look_at(Harness::Claude, refused[Harness::Claude.at()]));
            let codex = self.look_at(Harness::Codex, refused[Harness::Codex.at()]);
            [claude.join().unwrap_or_default(), codex]
        });
        // Taken again: Codex may have refreshed its own sign-in, or been given the person's. Not
        // the asking, though: a "look again" that came during this look means another one.
        let after = self.signature();
        let signature = format!("{}#{}", after.rsplit_once('#').map_or("", |(stamps, _)| stamps), asked(&signature));
        let mut g = self.inner.lock().unwrap();
        g.signature = signature;
        g.looked_at = now_ms();
        g.states = Some(states.clone());
        drop(g);
        if let Some(root) = &self.root {
            publish(root, &states);
        }
        states
    }

    fn look_at(&self, h: Harness, refused: bool) -> AgentState {
        if self.cfg.off(h) {
            return AgentState { trouble: Some(Trouble::Off), ..Default::default() };
        }
        let Some(program) = self.cfg.program(h) else {
            return AgentState { trouble: Some(Trouble::Missing), ..Default::default() };
        };
        let (kit, place) = (h.program(), self.cfg.place(h));
        kit.share_sign_in(&place, false);
        let mut signed_in = kit.signed_in(&place, &program);
        if !signed_in && kit.share_sign_in(&place, true) {
            signed_in = kit.signed_in(&place, &program);
        }
        let trouble = if !signed_in {
            Some(Trouble::SignedOut)
        } else if refused {
            Some(Trouble::Refused)
        } else {
            None
        };
        AgentState { path: Some(crate::wiki::disp(&program)), trouble, shared: kit.shares_sign_in(&place) }
    }

    /// A run was refused for its sign-in: don't believe the program about it for a while.
    fn note_refusal(&self, h: Harness) {
        let mut g = self.inner.lock().unwrap();
        g.refused[h.at()] = Some(Refused { at: now_ms(), stamp: self.cfg.stamp(h) });
        g.looked_at = 0;
        if let Some(s) = g.states.as_mut() {
            s[h.at()].trouble = Some(Trouble::Refused);
        }
    }

    /// The Claude account's models in models.rs's shape, when Claude Code can run and was not asked
    /// in the last ten minutes. The caller keeps the list.
    pub fn claude_models(&self) -> Option<Vec<Value>> {
        {
            let mut g = self.inner.lock().unwrap();
            if !g.states.as_ref().is_some_and(|s| state(s, Harness::Claude).ready()) || now_ms() - g.listed_at < 10 * 60_000 {
                return None;
            }
            g.listed_at = now_ms();
        }
        let program = self.cfg.program(Harness::Claude)?;
        let list = Harness::Claude.program().models(&self.cfg.place(Harness::Claude), &program)?;
        let model =
            |m: xenonet_harness::Model| json!({ "slug": m.slug, "alias": m.alias, "name": m.name, "description": m.description, "defaultEffort": null, "efforts": m.efforts, "listed": m.listed });
        Some(list.into_iter().map(model).collect())
    }

    /// The model used when nobody chose one: Claude's, unless only Codex can run (or only Codex is
    /// installed, so that signing in to it is the shorter way).
    pub fn default_model(&self, wiki_dir: &Path) -> &'static str {
        let states = self.known().or_else(|| published(self.root().unwrap_or(wiki_dir)));
        if states.is_none() && self.cfg.claude_path == "off" {
            return Harness::Codex.default_model();
        }
        default_harness(states.as_ref()).default_model()
    }
}

/// Which program the default runs on.
pub fn default_harness(states: Option<&States>) -> Harness {
    let Some(states) = states else { return Harness::Claude };
    let rank = |h: Harness| match states[h.at()].trouble {
        None => 0,
        Some(Trouble::SignedOut | Trouble::Refused) => 1,
        Some(Trouble::Missing | Trouble::Off) => 2,
    };
    if rank(Harness::Codex) < rank(Harness::Claude) { Harness::Codex } else { Harness::Claude }
}

pub fn state(states: &States, h: Harness) -> &AgentState {
    &states[h.at()]
}

// ---------------------------------------------------------------- .curator/agents.json

fn published_file(root: &Path) -> PathBuf {
    root.join(".curator").join("agents.json")
}

fn look_file(root: &Path) -> PathBuf {
    root.join(".curator").join("agents.look")
}

/// Asks the running curator to look at the programs again (the window's and the command's "Check
/// again"): it watches this file.
pub fn ask_to_look(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root.join(".curator"))?;
    atomic_write(&look_file(root), &format!("{}\n", crate::text::local_iso(&crate::text::now())), None, None).map_err(|e| std::io::Error::other(e.to_string()))
}

fn publish(root: &Path, states: &States) {
    let mut o = serde_json::Map::new();
    for h in HARNESSES {
        let s = state(states, h);
        o.insert(h.as_str().into(), json!({ "ready": s.ready(), "trouble": s.trouble.map(Trouble::as_str), "path": s.path, "shared": s.shared }));
    }
    let text = format!("{}\n", serde_json::to_string_pretty(&Value::Object(o)).unwrap_or_default());
    if read_if_exists(&published_file(root)).ok().flatten().as_deref() == Some(text.as_str()) {
        return;
    }
    let _ = std::fs::create_dir_all(root.join(".curator"));
    let _ = atomic_write(&published_file(root), &text, None, None);
}

/// What the curator found, re-checked (the folder is untrusted): None until it has looked.
pub fn published(root: &Path) -> Option<States> {
    let v: Value = serde_json::from_str(&read_if_exists(&published_file(root)).ok().flatten()?).ok()?;
    let one = |h: Harness| {
        let s = v[h.as_str()].as_object()?;
        let trouble = match s.get("trouble") {
            Some(Value::String(t)) => Some(Trouble::parse(t)?),
            _ => None,
        };
        Some(AgentState { path: s.get("path").and_then(Value::as_str).map(|p| clip_str(p, 300)), trouble, shared: s.get("shared") == Some(&Value::Bool(true)) })
    };
    Some([one(Harness::Claude)?, one(Harness::Codex)?])
}

/// The programs as the window and the command show them.
pub fn describe(states: Option<&States>) -> Value {
    let Some(states) = states else { return Value::Null };
    json!(
        HARNESSES
            .into_iter()
            .map(|h| {
                let s = state(states, h);
                json!({
                    "id": h.as_str(), "name": h.name(), "account": h.account(), "path": s.path, "ready": s.ready(), "shared": s.shared,
                    "trouble": s.trouble.map(Trouble::as_str), "why": s.trouble.map(|t| t.describe(h)), "defaultModel": h.default_model(),
                    "signIn": format!("{} sign-in {}", xenolith(), h.as_str()),
                })
            })
            .collect::<Vec<_>>()
    )
}

// ---------------------------------------------------------------- running one

/// What a model run needs: which model, how hard it thinks, and the programs.
#[derive(Clone, Debug)]
pub struct ModelCfg {
    pub model: String,
    pub reasoning_effort: String,
    pub agents: Arc<Agents>,
    pub timeout_seconds: f64,
}

/// kind: signed_out | rate_limited | model_unavailable | config | timeout | model_error | bad_output | aborted | interrupted
#[derive(Clone, Debug)]
pub struct ModelError {
    pub kind: String,
    pub message: String,
    pub ms: i64,
    pub retry_at: Option<i64>,
}

impl ModelError {
    pub fn new(kind: &str, message: impl Into<String>, ms: i64) -> Self {
        ModelError { kind: kind.into(), message: message.into(), ms, retry_at: None }
    }
}

impl From<Failure> for ModelError {
    fn from(f: Failure) -> Self {
        let kind = match f.kind {
            Kind::SignedOut => "signed_out",
            Kind::RateLimited => "rate_limited",
            Kind::ModelNotFound => "model_unavailable",
            Kind::NotInstalled | Kind::Config => "config",
            Kind::TimedOut => "timeout",
            Kind::BadOutput => "bad_output",
            Kind::Aborted => "aborted",
            Kind::Crashed | Kind::Other => "model_error",
        };
        ModelError { retry_at: f.retry_at, ..ModelError::new(kind, clip_str(&f.message, 300), f.ms) }
    }
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The one MCP server Ask gives its agent: this program's `serve --read-only`.
#[derive(Clone, Debug)]
pub struct WikiTools {
    pub server: PathBuf,
    pub env: Vec<(String, String)>,
}

/// The tools it may call.
pub const WIKI_TOOLS: [&str; 2] = ["context_search", "context_read"];

impl WikiTools {
    fn server(&self) -> McpServer {
        McpServer { name: "wiki".into(), command: self.server.clone(), args: vec!["serve".into(), "--read-only".into()], env: self.env.clone(), tools: WIKI_TOOLS.map(String::from).to_vec() }
    }
}

pub struct RunOpts<'a> {
    pub run_dir: &'a Path,
    pub abort: &'a AtomicBool,
    pub schema: &'a Value,
    pub schema_name: &'a str,
    pub tools: Option<&'a WikiTools>,
    /// Told of each step as Codex's `item.started` / `item.completed` events, whichever program runs.
    pub on_event: Option<&'a mut dyn FnMut(&Value)>,
}

pub struct ModelOut {
    pub output: Value,
    pub usage: Value,
    pub ms: i64,
}

/// Runs a model once, isolated: the final message as JSON, the token usage, how long it took. A
/// program whose own sign-in is refused gets the person's, if it can have that, and one more try.
pub fn run_model(cfg: &ModelCfg, prompt: &str, mut o: RunOpts<'_>) -> Result<ModelOut, ModelError> {
    if xenonet_harness::of_model(&cfg.model).is_none() {
        return Err(ModelError::new("config", format!("neither {} nor {} runs the model {}: choose another (window > Status > Models)", Harness::Claude.name(), Harness::Codex.name(), cfg.model), 0));
    }
    let h = Harness::of_model(&cfg.model);
    let agents = &cfg.agents;
    let (kit, place, server) = (h.program(), agents.cfg.place(h), o.tools.map(WikiTools::server));
    let call = Call {
        model: &cfg.model,
        effort: &cfg.reasoning_effort,
        prompt,
        schema: o.schema,
        schema_name: o.schema_name,
        run_dir: o.run_dir,
        server: server.as_ref(),
        timeout: Duration::from_secs_f64(cfg.timeout_seconds.max(1.0)),
        abort: o.abort,
    };
    let mut again = true;
    loop {
        let Some(program) = agents.cfg.program(h) else {
            agents.note_refusal(h);
            return Err(ModelError::new("signed_out", (if agents.cfg.off(h) { Trouble::Off } else { Trouble::Missing }).describe(h), 0));
        };
        let r = kit.run(&place, &program, &call, &mut |e| {
            if let (Some(f), Some(step)) = (o.on_event.as_mut(), step(e)) {
                f(&step);
            }
        });
        if r.as_ref().is_err_and(|f| f.kind == Kind::SignedOut) {
            if std::mem::take(&mut again) && kit.share_sign_in(&place, true) {
                continue;
            }
            agents.note_refusal(h);
        }
        return r.map(|a| ModelOut { output: a.output, usage: a.usage, ms: a.ms }).map_err(ModelError::from);
    }
}

/// An event as `RunOpts::on_event` promises it. The program's own tools and what xenonet-harness has
/// no name for are nothing the window shows.
fn step(e: &Event) -> Option<Value> {
    Some(match e {
        Event::ToolStarted(c) if c.server.is_some() => {
            json!({ "type": "item.started", "item": { "id": c.id, "type": "mcp_tool_call", "tool": c.tool, "arguments": c.arguments } })
        }
        Event::ToolDone { call: c, content, error } if c.server.is_some() => {
            let words = error.as_ref().filter(|w| !w.is_empty()).map(|w| json!({ "message": w }));
            let result = json!({ "content": content, "isError": error.is_some() });
            json!({ "type": "item.completed", "item": { "id": c.id, "type": "mcp_tool_call", "tool": c.tool, "arguments": c.arguments, "result": result, "error": words } })
        }
        Event::Said { id, text } => json!({ "type": "item.completed", "item": { "id": id, "type": "agent_message", "text": text } }),
        _ => return None,
    })
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> AgentState {
        AgentState::default()
    }

    fn not(t: Trouble) -> AgentState {
        AgentState { trouble: Some(t), ..Default::default() }
    }

    #[test]
    fn the_sign_in_command_names_the_installed_program() {
        let dir = std::env::temp_dir().join(format!("xenolith-installed-{}", crate::text::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join(exe("xenolith"));
        std::fs::write(&program, "").unwrap();
        assert_eq!(command_for(Some(&program)), in_a_shell(&program, &crate::paths::home_dir(&crate::paths::process_env())), "not the one beside this test");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_model_names_its_program() {
        for m in ["claude-sonnet-5-6", "claude-haiku-4-5-20251001", "sonnet", "Opus"] {
            assert_eq!(Harness::of_model(m), Harness::Claude, "{m}");
        }
        for m in ["gpt-6.1-sol", "o9", "codex-mini", "grok-5"] {
            assert_eq!(Harness::of_model(m), Harness::Codex, "{m}");
        }
        for h in HARNESSES {
            assert_eq!(Harness::of_model(h.default_model()), h);
        }
    }

    #[test]
    fn the_default_is_claude_unless_only_codex_can_run() {
        use Trouble::*;
        let pick = |claude, codex| default_harness(Some(&[claude, codex]));
        assert_eq!(default_harness(None), Harness::Claude);
        assert_eq!(pick(ready(), ready()), Harness::Claude);
        assert_eq!(pick(not(Missing), ready()), Harness::Codex);
        assert_eq!(pick(not(SignedOut), ready()), Harness::Codex);
        assert_eq!(pick(not(Refused), ready()), Harness::Codex);
        assert_eq!(pick(not(Missing), not(SignedOut)), Harness::Codex, "signing in is shorter than installing");
        assert_eq!(pick(not(SignedOut), not(SignedOut)), Harness::Claude);
        assert_eq!(pick(not(Missing), not(Missing)), Harness::Claude);
        assert_eq!(pick(not(Off), not(Refused)), Harness::Codex);
    }

    #[test]
    fn a_model_neither_program_runs_is_said_to_be_so() {
        let cfg = AgentCfg { codex_path: "off".into(), codex_home: "h".into(), codex_user_home: "p".into(), claude_path: "off".into(), claude_config_dir: None };
        let run = |model: &str| {
            let cfg = ModelCfg { model: model.into(), reasoning_effort: "low".into(), agents: Agents::new(cfg.clone(), None), timeout_seconds: 1.0 };
            let (schema, abort) = (json!({}), AtomicBool::new(false));
            run_model(&cfg, "hi", RunOpts { run_dir: Path::new("nowhere"), abort: &abort, schema: &schema, schema_name: "s", tools: None, on_event: None }).err().unwrap()
        };
        let e = run("grok-5");
        assert_eq!((e.kind.as_str(), e.message.as_str()), ("config", "neither Claude Code nor Codex runs the model grok-5: choose another (window > Status > Models)"));
        assert_eq!(run("gpt-6.1-sol").kind, "signed_out", "Codex's, which is off here");
    }

    #[test]
    fn failures_keep_the_kinds_callers_know() {
        for (kind, name) in [
            (Kind::SignedOut, "signed_out"),
            (Kind::RateLimited, "rate_limited"),
            (Kind::ModelNotFound, "model_unavailable"),
            (Kind::NotInstalled, "config"),
            (Kind::Config, "config"),
            (Kind::TimedOut, "timeout"),
            (Kind::BadOutput, "bad_output"),
            (Kind::Aborted, "aborted"),
            (Kind::Crashed, "model_error"),
            (Kind::Other, "model_error"),
        ] {
            let e = ModelError::from(Failure { kind, message: "x".repeat(400), retry_at: Some(5), ms: 3 });
            assert_eq!((e.kind.as_str(), e.message.len(), e.retry_at, e.ms), (name, 300, Some(5), 3));
        }
    }

    #[test]
    fn events_are_steps_the_window_can_show() {
        let shown = |e: &Event| step(e).and_then(|s| crate::askworker::step_from_event(&s));
        let call = |server: Option<&str>| xenonet_harness::ToolCall { id: "t".into(), server: server.map(String::from), tool: "context_read".into(), arguments: json!({ "target": "harbor" }) };
        let status = |e: &Event| shown(e).map(|s| (s["status"].as_str().unwrap_or("").to_string(), s["error"].as_str().unwrap_or("").to_string()));
        let done = |content: Value, error: Option<&str>| Event::ToolDone { call: call(Some("wiki")), content, error: error.map(String::from) };
        let text = json!([{ "type": "text", "text": "no such page" }]);
        assert_eq!(status(&Event::ToolStarted(call(Some("wiki")))), Some(("running".into(), String::new())));
        assert_eq!(status(&done(json!([]), None)), Some(("done".into(), String::new())));
        assert_eq!(status(&done(text, Some(""))), Some(("error".into(), "no such page".into())));
        assert_eq!(status(&done(Value::Null, Some("refused"))), Some(("error".into(), "refused".into())));
        assert_eq!(shown(&Event::Said { id: "s".into(), text: "Looking.".into() }).map(|s| s["text"].clone()), Some(json!("Looking.")));
        assert!(step(&Event::ToolStarted(call(None))).is_none() && step(&Event::Unknown { kind: "x".into() }).is_none());
    }

    #[test]
    fn what_the_folder_says_of_the_programs_is_checked() {
        let w = std::env::temp_dir().join(format!("xenolith-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&w);
        assert!(published(&w).is_none());
        let states = [not(Trouble::Refused), AgentState { path: Some("/bin/codex".into()), trouble: None, shared: true }];
        publish(&w, &states);
        assert_eq!(published(&w), Some(states));
        for bad in ["[]", "{\"claude\": {}}", "{\"claude\": {\"trouble\": \"rm -rf\"}, \"codex\": {}}", "{\"claude\": 1, \"codex\": 2}"] {
            std::fs::write(published_file(&w), bad).unwrap();
            assert!(published(&w).is_none(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&w);
    }

    #[cfg(unix)]
    #[test]
    fn its_own_command_can_be_pasted_in_a_terminal() {
        let of = |p: &str| in_a_shell(Path::new(p), Path::new("/home/w"));
        assert_eq!(of("/home/w/.local/share/xenolith/runtime/xenolith"), "~/.local/share/xenolith/runtime/xenolith");
        assert_eq!(of("/home/w/Library/Application Support/Xenolith/xenolith"), "\"$HOME/Library/Application Support/Xenolith/xenolith\"");
        assert_eq!(of("/opt/xenolith/xenolith"), "/opt/xenolith/xenolith");
    }
}
