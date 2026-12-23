//! The agents the curator and Ask can run: the person's own Codex CLI and Claude Code.
//!
//! The model's name says which one runs it (`claude-…` or a Claude alias: Claude Code; anything
//! else: Codex), so choosing a model is the whole choice. This module finds the programs, works out
//! whether each is signed in, picks the default when nobody chose, and runs one with nothing of the
//! person's setup in it (codex.rs, claude.rs). It reads no credential file: it looks at whether one
//! is there and when it changed, and asks the program itself for the rest.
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
use crate::{claude, codex};
use regex::Regex;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Harness {
    Claude,
    Codex,
}

/// In the order the default prefers them.
pub const HARNESSES: [Harness; 2] = [Harness::Claude, Harness::Codex];

impl Harness {
    /// Which program runs a model.
    pub fn of_model(model: &str) -> Harness {
        let m = model.to_ascii_lowercase();
        if m.starts_with("claude") || ["opus", "sonnet", "haiku", "fable"].contains(&m.as_str()) { Harness::Claude } else { Harness::Codex }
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
        match self {
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
        }
    }

    /// The account its sign-in is for.
    pub fn account(self) -> &'static str {
        match self {
            Harness::Claude => "Claude",
            Harness::Codex => "ChatGPT",
        }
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

    /// The program: where config.json says, else on the PATH, else in the usual places. A path that
    /// went away (a Node upgrade moves npm's programs) is looked for again, not reported as broken.
    pub fn program(&self, h: Harness) -> Option<PathBuf> {
        if self.off(h) {
            return None;
        }
        let configured = Path::new(self.configured(h));
        if configured.components().count() > 1 && configured.is_file() {
            return Some(configured.to_path_buf());
        }
        find_program(h.as_str(), &crate::paths::home_dir(&crate::paths::process_env()), std::env::var_os("PATH"))
    }

    /// The file whose change means someone signed in (or out). Only its time is looked at.
    fn credentials(&self, h: Harness) -> Vec<PathBuf> {
        match h {
            Harness::Codex => vec![self.codex_home.join("auth.json"), self.codex_user_home.join("auth.json")],
            Harness::Claude => {
                let dir = self.claude_config_dir.clone().unwrap_or_else(|| crate::paths::home_dir(&crate::paths::process_env()).join(".claude"));
                vec![dir.join(".credentials.json")]
            }
        }
    }

    fn stamp(&self, h: Harness) -> String {
        self.credentials(h).iter().map(|f| file_stamp(f)).collect::<Vec<_>>().join("|")
    }
}

/// When a file last changed, as a signature ("" when it is not there).
pub fn file_stamp(p: &Path) -> String {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string()).unwrap_or_default()
}

/// The folders programs like these are installed in, which a service's PATH often leaves out.
fn usual_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for (var, rest) in [("APPDATA", "npm"), ("LOCALAPPDATA", "Programs\\claude"), ("LOCALAPPDATA", "Microsoft\\WinGet\\Links"), ("ProgramFiles", "nodejs")] {
            if let Some(d) = std::env::var_os(var) {
                dirs.push(PathBuf::from(d).join(rest));
            }
        }
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".bun").join("bin"));
        return dirs;
    }
    dirs.extend(
        [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin", ".local/share/mise/shims", ".asdf/shims", ".local/share/pnpm", "Library/pnpm", ".cargo/bin", ".nix-profile/bin"]
            .iter()
            .map(|d| home.join(d)),
    );
    // A Node version manager keeps npm's programs per version: the newest first.
    for versions in [".nvm/versions/node", ".local/share/fnm/node-versions", ".fnm/node-versions"] {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> =
            std::fs::read_dir(home.join(versions)).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
        for (_, d) in found {
            dirs.push(d.join("bin"));
            dirs.push(d.join("installation").join("bin"));
        }
    }
    if let Some(user) = home.file_name() {
        dirs.push(Path::new("/etc/profiles/per-user").join(user).join("bin"));
    }
    dirs.extend(["/opt/homebrew/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/local/bin", "/usr/bin", "/run/current-system/sw/bin", "/snap/bin"].map(PathBuf::from));
    dirs
}

pub fn find_program(name: &str, home: &Path, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    let on_path: Vec<PathBuf> = path.map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    on_path.into_iter().chain(usual_dirs(home)).filter(|d| d.is_absolute()).flat_map(|d| exts.iter().map(move |e| d.join(format!("{name}{e}")))).find(|p| runnable(p))
}

