//! The machine a run of the checks is on (`checks::DoctorHost`), and the
//! run itself: this machine's files and programs and, inside the service,
//! XenoNet's own state through the other cores. The service's run
//! (`runtime`) and the one `xenonet doctor` makes when no XenoNet answers
//! (`run_here`) are this one run, so they can't say different things of
//! the same machine: without a service, the checks that need XenoNet
//! running say so.
//!
//! The checks run side by side, each given 8 seconds.

use crate::checks::{self, DoctorHost};
use crate::run;
use crate::runtime::Parts;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;
use xenonet_api::cores::CoreError;
use xenonet_os::error::Failure;
use xenonet_os::fx::{self, BoxFuture, RunOptions};
use xenonet_os::sync::Locked;
use xenonet_text::time::now_ms;

const CHECK_MS: u64 = 8000;
pub(crate) const DAY_MS: f64 = 24.0 * 3600e3;

/// What the checks ask of the crates the doctor doesn't know, which the
/// composition root gives.
#[derive(Clone, Copy)]
pub struct Asks {
    /// Why the store in a state folder can't be used, if it can't
    /// (`xenonet_store::standing`).
    pub standing: fn(&str) -> Option<String>,
    /// The machine signing key's row (its verdict), from the key folder:
    /// where the key is, and that it opens; None before it's made
    /// (`xenonet_keys::machine_standing`).
    pub machine_key: fn(&std::path::Path) -> Option<Value>,
    /// The process lookups' self-test (`{ supported, peer, chain, exe }`).
    /// It waits on programs, so it's called off the runtime's threads.
    pub procs: fn() -> Value,
    /// Whether the git on PATH, on this platform, is the stub that needs
    /// the Command Line Tools (`xenonet_sources::git::needs_dev_tools`).
    pub git_needs_tools: fn(&str, Option<&str>) -> bool,
}

/// The networks across machines, as this machine keeps them.
pub trait Network: Send + Sync {
    /// What the firewall's check reads: null when this machine is in none,
    /// else that it's in one (`inNetwork`).
    fn standing(&self) -> Value;
    /// The network's own checks; none when this machine is in none.
    fn rows(&self) -> Vec<NetworkRow>;
}

/// A check of the network across machines: its id, its title, and its
/// verdict once it's asked.
pub struct NetworkRow {
    pub id: String,
    pub title: String,
    pub verdict: BoxFuture<Value>,
}

impl NetworkRow {
    /// One whose verdict is known already.
    pub fn ready(id: &str, title: &str, verdict: Value) -> NetworkRow {
        NetworkRow { id: id.into(), title: title.into(), verdict: Box::pin(std::future::ready(verdict)) }
    }
}

/// One run's machine: the folders it looks in, and what it asks.
pub(crate) struct Machine {
    /// config.js's settings, for `paths`.
    pub(crate) paths: Value,
    pub(crate) home: String,
    pub(crate) version: String,
    pub(crate) asks: Asks,
    /// XenoNet's own state, inside the service.
    pub(crate) service: Option<Arc<Parts>>,
}

/// The checks run on these folders with no XenoNet to ask.
pub async fn run_here(paths: Value, version: &str, asks: Asks, only: Option<&[String]>) -> Value {
    // The home folder the paths are for: the demo world's, for the demo.
    let home = paths.get("homeDir").and_then(Value::as_str).map_or_else(|| xenonet_os::home_dir(&|k| std::env::var(k).ok()), String::from);
    let m = Arc::new(Machine { paths, home, version: version.into(), asks, service: None });
    let facts = m.facts(&json!({}));
    m.run(facts, Vec::new(), only).await
}

fn failure(e: CoreError) -> Failure {
    Failure::msg(e.message)
}

impl Machine {
    fn path(&self, k: &str) -> Option<String> {
        self.paths.get(k).filter(|v| xenonet_text::text::truthy(Some(v))).map(xenonet_text::text::display)
    }

