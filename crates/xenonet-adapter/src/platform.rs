//! The `Platform` trait: one implementation per app or actor product, in
//! its own crate under adapters/, and the `Registry` of the ones a XenoNet
//! runs with. The core asks the registry; it never matches on an id.
//!
//! An adapter says what it is (`app`), decodes the hooks its app sends
//! (`decode_hook`), brings its doctor rows (`checks`), observes its actor
//! product (`observer`), and, as its code moves out of the core, watches
//! and reconciles its sessions and offers ways to deliver to, start and
//! connect its app. `watch` and `changed` say where its sessions'
//! files are and what a change to them means (`crate::watch`).

use crate::apps::App;
use crate::check::{Check, CheckCtx, CheckRow, Stop};
use crate::connect::{Format, Shared};
use crate::delivery::Ways;
use crate::dirs;
use crate::observe::Observer;
use crate::open::Opener;
use crate::plan_usage::PlanUsage;
use crate::processes::Rules;
use crate::reader::{Lister, ListerEnv, Native, Tailed};
use crate::watch::{Cursor, SessionEvent, WatchSpec};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use xenonet_model::actions::HookEvent;
use xenonet_os::paths::Zone;

/// A hook an app sent, read into what the engine acts on.
#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    pub event: HookEvent,
    /// The run's id, as the app names it (the part after the app's id in
    /// a session id).
    pub session: String,
    /// A subagent's id, when the event is a subagent's under its session.
    pub agent: Option<String>,
    pub cwd: Option<String>,
    /// Whether the session bypasses its permission checks, when the hook
    /// says.
    pub bypasses_permissions: Option<bool>,
    /// For a Stop: whether a Stop hook is already running (the app's own
    /// guard against a loop).
    pub stop_hook_active: bool,
    /// For a Stop: why the turn ended, when the app says (Grok Build's
    /// `end_turn`, `channel_closed`, `shutdown`).
    pub reason: Option<String>,
    /// For a tool event: the tool and its input.
    pub tool: Option<(String, Value)>,
}

/// The command that starts an app as an ACP agent on this machine: the
/// file to run, found, and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// What an adapter provides. Every method but `app` has a default: an
/// adapter brings what its platform has.
pub trait Platform: Send + Sync {
    /// Its registry entry.
    fn app(&self) -> &App;

    /// Its id in the registry.
    fn id(&self) -> &str {
        &self.app().id
    }

    /// A hook's body, as the app sent it, read into a `Hook`; None when
    /// the body names no session or no event XenoNet knows. The default
    /// reads Claude Code's field names, which Codex and Grok Build share.
    fn decode_hook(&self, event: &str, body: &Value) -> Option<Hook> {
        decode_claude_style(event, body)
    }

    /// The doctor checks this adapter brings, in the order they show.
    fn checks(&self) -> Vec<Box<dyn Check>> {
        Vec::new()
    }

    /// How the app's processes are told apart, for an app whose sessions
    /// XenoNet holds to its processes (the registry's `processes`).
    fn processes(&self) -> Option<Rules> {
        None
    }

    /// How live delivery reaches the app's sessions (the registry's
    /// `delivery`).
    fn delivery(&self) -> Option<Ways> {
        None
    }

    /// The app's own server that takes messages for its sessions, for an app
    /// whose ways in say it has one (`Ways::server`). Each keeps what it
    /// found, so the caller holds on to it.
    fn server(&self) -> Option<Box<dyn crate::server::Server>> {
        None
    }

    /// The app's connect, through its config format (the registry's
    /// `connect`).
    fn connect(&self, _app: &App, _shared: &Shared) -> Option<Box<dyn Format>> {
        None
    }

    /// The observer of its actor product, for an adapter whose product
    /// XenoNet observes (the products table's `observed`).
    fn observer(&self) -> Option<Box<dyn Observer>> {
        None
    }

    /// A reader of its transcripts for the live tailer, new for each
    /// telemetry, for an app whose lines XenoNet tails (the registry's
    /// `lines`).
    fn tailed(&self) -> Option<Box<dyn Tailed>> {
        None
    }