fn runnable(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    m.is_file()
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

/// `xenolith` as a person types it in a terminal: the one beside this program, since the installer
/// puts it on nobody's PATH.
pub fn xenolith() -> String {
    static CMD: LazyLock<String> = LazyLock::new(|| {
        let here = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(exe("xenolith")))).filter(|p| p.is_file());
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
        let mut signed_in = match h {
            Harness::Claude => claude::signed_in(&self.cfg, &program),
            Harness::Codex => {
                codex::use_persons_sign_in(&self.cfg, false);
                codex::signed_in(&self.cfg, &program)
            }
        };
        if h == Harness::Codex && !signed_in && codex::use_persons_sign_in(&self.cfg, true) {
            signed_in = codex::signed_in(&self.cfg, &program);
        }
        let trouble = if !signed_in {
            Some(Trouble::SignedOut)
        } else if refused {
            Some(Trouble::Refused)
        } else {
            None
        };
        AgentState { path: Some(crate::wiki::disp(&program)), trouble, shared: h == Harness::Codex && codex::shares_sign_in(&self.cfg) }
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

    /// The Claude account's models (claude::models), when Claude Code can run and was not asked in
    /// the last ten minutes. The caller keeps the list.
    pub fn claude_models(&self) -> Option<Vec<Value>> {
        {
            let mut g = self.inner.lock().unwrap();
            if !g.states.as_ref().is_some_and(|s| state(s, Harness::Claude).ready()) || now_ms() - g.listed_at < 10 * 60_000 {
                return None;
            }
            g.listed_at = now_ms();
        }
        claude::models(&self.cfg, &self.cfg.program(Harness::Claude)?)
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
/// Codex whose own sign-in is refused gets the person's, if there is one, and one more try.
pub fn run_model(cfg: &ModelCfg, prompt: &str, mut o: RunOpts<'_>) -> Result<ModelOut, ModelError> {
    let h = Harness::of_model(&cfg.model);
    let agents = &cfg.agents;
    let mut again = true;
    loop {
        let Some(program) = agents.cfg.program(h) else {
            agents.note_refusal(h);
            return Err(ModelError::new("signed_out", (if agents.cfg.off(h) { Trouble::Off } else { Trouble::Missing }).describe(h), 0));
        };
        std::fs::create_dir_all(o.run_dir.join("work")).map_err(|e| ModelError::new("model_error", e.to_string(), 0))?;
        let r = match h {
            Harness::Claude => claude::run(cfg, &program, prompt, &mut o),
            Harness::Codex => codex::run(cfg, &program, prompt, &mut o),
        };
        if let Err(e) = &r
            && e.kind == "signed_out"
        {
            if h == Harness::Codex && std::mem::take(&mut again) && codex::use_persons_sign_in(&agents.cfg, true) {
                continue;
            }
            agents.note_refusal(h);
        }
        return r;
    }
}

/// Tells a run's listener of a step. A listener that panics must not break the run.
pub(crate) fn tell(listener: &mut Option<&mut dyn FnMut(&Value)>, e: &Value) {
    if let Some(f) = listener.as_mut() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(e)));
    }
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// `node`, for a program that is a JavaScript entry point (npm's `codex` on Linux and macOS, or a
/// test double): XENOLITH_NODE, a node next to the program's link (npm puts both in one bin folder),
/// PATH, then the usual install places.
fn find_node(link: &Path) -> PathBuf {
    if let Some(n) = std::env::var_os("XENOLITH_NODE").filter(|n| !n.is_empty()) {
        return PathBuf::from(n);
    }
    let beside = link.parent().map(|d| d.join(exe("node"))).filter(|p| p.is_file());
    beside.or_else(|| find_program("node", &crate::paths::home_dir(&crate::paths::process_env()), std::env::var_os("PATH"))).unwrap_or_else(|| PathBuf::from(exe("node")))
}

/// How to start a program: (program, leading args). A JavaScript entry point runs with node.
pub fn start_with(link: &Path) -> (PathBuf, Vec<String>) {
    let target = std::fs::canonicalize(link).unwrap_or_else(|_| link.to_path_buf());
    let t = target.to_string_lossy();
    let shown = crate::text::display_path(t.strip_prefix(r"\\?\").unwrap_or(&t));
    static JS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.[cm]?js$").unwrap());
    if JS.is_match(&shown) {
        return (find_node(link), vec![shown]);
    }
    if !cfg!(windows) {
        let mut head = [0u8; 128];
        if let Ok(n) = std::fs::File::open(&target).and_then(|mut f| f.read(&mut head)) {
            let line = String::from_utf8_lossy(&head[..n]).split('\n').next().unwrap_or("").to_string();
            static NODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#!.*\bnode\b").unwrap());
            if NODE.is_match(&line) {
                return (find_node(link), vec![shown]);
            }
        }
    }
    (link.to_path_buf(), vec![])
}

/// The program as a child of its own: no window, and its own process group, so `kill_tree` stops it
/// and what it started.
pub(crate) fn command(program: &Path, args: &[String]) -> Command {
    let (program, lead) = start_with(program);
    let mut cmd = Command::new(program);
    cmd.args(lead).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// Stops a child and everything it started: taskkill /T on Windows, the process group elsewhere.
pub fn kill_tree(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ok = Command::new("taskkill.exe")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            let _ = child.kill();
        }
    }
    #[cfg(unix)]
    {
        // SAFETY: plain syscall on our own child's process group.
        let r = unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
        if r != 0 {
            let _ = child.kill();
        }
    }
}

/// How a child ended.
pub(crate) struct Ran {
    /// -2: the program could not be found; -1: it could not be started, or was killed.
    pub code: i32,
    pub timed_out: bool,
    pub stderr: String,
}

/// Runs `cmd` with `input` on its stdin, handing each JSON line of its output to `on_line`, until it
/// ends, `abort` is set, `on_line` returns false (stop: it has what it wanted) or time runs out.
pub(crate) fn run_child(mut cmd: Command, input: &str, timeout: Duration, abort: &AtomicBool, mut on_line: impl FnMut(Value) -> bool) -> Ran {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ran { code: if e.kind() == std::io::ErrorKind::NotFound { -2 } else { -1 }, timed_out: false, stderr: e.to_string() },
    };
    let (tx, rx) = mpsc::channel::<Value>();
    let out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Ok(e) = serde_json::from_str::<Value>(line.trim()) {
                let _ = tx.send(e);
            }
        }
    });
    let mut err = child.stderr.take().unwrap();
    let stderr = Arc::new(Mutex::new(String::new()));
    let err_buf = stderr.clone();
    let err_reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = err.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let mut b = err_buf.lock().unwrap();
            if b.len() < 64_000 {
                b.push_str(&String::from_utf8_lossy(&chunk[..n]));
            }
        }
    });
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let deadline = Instant::now() + timeout;
    let (mut timed_out, mut killed, mut done) = (false, false, false);
    let status = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(e) => {
                if !killed && !on_line(e) {
                    killed = true;
                    kill_tree(&mut child);
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => done = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !killed && (abort.load(Ordering::SeqCst) || Instant::now() > deadline) {
            timed_out = !abort.load(Ordering::SeqCst);
            killed = true;
            kill_tree(&mut child);
        }
        if done && let Ok(Some(s)) = child.try_wait() {
            break s;
        }
        if done {
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let _ = reader.join();
    let _ = err_reader.join();
    let _ = writer.join();
    let stderr = std::mem::take(&mut *stderr.lock().unwrap());
    Ran { code: status.code().unwrap_or(-1), timed_out, stderr }
}

/// Runs a short question to a program (`login status`): (exit code, what it printed). Half a minute.
pub(crate) fn ask_program(mut cmd: Command) -> (Option<i32>, String) {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (None, e.to_string()),
    };
    let out = Arc::new(Mutex::new(String::new()));
    let readers: Vec<_> = [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
        .into_iter()
        .flatten()
        .map(|mut r| {
            let out = out.clone();
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = r.read_to_string(&mut s);
                out.lock().unwrap().push_str(&s);
            })
        })
        .collect();
    let t0 = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if t0.elapsed() > Duration::from_secs(30) => {
                kill_tree(&mut child);
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break None,
        }
    };
    for r in readers {
        let _ = r.join();
    }
    let text = out.lock().unwrap().clone();
    (code, text)
}