    /// What the checks read as data: what this machine has, with `more` of
    /// it, which the service has. What nobody gives is null.
    pub(crate) fn facts(&self, more: &Value) -> Value {
        let mut facts = json!({
            "self": null,
            "base": null,
            "baseName": null,
            "health": null,
            "live": null,
            "connect": null,
            "paths": self.paths,
            "home": self.home,
            "platform": xenonet_os::platform(),
            "electron": null,
            "node": null,
            "byHand": null,
            "projectsDirSet": fx::env_set("XENONET_PROJECTS_DIR").is_some(),
            "grokKeySet": fx::env_set("XAI_API_KEY").is_some(),
            "actors": "none",
        });
        if let Value::Object(m) = &mut facts {
            m.extend(adapter_facts(&self.home).into_iter().map(|(k, v)| (k.to_string(), v)));
            m.extend(more.as_object().cloned().unwrap_or_default());
        }
        facts
    }

    /// Every check (or those `only` keeps), each in 8 seconds at most, and
    /// their summary.
    pub(crate) async fn run(self: Arc<Self>, facts: Value, network: Vec<NetworkRow>, only: Option<&[String]>) -> Value {
        let started = now_ms();
        // Each check: its id, group and title, and what it takes when it
        // isn't one of `checks`.
        let mut all: Vec<(String, String, String, Option<BoxFuture<Value>>)> =
            checks::all().into_iter().map(|(id, g, t)| (id.to_string(), g.to_string(), t.to_string(), None)).collect();
        all.extend(network.into_iter().map(|r| (r.id, "Network".into(), r.title, Some(r.verdict))));
        // Where the machine signing key is, once it's made: a key in the TPM
        // or the Secure Enclave that doesn't open is a failure here, since
        // XenoNet never makes a new one in its place.
        let key = self.path("stateDir").and_then(|d| (self.asks.machine_key)(&std::path::Path::new(&d).join("identity")));
        if let Some(verdict) = key {
            let r = NetworkRow::ready("network.signing", "This machine's signing key is where it was made", verdict);
            all.push((r.id, "Network".into(), r.title, Some(r.verdict)));
        }
        let picked: Vec<_> = all.into_iter().filter(|(id, ..)| only.is_none_or(|o| run::kept(id, o))).collect();
        let runs = picked.into_iter().map(|(id, group, title, own)| {
            let (facts, m) = (facts.clone(), self.clone());
            async move {
                let t0 = now_ms();
                let check = own.unwrap_or_else(|| Box::pin(one(id.clone(), facts, m)));
                let r = tokio::time::timeout(Duration::from_millis(CHECK_MS), check)
                    .await
                    .unwrap_or_else(|_| json!({ "status": "warn", "detail": format!("didn't finish in {} seconds", CHECK_MS / 1000) }));
                let mut out = Map::new();
                out.insert("id".into(), json!(id));
                out.insert("group".into(), json!(group));
                out.insert("title".into(), json!(title));
                for (k, v) in r.as_object().into_iter().flatten() {
                    out.insert(k.clone(), v.clone());
                }
                out.insert("ms".into(), xenonet_text::json::number((now_ms() - t0).max(0.0)));
                Value::Object(out)
            }
        });
        let results: Vec<Value> = join_all(runs.collect()).await;
        json!({ "at": xenonet_text::json::number(started), "ms": xenonet_text::json::number(now_ms() - started), "results": results, "summary": run::summarize(&results) })
    }
}

