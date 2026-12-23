//! The doctor inside the service (the Doctor core, over `machine`'s run)
//! and the diagnostics bundle (the Diagnostics core, over `diagnostics`).
//!
//! The checks read this machine, and XenoNet's own state through the other
//! cores (the map's health and live state, the store's load report, the
//! drift log, the process check, actors, the gateway, wakes). A run
//! happens a minute after the service starts, then every half hour, and when asked; new problems and
//! each result go out as the doctor's events. The demo checks only itself,
//! never your machine.

use crate::machine::{launcher, Asks, Machine, NetworkRow, DAY_MS};
use crate::run;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use xenonet_api::cores::{CoreError, Cores, Diagnostics, Doctor, R};
use xenonet_api::wire::{Emitter, GatewayStatus, Slot};
use xenonet_api::From;
use xenonet_os::fx;
use xenonet_os::sync::Locked;
use xenonet_schema::drift::DriftLog;
use xenonet_text::time::now_ms;

const EVERY_MS: u64 = 30 * 60 * 1000;
const FIRST_AFTER_MS: u64 = 60 * 1000;

/// The checks the demo runs: itself, never your machine.
pub const DEMO_ONLY: [&str; 12] = [
    "xenonet.server",
    "xenonet.sources",
    "xenonet.blocks",
    "contracts.drift",
    "claude.transcripts",
    "codex.sessions",
    "grok.sessions",
    "system.projects",
    "system.runtime",
    "cells.adytum",
    "cells.prepared",
    "cells.eidolon",
];

/// The service's settings the doctor reads.
#[derive(Clone, Debug)]
pub struct Settings {
    pub demo: bool,
    pub port: u16,
    /// The app's name, which the desktop app passes on.
    pub name: String,
    /// installed, demo, dev, or the instance XenoNet Dev names.
    pub instance: Option<String>,
    /// XENONET_LAUNCHER_EXEC: installed XenoNet's launcher started it.
    pub launcher_exec: Option<String>,
    pub home: String,
    pub state_dir: String,
    /// Where XenoNet's files are.
    pub root: std::path::PathBuf,
}

/// What the doctor reads XenoNet's own state through.
pub struct Parts {
    pub cores: Cores,
    pub config: Settings,
    /// config.js's settings, for `paths`.
    pub paths: Value,
    pub version: String,
    pub drift: Arc<Mutex<DriftLog>>,
    pub emitter: Emitter,
    /// The actor gateway, once the service has made it.
    pub gateway: Slot<Arc<dyn GatewayStatus>>,
    pub asks: Asks,
    /// Where the network and the person are kept, while the store is open.
    pub net: Option<Arc<dyn xenonet_net::persist::Persist>>,
}

impl Parts {
    // The network as this machine keeps it, with its folder's key; None
    // with no store, where there's no network either.
    pub(crate) fn network(&self) -> Option<xenonet_net::files::Dir> {
        let kept = self.net.clone()?;
        Some(xenonet_net::files::Dir::new(std::path::Path::new(&self.config.state_dir).join("network"), kept))
    }
}

/// What the checks read of the service as data (factsOf): of the live
/// state only the apps' plan readings (the registry's `limits`), and of
/// the health its sources and parts.
async fn facts(parts: &Parts, by_hand: bool) -> Value {
    let c = &parts.cores;
    let health = match (c.state.sources(), c.state.blocks()) {
        (Ok(sources), Ok(blocks)) => json!({ "sources": sources, "blocks": blocks }),
        _ => Value::Null,
    };
    let live = c.state.live_snapshot().ok().map_or(Value::Null, |l| {
        let limits: Map<String, Value> = xenonet_adapter::apps::apps()
            .iter()
            .filter_map(|a| a.limits.as_deref())
            .map(|k| (k.to_string(), l.get("limits").and_then(|x| x.get(k)).cloned().unwrap_or(Value::Null)))
            .collect();
        json!({ "limits": limits })
    });
    let connect = if parts.config.demo { Value::Null } else { c.connect.preview().await.unwrap_or(Value::Null) };
    json!({
        "self": { "port": parts.config.port, "name": parts.config.name, "exe": xenonet_os::fs::running_exe() },
        "health": health,
        "live": live,
        "connect": connect,
        "byHand": by_hand,
        "demo": parts.config.demo,
        "actors": if c.actors.is_some() { "on" } else { "off" },
    })
}