/// The kind of failure a program's own words describe.
pub fn classify(text: &str) -> &'static str {
    static SIGNED_OUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)not logged in|log ?in again|sign in again|could not be refreshed|unauthori[sz]ed|\b401\b|login required|no auth|run /login|invalid api key|failed to authenticate|oauth token|authentication_error").unwrap()
    });
    static RATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)usage limit|rate.?limit|\b429\b|quota exceeded|too many requests|hit your [a-z0-9 -]{0,30}limit|limit reached|credit balance").unwrap());
    static MODEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)model[^\n]{0,80}(is not supported|not supported when|does not exist|not found|not available|is unavailable|unsupported|may not exist)|(unknown|invalid|unsupported) model|unsupported value[^\n]{0,80}(reasoning|effort)|is not supported with the [^\n]{0,60}model").unwrap()
    });
    static CONFIG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)unknown configuration field|unknown feature|unexpected argument|error parsing -c|invalid value for|unknown option|argument missing|is invalid\. (allowed|must)").unwrap()
    });
    if SIGNED_OUT.is_match(text) {
        "signed_out"
    } else if RATE.is_match(text) {
        "rate_limited"
    } else if MODEL.is_match(text) {
        "model_unavailable"
    } else if CONFIG.is_match(text) {
        "config"
    } else {
        "model_error"
    }
}

