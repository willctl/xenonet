//! The settings the map reads (through xenonet-components' config): its folders, the projects scan's limits, the
//! readers that are on, identities and the windows a session counts as
//! active in. Worked out once, after the demo's world has moved the
//! folders. With them, what the map's runtime reads from outside: the
//! clock and git, the system's unless a test gives its own.

use crate::runtime::util::lock;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use xenonet_components::config::{config, Field, Finds};
use xenonet_text::text::display;

/// Longer than an app that works takes, a Codex server's start included.
const LIST_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct MapConfig {
    pub demo: bool,
    pub host: String,
    pub port: Value,
    pub home_dir: String,
    /// The projects folder XENONET_PROJECTS_DIR or ~/Projects names; the
    /// one in use can be another you chose (`crate::workspace`).
    pub projects_dir: String,
    pub project_limits: Value,
    pub codex_home: String,
    /// Grok Build's folder: GROK_HOME, or ~/.grok.
    pub grok_home: String,
    pub claude_desktop_dir: Option<String>,
    pub claude_usage: bool,
    pub claude_projects_dir: String,
    pub identities: bool,
    pub numbat_file: Option<String>,
    pub readers: HashSet<String>,
    pub hide_identities: bool,
    pub claude_config_file: String,
    pub gh_config_dir: String,
    pub state_dir: String,
    pub cache_dir: String,
    pub wiki_dir: Option<String>,
    pub wiki_server: Value,
    pub hidden_resources: Vec<String>,
    /// activeWindowMs, recentWindowMs and projectActiveMs, as
    /// `crate::graph::build_graph` reads them from the config.
    pub windows: Value,
    pub platform: String,
    /// XENONET_PROJECTS_DIR, which locks the projects folder (never in the
    /// demo).
    pub env_projects_dir: Option<String>,
    /// The environment the service runs in.
    pub env: Map<String, Value>,
    /// The settings the adapters name (an app's folder, its sign-in's
    /// file), by name.
    pub named: HashMap<String, String>,
    /// The folders the person named for an app, beside its default one
    /// (`name_roots`); nothing else is read. The one setting that changes
    /// while the service runs, so it's shared by the config's copies.
    named_roots: Arc<Mutex<Vec<AppRoot>>>,
    /// The clock the map's runtime reads (the system's).
    pub clock: crate::runtime::util::Clock,
    /// How long a refresh waits for an app to list its sessions
    /// (`crate::runtime::listing`).
    pub list_within: std::time::Duration,
    /// Where it runs git (this machine's).
    pub git: crate::runtime::git::Git,
}

/// One folder an app's sessions and sign-in are read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRoot {
    pub app: String,
    /// The folder the app's variable names (`CLAUDE_CONFIG_DIR`,
    /// `CODEX_HOME`); None for the app's default one.
    pub root: Option<String>,
    /// What the map's setting for the app's folder holds for this root.
    pub folder: String,
    /// The file the root's sign-in is in.
    pub signin: Option<String>,
}

struct Found<'a> {
    world: Option<&'a Value>,
    env: &'a Map<String, Value>,
    home: &'a str,
    platform: &'a str,
}

struct Disk;
impl xenonet_adapter::dirs::Look for Disk {
    fn exists(&mut self, p: &str) -> bool {
        std::path::Path::new(p).exists()
    }
    fn readdir(&mut self, p: &str) -> Result<Vec<String>, xenonet_adapter::dirs::Unreadable> {
        let names = std::fs::read_dir(p).map_err(|_| xenonet_adapter::dirs::Unreadable)?;
        let mut out: Vec<String> = names.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned())).collect();
        out.sort();
        Ok(out)
    }
    fn mtime(&mut self, p: &str) -> f64 {
        std::fs::metadata(p).ok().and_then(|m| xenonet_os::fs::mtime_ms_of(&m).ok()).unwrap_or(f64::NAN)
    }
}