/// runDoctor(ctx, { only }): every check (or those `only` keeps), on this
/// machine and this service.
pub async fn run_doctor(parts: Arc<Parts>, only: Option<&[String]>, by_hand: bool) -> Value {
    let mut network = Vec::new();
    if let Some(d) = parts.network() {
        // The network across machines, as this machine keeps it, when it's
        // in one: each verdict is ready. How this machine asks the person
        // and keeps their root key, once an identity was set up here.
        let ready = xenonet_net::doctor::checks(&d, now_ms()).into_iter().chain(xenonet_net::doctor::identity_checks(&d));
        network.extend(ready.map(|(id, title, verdict)| NetworkRow::ready(id, title, verdict)));
        // Each relay this machine has, asked as its endpoint would reach it.
        network.extend(xenonet_net::doctor::relays(&d).into_iter().map(|p| NetworkRow { id: p.id(), title: p.title(), verdict: Box::pin(p.check()) }));
    }
    let m = Arc::new(Machine { paths: parts.paths.clone(), home: parts.config.home.clone(), version: parts.version.clone(), asks: parts.asks, service: Some(parts.clone()) });
    let facts = m.facts(&facts(&parts, by_hand).await);
    m.run(facts, network, only).await
}

// ---------- the service ----------

struct Running {
    id: u64,
    epoch: u64,
    by_hand: bool,
    done: watch::Receiver<Option<Value>>,
}

#[derive(Default)]
struct St {
    last: Option<Value>,
    running: Option<Running>,
    epoch: u64,
    next: u64,
}

pub struct DoctorService {
    parts: Arc<Parts>,
    only: Option<Vec<String>>,
    file: Option<String>,
    before: Value,
    st: Arc<Mutex<St>>,
    timer: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

async fn finished(mut rx: watch::Receiver<Option<Value>>) -> Value {
    loop {
        if let Some(v) = rx.borrow().clone() {
            return v;
        }
        if rx.changed().await.is_err() {
            return rx.borrow().clone().unwrap_or(Value::Null);
        }
    }
}

impl DoctorService {
    pub fn new(parts: Arc<Parts>) -> Arc<Self> {
        let demo = parts.config.demo;
        let file = (!demo).then(|| std::path::Path::new(&parts.config.state_dir).join("doctor.json").to_string_lossy().into_owned());
        let before = run::read_run(file.as_deref()).unwrap_or(Value::Null);
        Arc::new(DoctorService {
            only: demo.then(|| DEMO_ONLY.iter().map(ToString::to_string).collect()),
            file,
            before,
            parts,
            st: Arc::new(Mutex::new(St::default())),
            timer: Mutex::new(None),
        })
    }

    /// One run at a time; a request during a run gets that run's result,
    /// unless a result was reported or a fresh run asked for meanwhile, or
    /// a run you asked for comes during a scheduled one.
    pub async fn run(self: &Arc<Self>, fresh: bool, by_hand: bool) -> Value {
        // The run this request gets: one under way, or a new one.
        let joined = {
            let mut s = self.st.locked();
            if fresh {
                s.epoch += 1;
            }
            match &s.running {
                Some(r) if r.epoch == s.epoch && (r.by_hand || !by_hand) => Err(r.done.clone()),
                _ => {
                    let previous = s.running.as_ref().map(|r| r.done.clone());
                    s.next += 1;
                    let (id, epoch) = (s.next, s.epoch);
                    let (tx, rx) = watch::channel(None);
                    s.running = Some(Running { id, epoch, by_hand, done: rx });
                    Ok((tx, previous, id, epoch))
                }
            }
        };
        let (tx, previous, id, epoch) = match joined {
            Ok(new) => new,
            Err(under_way) => return finished(under_way).await,
        };
        let me = self.clone();
        let done = tx;
        let waiting = done.subscribe();
        tokio::spawn(async move {
            if let Some(p) = previous {
                finished(p).await;
            }
            let result = run_doctor(me.parts.clone(), me.only.as_deref(), by_hand).await;
            let found = {
                let mut s = me.st.locked();
                let found = if epoch == s.epoch {
                    let prev = s.last.clone().unwrap_or_else(|| me.before.clone());
                    let found = run::new_problems(&prev, &result);
                    s.last = Some(result.clone());
                    Some(found)
                } else {
                    None
                };
                if s.running.as_ref().is_some_and(|r| r.id == id) {
                    s.running = None;
                }
                found
            };
            if let Some(found) = found {
                run::write_run(me.file.as_deref(), &result);
                me.parts.emitter.emit(From::Doctor, "result", result.clone());
                if !found.is_empty() {
                    me.parts.emitter.emit(From::Doctor, "problems", Value::Array(found));
                }
            }
            let _ = done.send(Some(result));
        });
        finished(waiting).await
    }

