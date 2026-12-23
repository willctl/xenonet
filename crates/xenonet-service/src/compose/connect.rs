//! Connecting your agents from the service (xenonet-adapter's connect,
//! through the adapters in place): what XenoNet adds to Claude Code's,
//! Codex's and Grok Build's own settings, shown first and taken out again.
//! The files and the agents' CLIs (claude mcp, codex mcp) are here, with
//! XenoNet's instances from the app's table; the hooks and servers run the
//! xenonet command the launcher names. It sits in the composition, since it
//! needs XenoNet's install (xenonet-components) beside the runtime's files
//! and processes.

use crate::compose::runtime::exec::{self, Spec};
use crate::compose::runtime::fs;
use crate::compose::runtime::Setup;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use xenonet_adapter::connect::{named_roots, Connect as Core, Instance, Machine, Options, Problem};
use xenonet_api::cores::{Connect, CoreError, R};
use xenonet_api::instances::INSTANCES;
use xenonet_os::fs::FsError;
use xenonet_store::Db;

/// This machine: its files, and the agents' CLIs on PATH.
struct Here;

fn problem(e: FsError) -> Problem {
    Problem { message: e.message, code: e.code }
}

impl Machine for Here {
    fn read_text(&mut self, file: &str) -> Result<String, Problem> {
        fs::read_text(file).map_err(problem)
    }
    fn write_like(&mut self, file: &str, text: &str, like: &str) -> Result<(), Problem> {
        fs::write_like(file, text.as_bytes(), like).map_err(problem)
    }
    fn exists(&mut self, path: &str) -> bool {
        fs::exists(path)
    }
    fn real(&mut self, path: &str) -> String {
        fs::real(path)
    }
    fn make_dir(&mut self, dir: &str) -> Result<(), Problem> {
        fs::mkdir_all(dir).map_err(problem)
    }
    fn copy(&mut self, from: &str, to: &str) -> Result<(), Problem> {
        fs::copy(from, to).map_err(problem)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Problem> {
        fs::rename(from, to).map_err(problem)
    }
    fn remove(&mut self, file: &str) -> Result<(), Problem> {
        fs::remove_if_there(file).map_err(problem)
    }
    /// A CLI on PATH (XenoNet's PATH is your login shell's).
    fn cli(&mut self, name: &str) -> Option<String> {
        let path = std::env::var("PATH").unwrap_or_default();
        xenonet_os::paths::on_path(name, &path, std::env::var("PATHEXT").ok().as_deref(), cfg!(windows), &mut |f: &str| std::path::Path::new(f).exists())
    }
    /// A CLI's output, or what it said went wrong.
    fn run(&mut self, bin: &str, args: &[String], env: &[(String, String)]) -> Result<String, Problem> {
        let mut s = Spec::new(bin, args, 20000);
        s.env = std::iter::once(("ELECTRON_RUN_AS_NODE".into(), None)).chain(env.iter().map(|(k, v)| (k.clone(), Some(v.clone())))).collect();
        exec::run_full(&s).map(|(out, _)| out).map_err(|f| {
            let said = xenonet_text::text::trim(&f.stderr).to_string();
            Problem::new(if said.is_empty() { f.message } else { said })
        })
    }
}

/// This system as Node's process.platform names it.
fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// The xenonet binary the hooks and servers run: XENONET_BIN, installed
/// XenoNet's launcher, which never moves, else this one.
pub(crate) fn bin(setup: &Setup) -> String {
    let env: xenonet_components::runtime::Env = std::env::vars().map(|(k, v)| (k, Value::String(v))).collect();
    let m = xenonet_components::runtime::Machine { platform: platform().into(), arch: std::env::consts::ARCH.into(), home: setup.home.clone() };
    let this = std::env::current_exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    xenonet_components::runtime::xenonet_bin(&env, &m, &this)
}

/// Connect, for the apps' own folders and those she named (`xenonet
/// folders`), which are read each time, so one named or taken away since
/// the service started counts.
pub struct ConnectDriver {
    options: Options,
    db: Option<Arc<Db>>,
}

impl ConnectDriver {
    pub fn new(setup: &Setup) -> ConnectDriver {
        let env = |k: &str| std::env::var(k).ok();
        let options = Options {
            port: f64::from(setup.port),
            demo: setup.demo,
            bin: bin(setup),
            home: setup.home.clone(),
            claude_config_dir: env("CLAUDE_CONFIG_DIR"),
            codex_home: env("CODEX_HOME"),
            grok_home: env("GROK_HOME"),
            // Installed XenoNet's console operator, which Desktop registers.
            console_mcp: env("XENONET_LAUNCHER_BIN").is_some_and(|b| !b.is_empty()) || setup.launcher_exec.is_some(),
            platform: platform().into(),
            instances: INSTANCES.iter().map(|i| Instance { id: i.id.into(), name: i.name.into(), port: f64::from(i.port) }).collect(),
            ..Options::default()
        };
        ConnectDriver { options, db: setup.db.clone() }
    }