#[cfg(unix)]
#[expect(unsafe_code, reason = "access(2), which std doesn't wrap")]
fn writable(p: &str) -> bool {
    let Ok(c) = std::ffi::CString::new(p) else { return false };
    // SAFETY: access() only reads the NUL-terminated path, which outlives
    // the call.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn writable(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

#[cfg(unix)]
#[expect(unsafe_code, reason = "statvfs(3), which std doesn't wrap")]
fn statfs(p: &str) -> Option<Value> {
    // Its counts are 32 bits on macOS and 64 on Linux; JS numbers either way.
    fn n(v: impl Into<u64>) -> f64 {
        v.into() as f64
    }
    let c = std::ffi::CString::new(p).ok()?;
    // SAFETY: statvfs is a plain C struct of numbers, for which all zeros is
    // a valid value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path is NUL-terminated and `st` a struct statvfs(3) may
    // write, both alive for the call.
    if unsafe { libc::statvfs(c.as_ptr(), &raw mut st) } != 0 {
        return None;
    }
    Some(json!({ "bsize": n(st.f_frsize), "blocks": n(st.f_blocks), "bfree": n(st.f_bfree), "bavail": n(st.f_bavail), "files": n(st.f_files), "ffree": n(st.f_ffree) }))
}

#[cfg(not(unix))]
fn statfs(_: &str) -> Option<Value> {
    None
}

fn fs_error(e: xenonet_os::fs::FsError) -> Value {
    let mut m = Map::new();
    m.insert("message".into(), json!(e.message));
    if let Some(c) = e.code {
        m.insert("code".into(), json!(c));
    }
    Value::Object(m)
}

// run(file, args, ms) as machine() runs a program: never an error, and
// without ELECTRON_RUN_AS_NODE.
async fn run_program(file: &str, args: &[String], ms: f64) -> Value {
    fx::exec_file(file, args, ms.max(1.0) as u64, RunOptions { remove: vec!["ELECTRON_RUN_AS_NODE".into()], ..Default::default() }).await.to_value()
}

/// gitAvailable() (core/git.js): git on PATH, and on a Mac, the Command
/// Line Tools it needs.
async fn git_available(needs_tools: fn(&str, Option<&str>) -> bool) -> bool {
    let git = fx::on_path("git");
    let mut ok = git.is_some();
    if needs_tools(xenonet_os::platform(), git.as_deref()) {
        let r = fx::exec_file("/usr/bin/xcode-select", &["-p".into()], 3000, RunOptions::default()).await;
        if !r.ok() {
            ok = false;
        }
    }
    ok
}

struct Disk;

impl xenonet_adapter::dirs::Look for Disk {
    fn exists(&mut self, p: &str) -> bool {
        std::fs::metadata(p).is_ok()
    }
    fn readdir(&mut self, p: &str) -> Result<Vec<String>, xenonet_adapter::dirs::Unreadable> {
        xenonet_os::paths::read_dir_sorted(std::path::Path::new(p))
            .map(|v| v.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .map_err(|_| xenonet_adapter::dirs::Unreadable)
    }
    fn mtime(&mut self, p: &str) -> f64 {
        std::fs::metadata(p).ok().and_then(|m| xenonet_os::fs::mtime_ms_of(&m).ok()).unwrap_or(0.0)
    }
}

/// The facts the adapters' checks read that the doctor gathers here
/// (Codex's command, `codexBin`), in the adapters' order.
fn adapter_facts(home: &str) -> Vec<(&'static str, Value)> {
    let env = xenonet_adapter::dirs::Env {
        claude_desktop_dir: None,
        local_app_data: fx::env_set("LOCALAPPDATA"),
        app_data: fx::env_set("APPDATA"),
        xdg_config_home: fx::env_set("XDG_CONFIG_HOME"),
    };
    xenonet_adapter::platforms().iter().flat_map(|p| p.doctor_facts(home, &env, &mut Disk)).collect()
}

/// machine().launcher(): the launcher hooks and MCP servers run, when
/// there is one, what it says of itself, its version and the one this
/// XenoNet ships, the launcher script built in.
pub async fn launcher() -> Result<Value, Value> {
    let env = fx::env_map();
    let home = xenonet_os::home_dir(&|k| std::env::var(k).ok());
    let m = xenonet_components::runtime::Machine { platform: xenonet_os::platform().into(), arch: String::new(), home };
    let dir = xenonet_os::paths::join(&xenonet_components::runtime::runtime_dir(&env, &m), "launcher");
    // The xenonet binary first, which entries run now; it's a copy of the
    // Tools' own, so it's as new as they are.
    let bin = xenonet_os::paths::join(&dir, if cfg!(windows) { "xenonet.exe" } else { "xenonet" });
    if std::fs::metadata(&bin).is_ok() {
        let r = run_program(&bin, &["--launcher".into()], 8000.0).await;
        let said = r["stdout"].as_str().and_then(|s| xenonet_text::json::parse(s).ok()).unwrap_or(Value::Null);
        let ships = xenonet_components::install::launcher_version(Some(xenonet_components::install::LAUNCHER_SCRIPT));
        let version = said.get("launcher").cloned().unwrap_or_else(|| xenonet_text::json::number(ships));
        return Ok(json!({ "dir": dir, "said": said, "version": version, "ships": xenonet_text::json::number(ships) }));
    }
    let node = xenonet_os::paths::join(&dir, if cfg!(windows) { "node.exe" } else { "node" });
    let entry = xenonet_os::paths::join_all(&[&dir, "cli", "xenonet.js"]);
    if std::fs::metadata(&node).is_err() || std::fs::metadata(&entry).is_err() {
        return Ok(Value::Null);
    }
    let r = run_program(&node, &[entry.clone(), "--launcher".into()], 8000.0).await;
    let said = r["stdout"].as_str().and_then(|s| xenonet_text::json::parse(s).ok()).unwrap_or(Value::Null);
    let read = |f: &str| std::fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| fs_error(xenonet_os::fs::FsError::of(e, "open", f)));
    let version = xenonet_components::install::launcher_version(Some(&read(&entry)?));
    let ships = xenonet_components::install::launcher_version(Some(xenonet_components::install::LAUNCHER_SCRIPT));
    Ok(json!({ "dir": dir, "said": said, "version": xenonet_text::json::number(version), "ships": xenonet_text::json::number(ships) }))
}

/// The program a restart of the service runs (installed_runtime's
/// service_root), when this service is an installed Service's: XenoNet Dev,
/// or a binary named by XENONET_SERVICE_BIN, isn't started from there, so
/// a restart doesn't move it. Null otherwise.
pub fn restart_exe() -> Value {
    use xenonet_components::{install, packages, runtime};
    let env = fx::env_map();
    let home = xenonet_os::home_dir(&|k| std::env::var(k).ok());
    let m = runtime::Machine { platform: xenonet_os::platform().into(), arch: String::new(), home };
    let dir = xenonet_os::paths::join(&packages::components_dir(&env, &m), "service");
    let (Some(me), Ok(dir)) = (xenonet_os::fs::running_exe(), xenonet_os::fs::realpath_native(&dir)) else { return Value::Null };
    if !std::path::Path::new(&me).starts_with(&dir) {
        return Value::Null;
    }
    let Ok(Some(service)) = packages::current_component("service", &env, &m) else { return Value::Null };
    if !install::has_binary(&service, &m.platform) {
        return Value::Null;
    }
    let (root, _) = install::service_root(&service, &env, &m);
    let exe = xenonet_os::paths::join_all(&[&root, "bin", runtime::bin_name(&m.platform)]);
    xenonet_os::fs::realpath_native(&exe).map_or(Value::Null, Value::String)
}

/// The folders of the user's saved Path, read from the registry on
/// Windows; null elsewhere.
async fn saved_path() -> Value {
    if xenonet_os::platform() != "win32" {
        return Value::Null;
    }
    let env = fx::env_map();
    let reg = xenonet_components::command::reg_exe(&env);
    let (mut read, mut dirs) = (false, Vec::new());
    for key in xenonet_components::command::PATH_KEYS {
        let r = fx::exec_file(&reg, &xenonet_components::command::reg_query(key), 5000, RunOptions::default()).await;
        if !r.ok() {
            continue;
        }
        read = true;
        dirs.extend(xenonet_components::command::reg_path(&r.stdout, &env));
    }
    if read {
        json!(dirs)
    } else {
        Value::Null
    }
}

// The drift log the last XenoNet to run here kept: its file, when you
// last looked, and its records.
fn kept_drift(cache_dir: &str) -> (Option<String>, Option<f64>, Vec<Value>) {
    let file = xenonet_os::paths::join(cache_dir, xenonet_schema::drift::DRIFT_FILE);
    let (looked, records) = xenonet_schema::drift::read_drift_file(std::path::Path::new(&file)).unwrap_or_default();
    (Some(file), looked, records)
}

/// The machine as the checks ask it. A check runs on a thread of its own
/// (fx::local); what it asks that waits runs on the run's own runtime.
struct Here {
    m: Arc<Machine>,
    rt: tokio::runtime::Handle,
}

impl Here {
    async fn on<T: Send + 'static>(&self, f: impl std::future::Future<Output = T> + Send + 'static, or: T) -> T {
        self.rt.spawn(f).await.unwrap_or(or)
    }

    // The service's cores, with actors on.
    fn actors(&self) -> Option<&Parts> {
        self.m.service.as_deref().filter(|p| p.cores.actors.is_some())
    }
}