fn var(env: &Map<String, Value>, k: &str) -> Option<String> {
    env.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The environment the desktop apps' folders depend on.
pub fn dirs_env(env: &Map<String, Value>) -> xenonet_adapter::dirs::Env {
    xenonet_adapter::dirs::Env {
        claude_desktop_dir: var(env, "XENONET_CLAUDE_DESKTOP_DIR").filter(|d| !d.is_empty()),
        local_app_data: var(env, "LOCALAPPDATA"),
        app_data: var(env, "APPDATA"),
        xdg_config_home: var(env, "XDG_CONFIG_HOME"),
    }
}

impl Found<'_> {
    fn context_env(&self) -> xenonet_sources::xenolith::Env {
        self.env.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect()
    }
}

impl Finds for Found<'_> {
    fn world(&mut self) -> Value {
        self.world.cloned().unwrap_or(Value::Null)
    }
    fn context(&mut self) -> Value {
        xenonet_sources::xenolith::find_context_dir(&self.context_env(), self.home, self.platform).map_or(Value::Null, |(dir, server)| json!({ "dir": dir, "server": server }))
    }
    fn context_server(&mut self, dir: Option<&str>) -> Value {
        dir.map_or(Value::Null, |d| Value::String(xenonet_sources::xenolith::context_server_of(d, &self.context_env(), self.home, self.platform)))
    }
    fn claude_desktop_dir(&mut self) -> Option<String> {
        xenonet_adapter::dirs::find_claude_desktop_dir(&dirs_env(self.env), self.platform, self.home, &mut Disk)
    }
}

/// The platform as process.platform names it.
pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else {
        "linux"
    }
}

/// The environment as process.env has it.
pub fn process_env() -> Map<String, Value> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, Value::String(v.into_string().ok()?)))).collect()
}

impl MapConfig {
    /// The map's settings for this command line and environment, with the
    /// demo's world when there is one. `home` is your home folder.
    pub fn new(demo: bool, dev: bool, env: Map<String, Value>, home: &str, world: Option<&Value>) -> MapConfig {
        let platform = platform();
        let mut argv = Vec::new();
        if demo {
            argv.push("--demo".to_string());
        }
        if dev {
            argv.push("--dev".to_string());
        }
        let mut finds = Found { world, env: &env, home, platform };
        let c = config(&argv, &env, home, platform, &mut finds);
        let json = |k: &str| match c.get(k) {
            Some(Field::Json(v)) => v.clone(),
            Some(Field::Num(n)) => xenonet_text::json::number(*n),
            Some(Field::Set(list)) => json!(list),
            Some(Field::Nums(ns)) => Value::Object(ns.iter().map(|(k, v)| (k.to_string(), xenonet_text::json::number(*v))).collect()),
            None => Value::Null,
        };
        let text = |k: &str| match json(k) {
            Value::String(s) => s,
            Value::Null => String::new(),
            v => display(&v),
        };
        let maybe = |k: &str| match json(k) {
            Value::String(s) => Some(s),
            _ => None,
        };
        let set = |k: &str| match c.get(k) {
            Some(Field::Set(list)) => list.clone(),
            _ => Vec::new(),
        };
        let flag = |k: &str| json(k) == Value::Bool(true);
        let env_projects_dir = if demo { None } else { var(&env, "XENONET_PROJECTS_DIR").filter(|d| !d.is_empty()) };
        let named =
            xenonet_adapter::platforms().iter().flat_map(|p| p.folder_setting().into_iter().chain(p.signin().map(|s| s.setting))).map(|k| (k.to_string(), text(k))).collect();
        MapConfig {
            demo: flag("demo"),
            host: text("host"),
            port: json("port"),
            home_dir: text("homeDir"),
            projects_dir: text("projectsDir"),
            project_limits: json("projectLimits"),
            codex_home: text("codexHome"),
            grok_home: text("grokHome"),
            claude_desktop_dir: maybe("claudeDesktopDir"),
            claude_usage: flag("claudeUsage"),
            claude_projects_dir: text("claudeProjectsDir"),
            identities: flag("identities"),
            numbat_file: maybe("numbatFile"),
            readers: set("readers").into_iter().collect(),
            hide_identities: flag("hideIdentities"),
            claude_config_file: text("claudeConfigFile"),
            gh_config_dir: text("ghConfigDir"),
            state_dir: text("stateDir"),
            cache_dir: text("cacheDir"),
            wiki_dir: maybe("wikiDir"),
            wiki_server: json("wikiServer"),
            hidden_resources: set("hiddenResources"),
            windows: json!({ "activeWindowMs": json("activeWindowMs"), "projectActiveMs": json("projectActiveMs"), "recentWindowMs": json("recentWindowMs") }),
            platform: platform.into(),
            env_projects_dir,
            env,
            named,
            named_roots: Arc::default(),
            clock: crate::runtime::util::Clock::system(),
            list_within: LIST_WITHIN,
            git: crate::runtime::git::Git::default(),
        }
    }