    /// Its reader of its own records, for an app with one (the registry's
    /// `native`).
    fn native(&self) -> Option<Box<dyn Native>> {
        None
    }

    /// Its lister of its sessions and transcripts, new for each map, for
    /// an app whose sessions the map lists.
    fn lister(&self, _env: &ListerEnv<'_>) -> Option<Box<dyn Lister>> {
        None
    }

    /// Where its sessions and transcripts are written, for the watcher
    /// (`crate::watch`), under the folders `env` names. None for an app
    /// whose sources can't be watched: its scan stays the way they're
    /// read, at start and in each reconcile.
    fn watch(&self, _env: &ListerEnv<'_>) -> Vec<WatchSpec> {
        Vec::new()
    }

    /// What changed in its sessions, given paths under its specs that
    /// changed (as the watcher names them: the cursor's specs say which
    /// is which), reading only what was added since `cursor`, which it
    /// moves on.
    fn changed(&self, _paths: &[PathBuf], _cursor: &mut Cursor) -> Vec<SessionEvent> {
        Vec::new()
    }

    /// What opens its sessions and projects in its desktop app, for an app
    /// the registry gives `open`.
    fn opener(&self) -> Option<Opener> {
        None
    }

    // ----- the doctor, the integrations and the map's zones -----

    /// The command `xenonet diagnose --ask` starts in the bundle's folder,
    /// for an app it asks (the registry's `ASKED`): the program and its
    /// arguments.
    fn ask(&self, _ask: &Ask<'_>) -> Option<(String, Vec<String>)> {
        None
    }

    /// The facts this adapter's doctor checks read that the doctor gathers
    /// on the machine they run on (`home` its home folder, `env` where
    /// desktop apps keep their folders, `look` its disk): each key and its
    /// value, in order.
    fn doctor_facts(&self, _home: &str, _env: &dirs::Env, _look: &mut dyn dirs::Look) -> Vec<(&'static str, Value)> {
        Vec::new()
    }

    /// Whether the app is installed, for an app whose session source runs
    /// a program of the app's own: where it isn't, what that source can't
    /// read is no failure.
    fn presence(&self) -> Option<Box<dyn Presence>> {
        None
    }

    /// Its command on this machine, for an app with one: where to find it
    /// and how to read its version, which the doctor holds against the
    /// version XenoNet was checked with (`check::installed`).
    fn command(&self) -> Option<Box<dyn Command>> {
        None
    }

    /// The doctor's words for how many of its sessions the map reads
    /// (`count`, as the source's health has it), or None to leave it out.
    fn counted_words(&self, _count: &Value) -> Option<String> {
        None
    }

    /// The zone that groups the throwaway folders the app makes, for an
    /// app that makes them.
    fn scratch(&self) -> Option<Scratch> {
        None
    }

    // ----- the map's lists, folders and sign-ins (xenonet-state) -----