    /// The checks `only` keeps, of those this XenoNet runs, on their own:
    /// never joined to a full run, nor kept as one.
    pub async fn run_only(&self, only: &[String], by_hand: bool) -> Value {
        // The demo's own checks are whole ids, so what's asked for keeps some of them.
        let kept: Vec<String> = match &self.only {
            Some(own) => own.iter().filter(|id| run::kept(id, only)).cloned().collect(),
            None => only.to_vec(),
        };
        run_doctor(self.parts.clone(), Some(&kept), by_hand).await
    }
}

/// The Doctor trait, for the routes.
pub struct DoctorCore(pub Arc<DoctorService>);

#[async_trait]
impl Doctor for DoctorCore {
    fn last(&self) -> Option<Value> {
        self.0.st.locked().last.clone()
    }

    async fn check(&self, fresh: bool, by_hand: bool) -> R<Value> {
        Ok(self.0.run(fresh, by_hand).await)
    }

    async fn check_only(&self, only: Vec<String>, by_hand: bool) -> R<Value> {
        Ok(self.0.run_only(&only, by_hand).await)
    }

    fn report(&self, result: Value) -> R<()> {
        {
            let mut s = self.0.st.locked();
            s.epoch += 1;
            s.last = Some(result.clone());
        }
        self.0.parts.emitter.emit(From::Doctor, "result", result);
        Ok(())
    }

    fn summarize(&self, results: &Value) -> R<Value> {
        Ok(run::summarize(results.as_array().map_or(&[][..], Vec::as_slice)))
    }

    fn start(&self) {
        let me = self.0.clone();
        let t = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(FIRST_AFTER_MS)).await;
            loop {
                let m = me.clone();
                tokio::spawn(async move {
                    m.run(false, false).await;
                });
                tokio::time::sleep(Duration::from_millis(EVERY_MS)).await;
            }
        });
        if let Some(old) = self.0.timer.locked().replace(t) {
            old.abort();
        }
    }

    fn stop(&self) {
        if let Some(t) = self.0.timer.locked().take() {
            t.abort();
        }
    }
}

/// What XenoNet can tell someone helping you, safe to share
/// (core/diagnostics.js): scrubbed as it's made, refused if anything
/// private is left; and the folder and command for asking an agent on this
/// computer about it.
pub struct Diagnose {
    pub parts: Arc<Parts>,
    pub doctor: Arc<DoctorService>,
}

/// os.release().
#[cfg_attr(unix, expect(unsafe_code, reason = "uname(3), which std doesn't wrap"))]
fn release() -> String {
    #[cfg(unix)]
    {
        // SAFETY: utsname is a plain C struct, for which all zeros is a
        // valid value.
        let mut u: libc::utsname = unsafe { std::mem::zeroed() };
        // SAFETY: uname only fills `u`, which is alive for the call.
        if unsafe { libc::uname(&raw mut u) } == 0 {
            // SAFETY: release is a NUL-terminated string uname wrote.
            return unsafe { std::ffi::CStr::from_ptr(u.release.as_ptr()) }.to_string_lossy().into_owned();
        }
    }
    String::new()
}