    pub fn hidden(&self) -> HashSet<String> {
        self.hidden_resources.iter().cloned().collect()
    }

    /// A setting an adapter names (`named`), "" when none is.
    pub fn setting(&self, name: Option<&str>) -> &str {
        name.and_then(|n| self.named.get(n)).map_or("", String::as_str)
    }

    /// The folder an app's sessions are read from, as the settings have it
    /// (its adapter's `folder_setting`); "" for an app without one.
    pub fn folder(&self, app: &str) -> &str {
        self.setting(xenonet_adapter::platforms().get(app).and_then(|p| p.folder_setting()))
    }

    /// Reads the folders the person named (`laid_out`) from now on.
    pub fn name_roots(&self, named: &std::collections::BTreeMap<String, Vec<String>>) {
        *lock(&self.named_roots) = self.laid_out(named);
    }

    /// The folders the person named (app to paths): each a root its adapter
    /// lays out, except one that is the app's default folder, a repeat, or
    /// for an app with one folder only.
    fn laid_out(&self, named: &std::collections::BTreeMap<String, Vec<String>>) -> Vec<AppRoot> {
        let mut out: Vec<AppRoot> = Vec::new();
        for (app, paths) in named {
            let Some(p) = xenonet_adapter::platforms().get(app) else { continue };
            for path in paths {
                let Some(laid) = p.root_paths(path) else { continue };
                if laid.folder == self.folder(app) || out.iter().any(|r| r.app == *app && r.root.as_deref() == Some(path.as_str())) {
                    continue;
                }
                out.push(AppRoot { app: app.clone(), root: Some(path.clone()), folder: laid.folder, signin: Some(laid.signin) });
            }
        }
        out
    }

    /// Every folder an app is read from: its default one, then those the
    /// person named. An app that keeps no folder has none.
    pub fn roots(&self, app: &str) -> Vec<AppRoot> {
        let Some(p) = xenonet_adapter::platforms().get(app) else { return Vec::new() };
        let Some(setting) = p.folder_setting() else { return Vec::new() };
        let signin = p.signin().map(|s| {
            let at = self.setting(Some(s.setting));
            s.file.map_or_else(|| at.to_string(), |f| std::path::Path::new(at).join(f).to_string_lossy().into_owned())
        });
        let mut out = vec![AppRoot { app: app.to_string(), root: None, folder: self.setting(Some(setting)).to_string(), signin }];
        out.extend(lock(&self.named_roots).iter().filter(|r| r.app == app).cloned());
        out
    }

    /// The folders an app's adapter proposes as another root of its own,
    /// that aren't read now. Nothing is read from them.
    pub fn root_candidates(&self, app: &str) -> Vec<String> {
        let Some(p) = xenonet_adapter::platforms().get(app) else { return Vec::new() };
        let have: Vec<String> = self.roots(app).into_iter().filter_map(|r| r.root).collect();
        p.root_candidates(&self.home_dir, &mut Disk).into_iter().filter(|c| !have.contains(c) && p.root_paths(c).is_some_and(|l| l.folder != self.folder(app))).collect()
    }

    /// What one of XenoNet's own turns said (the narration, or a pass over
    /// the projects folder), with the app the registry `sorts` with, signed
    /// in as its folder is.
    pub async fn own_turn(&self, prompt: &str, schema: Option<Value>) -> Result<String, String> {
        let app = xenonet_adapter::apps::sorter().ok_or("no app XenoNet runs its own turns with")?;
        let turn = xenonet_adapter::platforms().get(&app.id).and_then(|p| p.own_turn()).ok_or_else(|| format!("XenoNet can't run a turn of its own with {}", app.name))?;
        turn.ask(&self.sorter_program(), prompt, schema, self.folder(&app.id)).await
    }