    /// The map's setting that names the app's folder (Claude Code's
    /// projects folder, Codex's home, Grok Build's home), for an app whose
    /// sessions the map lists or whose transcripts it reads.
    fn folder_setting(&self) -> Option<&'static str> {
        None
    }

    /// Where a root the person named keeps what the map reads: the folder
    /// `folder_setting` names and the sign-in's file, for a root that is
    /// the folder its environment variable names (`CLAUDE_CONFIG_DIR`,
    /// `CODEX_HOME`). None for an app that has one folder only.
    fn root_paths(&self, _root: &str) -> Option<RootPaths> {
        None
    }

    /// Folders under `home` that look like another root of the app's
    /// (a sibling of its default folder that holds what the app keeps
    /// there), for the person to name or not. Nothing is read from them
    /// until she does.
    fn root_candidates(&self, _home: &str, _look: &mut dyn dirs::Look) -> Vec<String> {
        Vec::new()
    }

    /// The environment variables that sign the app in some other way than
    /// its folder's own sign-in and outrank it (a provider's API key, a
    /// token, a base URL). A run placed in a folder by an account does not
    /// keep them, since they would run it under another.
    fn sign_in_vars(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// The arguments that keep a run it starts from committing, pushing or
    /// running gh, for a project whose rule refuses (empty for an app with
    /// no such switch). A prefix rule, so a command written another way
    /// (`git -C x commit`, a script) isn't caught: the guard is a warning
    /// beyond it.
    fn refuse_args(&self) -> Vec<String> {
        Vec::new()
    }

    /// The folders its transcripts are in, under its folder (`folder`):
    /// where it writes them now first, which the live tailer follows, then
    /// where it archives them, which search and stats read too.
    fn transcript_dirs(&self, _folder: &str) -> Vec<String> {
        Vec::new()
    }

    /// A finder of its sessions' transcript files for stats, new for each
    /// map.
    fn session_files(&self) -> Option<Box<dyn SessionFiles>> {
        None
    }

    /// The name of the gatherer that lists its sessions for the map.
    fn sessions_gatherer(&self) -> String {
        format!("{}-sessions", self.id())
    }

    /// Whether its lister keeps projects of its own (Codex desktop's),
    /// which the map gathers as the source `<id>-projects`. The map lists
    /// such an app's sessions and sources before the others'.
    fn keeps_projects(&self) -> bool {
        false
    }

    /// Whether XenoNet renames its sessions where the app keeps their
    /// names (its lister's `rename`).
    fn renames(&self) -> bool {
        false
    }

    /// The program that runs the app on this machine, for an app XenoNet
    /// runs turns of its own with (the registry's `sorts`) or starts over
    /// ACP (`acp`), when the adapter finds one where its installer puts it;
    /// the app's id, or its ACP command, on the PATH otherwise.
    fn program(&self, _env: &dirs::Env, _platform: &str, _home: &str, _look: &mut dyn dirs::Look) -> Option<String> {
        None
    }

    /// The app's CLI to start sessions of it with, for an app whose adapter
    /// looks further than the PATH: `dirs::find_cli` asks. None when there
    /// is none, or its adapter has no order of its own.
    fn cli(&self, _env: &dirs::CliEnv, _platform: &str, _home: &str, _look: &mut dyn dirs::Look, _can_run: &mut dyn FnMut(&str) -> bool) -> Option<String> {
        None
    }

    /// How XenoNet runs a turn of its own with the app (the registry's
    /// `sorts`).
    fn own_turn(&self) -> Option<Box<dyn OwnTurn>> {
        None
    }

    /// How XenoNet starts the app as an ACP agent here, for an app the
    /// registry gives `acp`: its command on the PATH (on Windows with
    /// PATHEXT, so a shim's `.cmd` or the `.exe` is the file run), else
    /// where its adapter finds it (`program`), with the registry's
    /// arguments. None when it isn't an ACP app, or isn't installed.
    fn acp(&self, env: &dirs::CliEnv, platform: &str, home: &str, look: &mut dyn dirs::Look, can_run: &mut dyn FnMut(&str) -> bool) -> Option<AcpCommand> {
        let acp = self.app().acp.as_ref()?;
        let windows = platform == "win32";
        let program = xenonet_os::paths::on_path(&acp.command, &env.path, env.pathext.as_deref(), windows, can_run).or_else(|| self.program(&env.dirs, platform, home, look))?;
        Some(AcpCommand { program, args: acp.args.clone() })
    }

    /// The remote connectors its desktop app has set up, under that app's
    /// data folder `desktop_dir`, each by the id its tools' names carry and
    /// the name the person knows it by.
    fn connectors(&self, _desktop_dir: &str) -> Vec<(String, String)> {
        Vec::new()
    }

    /// How much of the account's plan is used, for an app whose vendor
    /// XenoNet can ask.
    fn plan_usage(&self) -> Option<Box<dyn PlanUsage>> {
        None
    }

    /// How XenoNet reads the account the app is signed in to, for an app
    /// with an identity (the registry's `identity`).
    fn signin(&self) -> Option<Signin> {
        None
    }
}

/// Finds a session's transcript files, for stats.
pub trait SessionFiles: Send {
    /// A session's files (its own, then its subagents', each with the
    /// subagent it's from), by the run's own id (`raw`), under the app's
    /// transcript folders (`dirs`), as of `now`.
    fn files(&mut self, dirs: &[String], raw: &str, now: f64) -> Vec<(String, Option<String>)>;