#[async_trait]
impl Diagnostics for Diagnose {
    async fn bundle(&self) -> R<Value> {
        let p = &self.parts;
        let c = &p.config;
        // Installed XenoNet's service is told of the launcher's binary, and,
        // started by an earlier XenoNet, of its node.
        let packaged = c.launcher_exec.is_some() || fx::env_set("XENONET_LAUNCHER_BIN").is_some();
        let xenonet = json!({ "version": p.version, "instance": c.instance, "packaged": packaged, "running": true });
        let doctor = self.doctor.st.locked().last.clone();
        let errors =
            if c.demo { Vec::new() } else { xenonet_os::log::read_logs(std::path::Path::new(&xenonet_os::log::log_dir(&c.state_dir)), now_ms() - DAY_MS, "warn", None, None, 500) };
        let connect = if c.demo { None } else { p.cores.connect.preview().await.ok() };
        let launcher = launcher().await.ok().filter(|l| !l.is_null());
        let env = fx::env_map();
        let arch = xenonet_os::system::os::arch();
        let rel = release();
        let g = crate::diagnostics::Gathered {
            xenonet: Some(&xenonet),
            doctor: doctor.as_ref(),
            errors: &errors,
            connect: connect.as_ref(),
            launcher: launcher.as_ref(),
            env: &env,
            home: &c.home,
            now: now_ms(),
            platform: xenonet_os::platform(),
            arch,
            release: &rel,
            // The binary is its own runtime.
            node: "none",
            electron: None,
        };
        crate::diagnostics::make_bundle(&g).map_err(CoreError::new)
    }

    fn markdown(&self, bundle: &Value) -> R<String> {
        Ok(crate::diagnostics::bundle_markdown(bundle))
    }

    fn write_look(&self, bundle: &Value) -> R<String> {
        let root = self.parts.config.root.to_string_lossy().into_owned();
        crate::diagnostics::write_look(&self.parts.config.state_dir, bundle, &[root], now_ms()).map_err(|e| CoreError::new(e.message))
    }