    /// The program XenoNet runs its own turns with (the registry's
    /// `sorts`): the one XENONET_CODEX_BIN names, else the one its adapter
    /// finds, else its id on the PATH.
    fn sorter_program(&self) -> String {
        if let Some(b) = var(&self.env, "XENONET_CODEX_BIN").filter(|b| !b.is_empty()) {
            return b;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let id = xenonet_adapter::apps::sorter().map_or("", |a| a.id.as_str());
        xenonet_adapter::platforms().get(id).and_then(|p| p.program(&dirs_env(&self.env), &self.platform, &home, &mut Disk)).unwrap_or_else(|| id.to_string())
    }
}

// Spelled as on a unix host, where paths are posix. (Two attributes:
// clippy takes only a plain cfg(test) for test code.)
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_reads_its_world() {
        let world = json!({ "home": "/w/home", "projectsDir": "/w/home/Projects", "codexHome": "/w/home/.codex", "claudeRoot": "/w/home/.claude/projects", "stateDir": "/w/state", "cacheDir": "/w/cache", "wikiDir": "/w/home/wiki", "claudeDesktopDir": "/w/home/claude-desktop" });
        let c = MapConfig::new(true, true, Map::new(), "/home/nova", Some(&world));
        assert!(c.demo && !c.claude_usage);
        assert_eq!((c.home_dir.as_str(), c.projects_dir.as_str(), c.claude_projects_dir.as_str()), ("/w/home", "/w/home/Projects", "/w/home/.claude/projects"));
        assert_eq!(c.claude_config_file, "/w/home/.claude.json");
        assert_eq!(c.wiki_server, "xenolith");
        assert_eq!(c.windows["activeWindowMs"], 600000);
        assert!(c.readers.is_empty() && c.numbat_file.is_none());
        let mut env = Map::new();
        env.insert("XENONET_READERS".into(), json!("opencode, cursor"));
        let c = MapConfig::new(false, false, env, "/home/nova", None);
        assert!(c.readers.contains("opencode") && c.readers.contains("cursor"));
        assert_eq!(c.projects_dir, "/home/nova/Projects");
    }

    #[test]
    fn only_the_folders_that_were_named_are_read() {
        xenonet_platforms::install();
        let home = std::env::temp_dir().join(format!("xenonet-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in [".claude/projects", ".claude-work/projects", ".claude-other/projects", ".codex/sessions", ".codex-work/sessions"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let h = home.to_string_lossy().into_owned();
        let mut env = Map::new();
        env.insert("HOME".into(), json!(h));
        let c = MapConfig::new(false, false, env, &h, None);
        let work = home.join(".claude-work").to_string_lossy().into_owned();
        // Nothing is named yet: the default folder only, and the others are proposed.
        assert_eq!(c.roots("claude").len(), 1);
        assert_eq!(c.root_candidates("claude"), [home.join(".claude-other").to_string_lossy().into_owned(), work.clone()]);
        assert_eq!(c.root_candidates("codex"), [home.join(".codex-work").to_string_lossy().into_owned()]);
        let mut named = std::collections::BTreeMap::new();
        named.insert("claude".to_string(), vec![work.clone(), work.clone(), c.folder("claude").trim_end_matches("/projects").to_string()]);
        c.name_roots(&named);
        // The one named is read beside the default (once, and the default's own folder is no second root); the other is not.
        let roots = c.roots("claude");
        assert_eq!(roots.iter().map(|r| r.root.clone()).collect::<Vec<_>>(), [None, Some(work.clone())]);
        assert_eq!(roots[1].folder, format!("{work}/projects"));
        assert_eq!(roots[1].signin.as_deref(), Some(format!("{work}/.claude.json").as_str()));
        let read = crate::runtime::state::all_transcript_dirs(&c, "claude");
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|d| !d.contains(".claude-other")), "{read:?}");
        assert_eq!(c.roots("codex").len(), 1, "an app nothing was named for keeps its one");
        assert!(!c.root_candidates("claude").contains(&work));
        let _ = std::fs::remove_dir_all(home);
    }
}