    /// What a subagent is for, by its transcript, for an app that writes it
    /// down beside it.
    fn label(&self, _file: &str) -> Option<String> {
        None
    }
}

/// Where an app keeps the account it's signed in to, and how XenoNet
/// reads it.
#[derive(Clone, Copy, Debug)]
pub struct Signin {
    /// The map's setting that names the file, or with `file`, the folder
    /// it's in.
    pub setting: &'static str,
    /// The file's name in that folder, when the setting names a folder.
    pub file: Option<&'static str>,
    /// The file's JSON read into identity/v1's account, or null for none,
    /// its records checked through the vendor's schemas.
    pub read: fn(&Value, &dyn crate::reader::VendorCheck) -> Value,
    /// The kinds its accounts were saved under before (Codex's `openai`).
    pub aliases: &'static [&'static str],
    /// The provider a session must name, or name none, to run under this
    /// account (Codex's `openai`); None for a session of any.
    pub provider: Option<&'static str>,
    /// Whether its transcripts name the account each session ran as
    /// (Claude Code's), read under its folder.
    pub owners: bool,
}

/// What a named root of an app holds: the folder the map's setting for the
/// app names (`folder_setting`), and the file of its sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootPaths {
    pub folder: String,
    pub signin: String,
}

/// The folders in `home` named `<prefix>…` (not `prefix` itself, and not a
/// file) that hold one of `markers`: what the adapters offer as the other
/// roots of their app.
pub fn sibling_roots(home: &str, prefix: &str, markers: &[&str], look: &mut dyn dirs::Look) -> Vec<String> {
    let Ok(names) = look.readdir(home) else { return Vec::new() };
    let mut out: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with(prefix) && n != prefix && !n.to_ascii_lowercase().contains(".json"))
        .map(|n| xenonet_os::paths::join(home, &n))
        .filter(|dir| markers.iter().any(|m| look.exists(&xenonet_os::paths::join(dir, m))))
        .collect();
    out.sort();
    out
}

/// What `xenonet diagnose --ask` gives the app it starts: the model
/// chosen, the bundle's folder, the folders of XenoNet's docs and code it
/// may read, and the prompt, which names AGENTS.md (the brief beside the
/// bundle, written as CLAUDE.md too).
#[derive(Clone, Copy, Debug)]
pub struct Ask<'a> {
    pub model: Option<&'a str>,
    pub dir: &'a str,
    pub sources: &'a [String],
    pub prompt: &'a str,
}

/// A turn XenoNet runs of its own with an app: the words for the day, or a
/// pass over the projects folder.
#[async_trait::async_trait]
pub trait OwnTurn: Send + Sync {
    /// The last message of one turn of `program` on `prompt`, in the shape
    /// of the JSON Schema `schema` when there's one, or why there's none as
    /// one line. The run may use the sign-in in the app's folder `home` and
    /// nothing else there (no instructions, hooks or plugins of the
    /// person's), runs no tools, keeps no session, and is ended when it
    /// takes too long.
    async fn ask(&self, program: &str, prompt: &str, schema: Option<Value>, home: &str) -> Result<String, String>;
}

/// Whether an app is installed here, as the doctor's checks see the
/// machine.
#[async_trait::async_trait(?Send)]
pub trait Presence {
    async fn installed(&self, c: &dyn CheckCtx) -> Result<bool, Stop>;
}

/// An app's own command, as the doctor's checks find it on the machine.
#[async_trait::async_trait(?Send)]
pub trait Command {
    /// The program to run, or None when the app isn't installed.
    async fn find(&self, c: &dyn CheckCtx) -> Result<Option<String>, Stop>;

    /// The arguments that make it print its version, which must ask
    /// nothing of the network and start nothing that stays.
    fn version_args(&self) -> &'static [&'static str] {
        &["--version"]
    }
}