    async fn run<T: Send + 'static>(&self, f: impl FnOnce(&Core, &mut Here) -> Result<T, Problem> + Send + 'static) -> R<T> {
        let (options, db) = (self.options.clone(), self.db.clone());
        run_on(move || {
            let named = db.map(|d| d.setting(NAMED)).transpose().map_err(|e| Problem::new(format!("the folders you named can't be read: {}", e.message)))?;
            f(&Core::new(Options { roots: named_roots(&named.unwrap_or_default()), ..options }), &mut Here)
        })
        .await
    }
}

/// What the store keeps the folders she named for each app under.
const NAMED: &str = "apps.roots";

/// The folders she named, from a state folder whose service isn't running:
/// `{ app: [folder] }`, null without a store there, or why it can't be read.
pub fn named_in(state_dir: &str) -> Result<Value, String> {
    let dir = std::path::Path::new(state_dir);
    if !dir.join(xenonet_store::FILE).exists() {
        return Ok(Value::Null);
    }
    Db::open(dir).and_then(|db| db.setting(NAMED)).map_err(|e| e.message)
}

async fn run_on<T: Send + 'static>(f: impl FnOnce() -> Result<T, Problem> + Send + 'static) -> R<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| CoreError::new(e.to_string()))?.map_err(|p| CoreError { code: p.code, ..CoreError::new(p.message) })
}

/// The apps a request names; None for every one.
fn asked(apps: &Value) -> Option<Vec<String>> {
    let id = |v: &Value| v.as_str().map(str::to_string);
    match apps {
        Value::Null => None,
        Value::Array(a) => Some(a.iter().filter_map(id).collect()),
        other => Some(id(other).into_iter().collect()),
    }
}

#[async_trait]
impl Connect for ConnectDriver {
    async fn preview(&self) -> R<Value> {
        self.run(|c, k| Ok(c.preview(k))).await
    }
    async fn apply(&self, apps: Value) -> R<Value> {
        self.run(move |c, k| {
            let apps = asked(&apps).unwrap_or_else(|| c.installed_ids(k));
            c.apply(k, &apps)
        })
        .await
    }
    async fn remove(&self, apps: Value) -> R<Value> {
        self.run(move |c, k| c.remove(k, &asked(&apps).unwrap_or_else(|| c.ids()))).await
    }
    async fn remove_root(&self, app: &str, root: &str) -> R<Value> {
        let Some(core) = Core::in_root(&self.options, app, root) else {
            return Err(CoreError::new(format!("{app} keeps its settings in one folder, so there is none to take XenoNet out of")));
        };
        let done = serde_json::json!({ "app": app, "root": root, "hooks": "removed" });
        run_on(move || core.remove(&mut Here, &core.ids())).await.map(|_| done)
    }
    async fn hook_connected(&self, event: &str) -> R<bool> {
        let (options, event) = (self.options.clone(), event.to_string());
        run_on(move || Core::new(options).hook_connected(&mut Here, &event)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The rest of connecting a named folder is tested with a made-up machine
    // (adapters/all/tests/connect.rs): `Here` would find the real commands.
    #[cfg(unix)]
    #[test]
    fn an_apps_command_runs_with_the_folder_its_given() {
        let env = [("CLAUDE_CONFIG_DIR".to_string(), "/h/.claude-work".to_string())];
        let args = ["-c".to_string(), "echo $CLAUDE_CONFIG_DIR".to_string()];
        assert_eq!(Here.run("/bin/sh", &args, &env).unwrap().trim(), "/h/.claude-work");
    }

    #[test]
    fn a_request_names_apps_or_every_one() {
        assert_eq!(asked(&Value::Null), None);
        assert_eq!(asked(&serde_json::json!(["codex", 5])), Some(vec!["codex".to_string()]));
        assert_eq!(asked(&serde_json::json!("codex")), Some(vec!["codex".to_string()]));
        assert_eq!(asked(&serde_json::json!(5)), Some(vec![]), "nothing it names, not every one");
    }

    #[cfg(unix)]
    #[test]
    fn a_settings_file_keeps_its_link_and_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        use xenonet_adapter::connect::Shared;
        let dir = std::env::temp_dir().join(format!("xenonet-connect-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let (kept, file) = (dir.join("dotfiles/settings.json"), dir.join("settings.json"));
        std::fs::write(&kept, "{}").unwrap();
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink("dotfiles/settings.json", &file).unwrap();
        Shared::write_json(&mut Here, &file.to_string_lossy(), &serde_json::json!({ "a": 1 })).unwrap();
        assert!(std::fs::symlink_metadata(&file).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{\n  \"a\": 1\n}\n");
        assert_eq!(std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(dir.join("dotfiles")).unwrap().count(), 1, "no temporary file left");
        assert_eq!(std::fs::read_to_string(dir.join("settings.json.before-xenonet")).unwrap(), "{}");
        // One that's read-only is changed too, and stays read-only.
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o444)).unwrap();
        Shared::write_json(&mut Here, &file.to_string_lossy(), &serde_json::json!({ "a": 2 })).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{\n  \"a\": 2\n}\n");
        assert_eq!(std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o444);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