/// "try again at 3:45 PM", "resets 3:45pm", "resets 3pm" -> epoch ms, if the message says when.
pub fn retry_at(text: &str) -> Option<i64> {
    use chrono::{Local, TimeZone};
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:try again (?:at|after)|resets(?: at)?) ([^.\n]+)").unwrap());
    static HM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([0-9]{1,2}):([0-9]{2})\s*(am|pm)?|([0-9]{1,2})\s*(am|pm)").unwrap());
    let when = AT.captures(text)?.get(1)?.as_str().trim().to_string();
    if let Some(t) = crate::text::parse_ms(&when).or_else(|| chrono::DateTime::parse_from_rfc2822(&when).ok().map(|d| d.timestamp_millis())) {
        return Some(t);
    }
    let c = HM.captures(&when)?;
    let mut h: u32 = c.get(1).or(c.get(4))?.as_str().parse().ok()?;
    let m: u32 = c.get(2).map_or(Ok(0), |m| m.as_str().parse()).ok()?;
    match c.get(3).or(c.get(5)).map(|a| a.as_str().to_lowercase()).as_deref() {
        Some("pm") if h < 12 => h += 12,
        Some("am") if h == 12 => h = 0,
        _ => {}
    }
    let today = Local::now().date_naive();
    let mut t = Local.from_local_datetime(&today.and_hms_opt(h, m, 0)?).earliest()?;
    if t.timestamp_millis() < now_ms() {
        t += chrono::Duration::days(1);
    }
    Some(t.timestamp_millis())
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
    fn a_model_names_its_program() {
        for m in ["claude-sonnet-5-6", "claude-haiku-4-5-20251001", "sonnet", "Opus"] {
            assert_eq!(Harness::of_model(m), Harness::Claude, "{m}");
        }
        for m in ["gpt-6.1-sol", "o9", "codex-mini"] {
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
    fn classifies_failures() {
        assert_eq!(classify("{\"detail\":\"The 'gpt-x' model is not supported when using Codex with a ChatGPT account.\"}"), "model_unavailable");
        assert_eq!(classify("Unsupported value: 'ultra' is not supported with the 'gpt-5.5' model. Supported values are: 'low', 'medium'."), "model_unavailable");
        assert_eq!(classify("The model `nope` does not exist or you do not have access to it."), "model_unavailable");
        assert_eq!(classify("There's an issue with the selected model (claude-nope-9). It may not exist or you may not have access to it."), "model_unavailable");
        assert_eq!(classify("Error: 401 Unauthorized"), "signed_out");
        assert_eq!(classify("Invalid API key · Please run /login"), "signed_out");
        assert_eq!(classify("You've hit your usage limit."), "rate_limited");
        assert_eq!(classify("You've hit your weekly limit · resets 3pm"), "rate_limited");
        assert_eq!(classify("error: unexpected argument '--foo'"), "config");
        assert_eq!(classify("error: unknown option '--foo'"), "config");
        assert_eq!(classify("something else"), "model_error");
    }

    #[test]
    fn retry_time() {
        for text in ["Usage limit reached. Try again at 3:45 PM.", "You've hit your limit · resets 3pm", "resets at 15:45"] {
            let t = retry_at(text).unwrap_or_else(|| panic!("{text}"));
            assert!(t > now_ms() && t - now_ms() <= 86_400_000 + 3_600_000, "{text}");
        }
        assert!(retry_at("no time here").is_none());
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

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_where_it_moved_to() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("xenolith-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let bin = home.join(".nvm/versions/node/v24.1.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A name no computer has, so the machine's own PATH and /usr/bin can't answer.
        let name = "xenolith-test-agent";
        std::fs::write(bin.join(name), "#!/bin/sh\n").unwrap();
        assert_eq!(find_program(name, &home, None), None, "not executable");
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_program(name, &home, None), Some(bin.join(name)));
        assert_eq!(find_program(name, &home, Some("relative/bin".into())), Some(bin.join(name)), "a relative PATH entry is skipped");
        let _ = std::fs::remove_dir_all(&home);
    }
}