    fn ask_command(&self, app: &str, model: Option<&str>, dir: &str) -> R<Value> {
        let root = self.parts.config.root.to_string_lossy().into_owned();
        Ok(crate::diagnostics::ask_command(app, model, &json!(dir), &[root]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(demo: bool, state: &str) -> Arc<Parts> {
        // The service's settings for HOME=/home/nova, with the state folder given.
        let config = Settings {
            demo,
            port: if demo { 47841 } else { 47840 },
            name: if demo { "XenoNet (demo)" } else { "XenoNet" }.into(),
            instance: demo.then(|| "demo".into()),
            launcher_exec: None,
            home: "/home/nova".into(),
            state_dir: state.into(),
            root: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf(),
        };
        let paths = json!({ "stateDir": state, "cacheDir": format!("{state}/cache"), "projectsDir": state, "claudeProjectsDir": "/nowhere/claude", "codexHome": "/nowhere/codex", "homeDir": "/home/nova" });
        Arc::new(Parts {
            cores: Cores::pending(false, false),
            config,
            paths,
            version: "0.0.0".into(),
            drift: Arc::new(Mutex::new(DriftLog::default())),
            emitter: Emitter::new(),
            gateway: Slot::default(),
            asks: Asks { standing: |_| None, machine_key: |_| None, procs: || json!({ "supported": false }) },
            net: None,
        })
    }

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("xenonet-doctor-runtime-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    // test/doctor.test.js's demo case: the demo checks only itself, and the
    // checks that need the map say so while it isn't there.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_demo_checks_only_itself() {
        let d = DoctorService::new(parts(true, &tmp("demo")));
        let r = d.run(false, false).await;
        let ids: Vec<String> = r["results"].as_array().unwrap().iter().map(|x| x.get("id").map(xenonet_text::text::display).unwrap_or_default()).collect();
        assert!(ids.iter().all(|id| DEMO_ONLY.iter().any(|o| run::kept(id, &[o.to_string()]))), "{ids:?}");
        let server = r["results"].as_array().unwrap().iter().find(|x| x["id"] == "xenonet.server").unwrap();
        assert_eq!(server["status"], "ok");
        assert_eq!(r["results"].as_array().unwrap().iter().find(|x| x["id"] == "system.runtime").unwrap()["status"], "ok");
        assert_eq!(
            r["summary"]["ok"].as_u64().unwrap()
                + r["summary"]["skip"].as_u64().unwrap()
                + r["summary"]["info"].as_u64().unwrap()
                + r["summary"]["warn"].as_u64().unwrap()
                + r["summary"]["fail"].as_u64().unwrap(),
            ids.len() as u64
        );
        let core = DoctorCore(d.clone());
        assert_eq!(core.last().unwrap()["at"], r["at"]);
        // A run reported from elsewhere (the doctor simulation) is the last.
        core.report(json!({ "at": 1, "results": [], "summary": {} })).unwrap();
        assert_eq!(core.last().unwrap()["at"], 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_run_at_a_time_and_new_problems_once() {
        let state = tmp("real");
        let d = DoctorService::new(parts(false, &state));
        let (a, b) = tokio::join!(d.run(false, false), d.run(false, false));
        assert_eq!(a["at"], b["at"], "a request during a run gets that run");
        let c = d.run(true, false).await;
        assert_ne!(c["at"], a["at"], "a fresh one runs again");
        assert!(std::path::Path::new(&state).join("doctor.json").exists(), "the last run is kept");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_of_some_checks_runs_only_those_and_leaves_the_last_full_run_alone() {
        let ids = |r: &Value| -> Vec<String> { r["results"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).collect() };
        let state = tmp("some");
        let d = DoctorService::new(parts(false, &state));
        let some = d.run_only(&["service".into(), "system.runtime".into()], false).await;
        assert!(ids(&some).iter().all(|id| id.starts_with("service.") || id == "system.runtime") && ids(&some).len() > 1, "{:?}", ids(&some));
        let core = DoctorCore(d.clone());
        assert_eq!(core.last(), None, "it's no full run");
        assert!(!std::path::Path::new(&state).join("doctor.json").exists());
        let full = d.run(false, false).await;
        d.run_only(&["system.runtime".into()], false).await;
        assert_eq!(core.last(), Some(full));
        // The demo still checks only itself.
        let demo = DoctorService::new(parts(true, &tmp("some-demo")));
        assert_eq!(ids(&demo.run_only(&["system".into(), "service".into()], false).await), ["system.projects", "system.runtime"]);
    }

    // A store this build doesn't read makes the state check say to set the
    // machine up again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_store_to_set_up_again_fails_the_state_check() {
        let state = tmp("set-up-again");
        let mut p = Arc::into_inner(parts(false, &state)).unwrap();
        p.asks.standing = |dir| Some(format!("{dir}/engine.sqlite is from an earlier XenoNet"));
        let d = DoctorService::new(Arc::new(p));
        let r = d.run(false, false).await;
        let check = r["results"].as_array().unwrap().iter().find(|x| x["id"] == "xenonet.state").unwrap().clone();
        assert_eq!(check["status"], "fail");
        assert!(check["fix"].as_str().unwrap().starts_with("Set this machine up again"), "{check}");
    }

    // The machine signing key's row shows once the key is made, from the
    // identity folder, and a key that doesn't open fails it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_machine_key_has_its_row_once_made() {
        let state = tmp("machine-key");
        let row = |r: &Value| r["results"].as_array().unwrap().iter().find(|x| x["id"] == "network.signing").cloned();
        assert_eq!(row(&DoctorService::new(parts(false, &state)).run(false, false).await), None, "no key yet");
        let mut p = Arc::into_inner(parts(false, &state)).unwrap();
        p.asks.machine_key = |dir| dir.ends_with("identity").then(|| json!({ "status": "fail", "detail": "the TPM doesn't have it any more" }));
        let r = DoctorService::new(Arc::new(p)).run(false, false).await;
        let check = row(&r).unwrap();
        assert_eq!((check["status"].as_str(), check["group"].as_str()), (Some("fail"), Some("Network")), "{check}");
    }

    #[test]
    fn local_times() {
        let t = xenonet_os::clock::local_time(0.0);
        assert!(t.ends_with("AM") || t.ends_with("PM"), "{t}");
        assert_eq!(xenonet_os::clock::local_time(f64::NAN), "Invalid Date");
    }
}