/// A command found on the PATH under this name, and nowhere else.
#[derive(Clone, Copy, Debug)]
pub struct OnPath(pub &'static str);

#[async_trait::async_trait(?Send)]
impl Command for OnPath {
    async fn find(&self, c: &dyn CheckCtx) -> Result<Option<String>, Stop> {
        c.which(self.0).await
    }
}

/// A zone of the map that groups the throwaway folders an app makes: its
/// id, its name, and whether a folder's key (`xenonet_os::paths::path_key`)
/// is one of them.
#[derive(Clone, Copy, Debug)]
pub struct Scratch {
    pub id: &'static str,
    pub name: &'static str,
    pub holds: fn(&str) -> bool,
}

/// The zone a folder's key belongs to: the first adapter's scratch zone
/// that holds it, in the registry's order, then the temp folders', or
/// None.
pub fn scratch_zone(key: &str) -> Option<Zone> {
    if key.is_empty() {
        return None;
    }
    let apps = platforms().iter().find_map(|p| p.scratch().filter(|s| (s.holds)(key)).map(|s| Zone { id: s.id, name: s.name, app: Some(p.id()) }));
    apps.or_else(|| xenonet_os::paths::temp_zone(key).copied())
}

/// A hook in Claude Code's shape (`session_id`, `cwd`, `tool_name`,
/// `tool_input`, `permission_mode`, `agent_id`, `stop_hook_active`,
/// `reason`).
pub fn decode_claude_style(event: &str, body: &Value) -> Option<Hook> {
    let event = HookEvent::parse(event)?;
    let session = body.get("session_id")?.as_str().filter(|s| !s.is_empty())?.to_string();
    let text = |k: &str| body.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    Some(Hook {
        event,
        session,
        agent: text("agent_id"),
        cwd: text("cwd"),
        bypasses_permissions: body.get("permission_mode").and_then(Value::as_str).map(|m| m == "bypassPermissions"),
        stop_hook_active: body.get("stop_hook_active").and_then(Value::as_bool).unwrap_or(false),
        reason: text("reason"),
        tool: text("tool_name").map(|name| (name, body.get("tool_input").cloned().unwrap_or(Value::Null))),
    })
}

/// The adapters a XenoNet runs with, by app id, in the registry's order.
#[derive(Default)]
pub struct Registry {
    platforms: Vec<Arc<dyn Platform>>,
}

impl Registry {
    pub fn new(platforms: Vec<Arc<dyn Platform>>) -> Self {
        let mut r = Registry { platforms };
        r.platforms.sort_by_key(|p| crate::apps::apps().iter().position(|a| a.id == p.id()).unwrap_or(usize::MAX));
        r
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn Platform>> {
        self.platforms.iter().find(|p| p.id() == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn Platform>> {
        self.platforms.iter()
    }

    pub fn ids(&self) -> Vec<&str> {
        self.platforms.iter().map(|p| p.id()).collect()
    }

    /// Every adapter's doctor checks, in order.
    pub fn checks(&self) -> Vec<Box<dyn Check>> {
        self.platforms.iter().flat_map(|p| p.checks()).collect()
    }

    /// Their rows.
    pub fn check_rows(&self) -> Vec<CheckRow> {
        self.checks().iter().map(|c| c.row()).collect()
    }

    /// The adapters whose apps' processes XenoNet tells apart, with their
    /// rules, in order.
    pub fn processes(&self) -> Vec<(&App, Rules)> {
        self.platforms.iter().filter_map(|p| Some((p.app(), p.processes()?))).collect()
    }

    /// The adapters whose apps live delivery reaches, with their ways in.
    pub fn delivery(&self) -> Vec<(&App, Ways)> {
        self.platforms.iter().filter_map(|p| Some((p.app(), p.delivery()?))).collect()
    }

    /// The observers of the actor products the adapters bring, in order.
    pub fn observers(&self) -> Vec<Box<dyn Observer>> {
        self.platforms.iter().filter_map(|p| p.observer()).collect()
    }

    /// New readers of the tailed apps' transcripts, in order.
    pub fn tailed(&self) -> Vec<Box<dyn Tailed>> {
        self.platforms.iter().filter_map(|p| p.tailed()).collect()
    }

    /// The adapters whose apps have a reader of their own records, with
    /// the reader's row, in order.
    pub fn native(&self) -> Vec<(&App, Box<dyn Native>)> {
        self.platforms.iter().filter_map(|p| Some((p.app(), p.native()?))).collect()
    }

    /// The adapters whose apps' files can be watched, with their specs, in
    /// order, each under its app's own folders (`env`), for
    /// `watch::Sessions::start`.
    pub fn watches<'e>(&self, env: impl Fn(&App) -> ListerEnv<'e>) -> Vec<(Arc<dyn Platform>, Vec<WatchSpec>)> {
        self.platforms.iter().map(|p| (p.clone(), p.watch(&env(p.app())))).filter(|(_, specs)| !specs.is_empty()).collect()
    }

    /// New listers of the apps whose sessions the map lists, in order,
    /// each made for its app's own folders (`env`).
    pub fn listers<'e>(&self, env: impl Fn(&App) -> ListerEnv<'e>) -> Vec<(&App, Box<dyn Lister>)> {
        self.platforms.iter().filter_map(|p| Some((p.app(), p.lister(&env(p.app()))?))).collect()
    }
}

static INSTALLED: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();

/// Puts the adapters this XenoNet runs with in place, once: the composition
/// root (the binary's main) does, before anything asks. A second call
/// changes nothing.
pub fn install(platforms: Vec<Arc<dyn Platform>>) {
    let _ = INSTALLED.set(Registry::new(platforms));
}

/// The adapters in place: none, until `install` is called.
pub fn platforms() -> &'static Registry {
    static EMPTY: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    INSTALLED.get().unwrap_or_else(|| EMPTY.get_or_init(Registry::default))
}

#[cfg(test)]
mod tests {
    struct Home(Vec<&'static str>);
    impl dirs::Look for Home {
        fn exists(&mut self, p: &str) -> bool {
            self.0.contains(&p)
        }
        fn readdir(&mut self, _p: &str) -> Result<Vec<String>, dirs::Unreadable> {
            Ok(vec![".claude".into(), ".claude-work".into(), ".claude-empty".into(), ".claude.json".into(), ".claude.json.backup".into(), ".config".into()])
        }
        fn mtime(&mut self, _p: &str) -> f64 {
            0.0
        }
    }

    #[test]
    fn sibling_roots_are_folders_that_hold_what_the_app_keeps() {
        // Built with the platform's own join, since that is what the code under test uses.
        let at = |a: &str, b: &str| xenonet_os::paths::join(&xenonet_os::paths::join("/h", a), b);
        let mut look = Home(vec![
            Box::leak(at(".claude-work", "projects").into_boxed_str()),
            Box::leak(at(".claude", "projects").into_boxed_str()),
            Box::leak(at(".claude.json", "").into_boxed_str()),
        ]);
        assert_eq!(sibling_roots("/h", ".claude", &["projects", ".credentials.json"], &mut look), [at(".claude-work", "")]);
    }

    use super::*;
    use serde_json::json;

    struct Plain(App);
    impl Platform for Plain {
        fn app(&self) -> &App {
            &self.0
        }
    }

    #[test]
    fn hooks_decode_and_the_registry_keeps_the_apps_order() {
        let h = decode_claude_style(
            "PreToolUse",
            &json!({ "session_id": "abc", "cwd": "/w", "tool_name": "Edit", "tool_input": { "file_path": "/w/a" }, "permission_mode": "bypassPermissions" }),
        )
        .unwrap();
        assert_eq!((h.event, h.session.as_str(), h.cwd.as_deref(), h.bypasses_permissions), (HookEvent::PreToolUse, "abc", Some("/w"), Some(true)));
        assert_eq!(h.tool.as_ref().map(|(n, _)| n.as_str()), Some("Edit"));
        assert!(decode_claude_style("Stop", &json!({ "cwd": "/w" })).is_none(), "no session, no hook");
        assert!(decode_claude_style("Dance", &json!({ "session_id": "abc" })).is_none(), "no such event");
        let codex = crate::apps::app("codex").unwrap().clone();
        let claude = crate::apps::app("claude").unwrap().clone();
        let r = Registry::new(vec![Arc::new(Plain(codex)), Arc::new(Plain(claude))]);
        assert_eq!(r.ids(), ["claude", "codex"]);
        assert!(r.get("grok").is_none() && r.check_rows().is_empty());
    }
}