#[async_trait(?Send)]
impl DoctorHost for Here {
    async fn now(&self) -> f64 {
        now_ms()
    }
    async fn local_time(&self, ms: f64) -> String {
        xenonet_os::clock::local_time(ms)
    }
    async fn which(&self, cmd: &str) -> Option<String> {
        fx::on_path(cmd)
    }
    async fn exists(&self, path: &str) -> bool {
        !path.is_empty() && std::fs::metadata(path).is_ok()
    }
    async fn run(&self, file: &str, args: &[&str], ms: f64) -> Value {
        let (file, args): (String, Vec<String>) = (file.into(), args.iter().map(ToString::to_string).collect());
        self.on(async move { run_program(&file, &args, ms).await }, Value::Null).await
    }
    async fn read_text(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
    async fn readdir(&self, path: &str) -> Result<Vec<String>, Failure> {
        xenonet_os::paths::read_dir_sorted(std::path::Path::new(path))
            .map(|v| v.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .map_err(|e| xenonet_os::fs::FsError::of(e, "scandir", path).into())
    }
    async fn writable(&self, dir: &str) -> bool {
        writable(dir)
    }
    async fn statfs(&self, dir: &str) -> Option<Value> {
        statfs(dir)
    }
    async fn store(&self, dir: &str) -> Option<String> {
        (self.m.asks.standing)(dir)
    }
    async fn command(&self) -> Value {
        let dir = xenonet_components::command::command_dir(&self.m.home, xenonet_os::platform(), fx::env_set("LOCALAPPDATA").as_deref());
        let st = xenonet_components::command::command_state(Some(&dir), std::env::var("PATH").ok().as_deref(), xenonet_os::platform());
        json!({ "file": st.file, "installed": st.installed, "ours": st.ours, "runs": st.runs, "broken": st.broken, "onPath": st.on_path })
    }
    async fn saved_path(&self) -> Value {
        self.on(saved_path(), Value::Null).await
    }
    async fn procs(&self) -> Value {
        let (ask, unsupported) = (self.m.asks.procs, || json!({ "supported": false }));
        self.on(async move { tokio::task::spawn_blocking(ask).await.unwrap_or_else(|_| unsupported()) }, unsupported()).await
    }
    async fn git_available(&self) -> bool {
        self.on(git_available(self.m.asks.git_needs_tools), false).await
    }
    async fn launcher(&self) -> Result<Value, Failure> {
        self.on(async { launcher().await.map_err(|e| Failure::from_value(&e)) }, Ok(Value::Null)).await
    }
    async fn errors(&self) -> Value {
        match self.m.path("stateDir") {
            Some(dir) => Value::Array(xenonet_os::log::read_logs(std::path::Path::new(&xenonet_os::log::log_dir(&dir)), now_ms() - DAY_MS, "error", None, None, 500)),
            None => Value::Null,
        }
    }
    async fn drift(&self) -> Value {
        // The service's own log of it, or the file the last one kept.
        let (file, looked, records) = match &self.m.service {
            Some(p) => p.drift.locked().view(),
            None => match self.m.path("cacheDir") {
                Some(dir) => kept_drift(&dir),
                None => return Value::Null,
            },
        };
        json!({ "file": file, "lookedAt": looked.map_or(Value::Null, xenonet_text::json::number), "records": records })
    }
    // How the service started at login stands (the supervisor's review): it
    // asks launchctl, systemctl or schtasks, so off the runtime's threads.
    async fn login(&self) -> Option<Value> {
        Some(self.on(async { tokio::task::spawn_blocking(xenonet_components::supervisor::review_here).await.unwrap_or(Value::Null) }, Value::Null).await)
    }
    // The network's gateway, for the firewall's check: whether it's this
    // machine, and its address.
    async fn network(&self) -> Option<Value> {
        self.m.service.as_ref().map(|p| p.net.as_ref().map_or(Value::Null, |n| n.standing()))
    }
    async fn restart_exe(&self) -> Option<Value> {
        Some(restart_exe())
    }
    async fn realpath(&self, path: &str) -> Option<Value> {
        Some(xenonet_os::fs::realpath_native(path).map_or(Value::Null, Value::String))
    }
    async fn verify(&self) -> Option<Value> {
        self.m.service.as_ref().map(|p| p.cores.verify.state())
    }
    async fn actors_expired(&self) -> Result<Option<Value>, Failure> {
        let Some(p) = self.actors() else { return Ok(None) };
        p.cores.engine_store.expired_actor_tokens().map(Some).map_err(failure)
    }
    async fn actors_observers(&self) -> Option<Value> {
        self.actors().and_then(|p| p.cores.actors.as_ref()).map(|a| a.observers_status())
    }
    async fn actors_token_files(&self, fresh: bool) -> Result<Option<Value>, Failure> {
        let Some(actors) = self.actors().and_then(|p| p.cores.actors.clone()) else { return Ok(None) };
        self.on(async move { actors.token_files(fresh).await.map(Some).map_err(failure) }, Ok(None)).await
    }
    async fn actors_gateway(&self) -> Result<Option<Value>, Failure> {
        let Some(g) = self.actors().and_then(|p| p.gateway.get().cloned()) else { return Ok(None) };
        self.on(async move { g.status().await.map(Some).map_err(failure) }, Ok(None)).await
    }
    async fn actors_wakes(&self) -> Result<Option<Value>, Failure> {
        let Some(w) = self.actors().and_then(|p| p.cores.wakes.clone()) else { return Ok(None) };
        w.list().map(Some).map_err(failure)
    }
}

/// The runtime check, for a binary that needs no Node: it is the runtime.
fn runtime_check(version: &str) -> Value {
    json!({ "status": "ok", "detail": format!("the xenonet binary {version}, which needs no Node") })
}

/// One check's verdict, asking this machine.
async fn one(id: String, facts: Value, m: Arc<Machine>) -> Value {
    if id == "system.runtime" {
        return runtime_check(&m.version);
    }
    let f = checks::Facts { data: facts };
    let rt = tokio::runtime::Handle::current();
    let ran = fx::local(move || async move {
        let here = Here { m, rt };
        checks::run(&here, id, f).await
    })
    .await;
    match ran {
        Some(Ok(v)) => v,
        Some(Err(e)) => json!({ "status": "warn", "detail": format!("the check failed: {}", e.message) }),
        None => json!({ "status": "warn", "detail": "the check failed: it stopped before it was done" }),
    }
}

// Promise.all: each started at once, the answers in order.
async fn join_all<F: std::future::Future<Output = Value> + Send + 'static>(futures: Vec<F>) -> Vec<Value> {
    let handles: Vec<_> = futures.into_iter().map(tokio::spawn).collect();
    let mut out = Vec::new();
    for h in handles {
        out.push(h.await.unwrap_or_else(|e| json!({ "status": "warn", "detail": format!("the check failed: {e}") })));
    }
    out
}
