//! The tunnel that puts XenoNet's actor gateway on the internet
//! (server/gateway-tunnel.js), of the kind its owner picks in XenoNet's
//! window: XenoNet assumes none of them is there, finds the ones that are,
//! and keeps the one picked running across restarts, sleep and reboots.
//!
//!   tailscale         Tailscale Funnel: `tailscale funnel --bg` with the
//!                     command that matches the Tailscale running, which
//!                     keeps it across restarts. It publishes the
//!                     gateway's /mcp alone.
//!   cloudflare        a named Cloudflare Tunnel, run as XenoNet's child.
//!   cloudflare-quick  a Cloudflare quick tunnel: a new address each start.
//!   ngrok             ngrok, signed in, on the owner's domain if named.
//!   own               anything the owner runs: XenoNet only checks it.
//!
//! Each kind is a `Kind`: what it's called and asks for, the `Tool` it
//! needs, and how it runs (`Run`), with a file per vendor. What a tool's
//! commands and output look like is that file's alone; the rest of XenoNet
//! goes by a kind's fields, never by its id.
//!
//! XenoNet never holds a tunnel's secrets: each tool reads its own sign-in.
//! A child tunnel stops with XenoNet and starts again with it; one left
//! behind by a XenoNet that didn't stop cleanly is stopped first (its pid
//! is kept in the state folder).

mod cloudflare;
mod host;
mod ngrok;
mod tailscale;

pub use host::{RunOut, Spawned, SystemHost, TunnelHost};
pub use tailscale::{funnel_args, funnel_of, tailscale_self, FUNNEL_PATH};

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_os::paths::tilde;
use xenonet_os::sync::Locked;
use xenonet_text::json;

/// A program a tunnel needs on this computer.
pub struct Tool {
    pub name: &'static str,
    /// What it's asked its version with.
    version: &'static str,
    /// Where it may be besides PATH, by platform: a service started at
    /// login has a short PATH, and Homebrew's and the apps' folders aren't
    /// on it.
    places: fn(&str) -> &'static [&'static str],
}

/// What a child's command line is made of.
pub struct ChildAsk<'a> {
    pub port: u16,
    pub name: Option<&'a str>,
    pub host: Option<&'a str>,
    /// The settings file XenoNet wrote for it, if it takes one.
    pub settings: Option<&'a str>,
}

/// A tool that forwards the gateway's port for as long as it runs.
pub struct Child {
    args: fn(&ChildAsk<'_>) -> Vec<String>,
    /// What a line it wrote says; never asked of an empty one.
    read: fn(&str) -> Line,
    /// What its settings file holds, for a tool whose owner's own settings
    /// would change what the tunnel serves.
    settings: Option<&'static str>,
}

/// How a kind runs.
pub enum Run {
    /// As XenoNet's child, the gateway's whole port on the internet.
    Child(Child),
    /// Tailscale's own setting, which publishes the paths it's given.
    Funnel,
    /// The owner's to run.
    Owners,
}

pub struct Kind {
    pub id: &'static str,
    pub label: &'static str,
    pub through: &'static str,
    pub short: &'static str,
    pub tool: Option<&'static Tool>,
    pub stable: bool,
    /// What it asks for: name and host, each "required" or "optional".
    pub asks_name: Option<&'static str>,
    pub asks_host: Option<&'static str>,
    pub needs: &'static str,
    pub note: Option<&'static str>,
    pub docs: Option<&'static str>,
    /// The header its edge sets to the caller's address itself, whatever
    /// the caller wrote in it. Without one the gateway goes by the last
    /// X-Forwarded-For.
    pub caller: Option<&'static str>,
    pub run: Run,
}

impl Kind {
    /// What it puts on the internet: the gateway's whole "port", only the
    /// "paths" the view lists, or null for the owner's own, which XenoNet
    /// can't tell.
    fn exposes(&self) -> Option<&'static str> {
        match self.run {
            Run::Child(_) => Some("port"),
            Run::Funnel => Some("paths"),
            Run::Owners => None,
        }
    }

    /// Whether it takes a while to be reachable once started.
    pub fn starts_slowly(&self) -> bool {
        matches!(self.run, Run::Child(_))
    }
}

const OWN: Kind = Kind {
    id: "own",
    label: "Your own",
    through: "a tunnel of your own",
    short: "A proxy or tunnel you already run",
    tool: None,
    stable: true,
    asks_name: None,
    asks_host: Some("required"),
    needs: "Forward https://<address>/mcp to the gateway's port on this computer, keeping the Host header.",
    note: Some("XenoNet checks it, but doesn't run it."),
    docs: None,
    caller: None,
    run: Run::Owners,
};

pub static KINDS: [Kind; 5] = [tailscale::KIND, cloudflare::NAMED, cloudflare::QUICK, ngrok::KIND, OWN];

pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

pub fn kind_ids() -> Vec<&'static str> {
    KINDS.iter().map(|k| k.id).collect()
}

/// A Cloudflare tunnel's name or id: `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$`
pub fn tunnel_name(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

const TOOL_MS: f64 = 60e3;
// A child that exits by itself: wait, then start it again, longer each
// time; past as many exits in ten minutes as there are waits, it stays
// failed until the next check or a Repair.
const BACKOFF_MS: [f64; 3] = [5e3, 20e3, 60e3];
const WINDOW_MS: f64 = 10.0 * 60e3;
const LINES: usize = 20;

/// Every copy of a tool on this computer: on PATH, then the usual places.
pub fn find_tools(tool: &Tool, path_var: &str, pathext: Option<&str>, platform: &str, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let on = xenonet_os::paths::on_path(tool.name, path_var, pathext, platform == "win32", &mut |f| exists(f));
    for f in on.into_iter().chain((tool.places)(platform).iter().map(ToString::to_string)) {
        if exists(&f) && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// The first x.y.z in a tool's words.
pub fn version_in(text: &str) -> Option<String> {
    let b = text.as_bytes();
    for start in 0..b.len() {
        if !b[start].is_ascii_digit() || (start > 0 && b[start - 1].is_ascii_digit()) {
            continue;
        }
        let mut i = start;
        let mut parts = 0;
        loop {
            let s = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == s {
                break;
            }
            parts += 1;
            if parts == 3 {
                return Some(text[start..i].to_string());
            }
            if i < b.len() && b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
                i += 1;
            } else {
                break;
            }
        }
    }
    None
}

/// What XenoNet learns from a line a tunnel tool wrote.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub msg: String,
    pub host: Option<String>,
    pub ready: bool,
    pub error: bool,
}

/// What a line of a child's output says; none for an empty line.
pub fn read_line(child: &Child, raw: &str) -> Option<Line> {
    let line = xenonet_text::text::trim(raw);
    (!line.is_empty()).then(|| (child.read)(line))
}

/// The command line XenoNet runs for a kind it keeps as its child.
pub fn child_args(kind: &Kind, ask: &ChildAsk<'_>) -> Option<Vec<String>> {
    match &kind.run {
        Run::Child(c) => Some((c.args)(ask)),
        _ => None,
    }
}

// ---------- the tunnel ----------

#[derive(Clone)]
struct Want {
    kind: &'static Kind,
    name: Option<String>,
    host: Option<String>,
    // Which pick this is, as the JS compares its objects.
    id: u64,
}

#[derive(Clone)]
struct Found {
    path: String,
    version: Option<String>,
}

struct ChildHandle {
    gen: u64,
    pid: Option<u32>,
    kill: Box<dyn Fn() + Send + Sync>,
}

struct Inner {
    want: Option<Want>,
    state: (String, Option<String>, f64),
    child: Option<ChildHandle>,
    exits: Vec<f64>,
    lines: Vec<Value>,
    timer: Option<tokio::task::JoinHandle<()>>,
    stopping: bool,
    failed_at: f64,
    tailscale_bin: Option<(f64, Found)>,
    tools: HashMap<&'static str, (f64, Vec<Found>)>,
    next: u64,
    /// The paths Funnel put on the internet when last read.
    public: Option<Value>,
}

/// What a tunnel tells: the address it got, that it's up, that how it
/// stands changed, and a line for the log.
#[derive(Clone)]
pub struct TunnelHooks {
    pub on_host: Arc<dyn Fn(&str) + Send + Sync>,
    pub on_ready: Arc<dyn Fn() + Send + Sync>,
    pub on_change: Arc<dyn Fn() + Send + Sync>,
    pub log: Arc<dyn Fn(&str, &str) + Send + Sync>,
}

impl Default for TunnelHooks {
    fn default() -> Self {
        TunnelHooks { on_host: Arc::new(|_| {}), on_ready: Arc::new(|| {}), on_change: Arc::new(|| {}), log: Arc::new(|_, _| {}) }
    }
}

#[derive(Clone)]
pub struct Tunnel {
    port: u16,
    pid_file: Option<PathBuf>,
    home: String,
    host: Arc<dyn TunnelHost>,
    hooks: TunnelHooks,
    inner: Arc<Mutex<Inner>>,
}

impl Tunnel {
    pub fn new(port: u16, dir: Option<&str>, home: &str, host: Arc<dyn TunnelHost>, hooks: TunnelHooks) -> Tunnel {
        let now = host.now();
        Tunnel {
            port,
            pid_file: dir.map(|d| PathBuf::from(d).join("gateway-tunnel.pid")),
            home: home.to_string(),
            host,
            hooks,
            inner: Arc::new(Mutex::new(Inner {
                want: None,
                state: ("off".into(), None, now),
                child: None,
                exits: Vec::new(),
                lines: Vec::new(),
                timer: None,
                stopping: false,
                failed_at: 0.0,
                tailscale_bin: None,
                tools: HashMap::new(),
                next: 0,
                public: None,
            })),
        }
    }

    fn set_state(&self, s: &str, why: Option<String>) {
        let changed = {
            let mut i = self.inner.locked();
            if i.state.0 == s && i.state.1 == why {
                false
            } else {
                i.state = (s.to_string(), why, self.host.now());
                true
            }
        };
        if changed {
            (self.hooks.on_change)();
        }
    }

    // The copies of a tool here, each with its version, for a minute.
    async fn tool(&self, tool: &'static Tool) -> Vec<Found> {
        let t = self.host.now();
        if let Some((at, found)) = self.inner.locked().tools.get(tool.name) {
            if t - at < TOOL_MS {
                return found.clone();
            }
        }
        let mut found = Vec::new();
        let pathext = std::env::var("PATHEXT").ok();
        for file in find_tools(tool, &self.host.path_var(), pathext.as_deref(), self.host.platform(), &|f| self.host.exists(f)) {
            let out = self.host.run(&file, &[tool.version.to_string()], Duration::from_secs(5)).await;
            let words = if out.stdout.is_empty() { out.stderr } else { out.stdout };
            found.push(Found { path: file, version: version_in(&words) });
        }
        self.inner.locked().tools.insert(tool.name, (self.host.now(), found.clone()));
        found
    }

    // ---------- a child XenoNet runs ----------

    // A tunnel left running by a XenoNet that didn't stop cleanly, stopped
    // if it's still that tool.
    async fn reap(&self, tool: &str) {
        let Some(file) = &self.pid_file else { return };
        if self.host.platform() == "win32" {
            return;
        }
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let _ = std::fs::remove_file(file);
        let Ok(pid) = text.trim().parse::<u32>() else { return };
        if pid <= 1 {
            return;
        }
        let out = self.host.run("ps", &["-o".into(), "comm=".into(), "-p".into(), pid.to_string()], Duration::from_secs(3)).await;
        let comm = xenonet_os::paths::base_name(out.stdout.trim()).to_lowercase();
        if !out.ok || !comm.starts_with(tool) {
            return;
        }
        self.host.kill_pid(pid);
        (self.hooks.log)("gateway.tunnel", &format!("stopped a {tool} left running (pid {pid})"));
    }

    // Writes a child's settings file beside its pid. Without a folder (the
    // demo) it's an error, never a tool run on its owner's settings.
    fn settings_file(&self, text: &str) -> Result<String, String> {
        let Some(file) = self.pid_file.as_ref().map(|f| f.with_extension("yml")) else { return Err("this XenoNet keeps no files (the demo)".into()) };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&file, text)
        };
        write().map_err(|e| e.to_string())?;
        Ok(file.to_string_lossy().into_owned())
    }

    fn child_up(&self, w: Want) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let (Run::Child(child), Some(tool)) = (&w.kind.run, w.kind.tool) else { return };
            let found = self.tool(tool).await;
            let tool = tool.name;
            if found.is_empty() {
                return self.set_state("failed", Some(format!("XenoNet can't find {tool} on this computer: install it, then Repair")));
            }
            self.reap(tool).await;
            {
                let mut i = self.inner.locked();
                if i.want.as_ref().map(|x| x.id) != Some(w.id) {
                    return;
                }
                i.stopping = false;
                i.lines.clear();
            }
            self.set_state("starting", Some(format!("{tool} is starting")));
            let settings = match child.settings.map(|text| self.settings_file(text)).transpose() {
                Ok(file) => file,
                Err(e) => return self.set_state("failed", Some(format!("XenoNet couldn't write {tool}'s settings file: {e}"))),
            };
            let args = (child.args)(&ChildAsk { port: self.port, name: w.name.as_deref(), host: w.host.as_deref(), settings: settings.as_deref() });
            let spawned = match self.host.spawn(&found[0].path, &args) {
                Ok(s) => s,
                Err(e) => return self.exited(None, format!("it couldn't start: {e}")),
            };
            let gen = {
                let mut i = self.inner.locked();
                i.next += 1;
                let gen = i.next;
                i.child = Some(ChildHandle { gen, pid: spawned.pid, kill: spawned.kill });
                gen
            };
            if let (Some(file), Some(pid)) = (&self.pid_file, spawned.pid) {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, pid.to_string());
            }
            let me = self.clone();
            let mut lines = spawned.lines;
            let exit = spawned.exit;
            tokio::spawn(async move {
                let mine = |me: &Tunnel| me.inner.locked().child.as_ref().map(|c| c.gen) == Some(gen);
                let mut exit = exit;
                loop {
                    tokio::select! {
                        biased;
                        line = lines.recv() => match line {
                            Some(raw) => {
                                let Some(got) = read_line(child, &raw) else { continue };
                                {
                                    let mut i = me.inner.locked();
                                    let msg = xenonet_text::utf16::whole_head(&tilde(&got.msg, &me.home), 300).to_string();
                                    i.lines.push(json!({ "at": json::number(me.host.now()), "error": got.error, "msg": msg }));
                                    let n = i.lines.len();
                                    if n > LINES {
                                        i.lines.drain(0..n - LINES);
                                    }
                                }
                                if let Some(h) = got.host.as_deref().filter(|_| mine(&me)) {
                                    (me.hooks.on_host)(h);
                                }
                                if got.ready && mine(&me) {
                                    me.set_state("up", None);
                                    (me.hooks.on_ready)();
                                }
                            }
                            None => {
                                let why = (&mut exit).await.unwrap_or_else(|_| "it exited".into());
                                me.exited(Some(gen), why);
                                return;
                            }
                        },
                        why = &mut exit => {
                            // What it wrote before it went, then why.
                            while let Ok(raw) = lines.try_recv() {
                                if let Some(got) = read_line(child, &raw) {
                                    let mut i = me.inner.locked();
                                    i.lines.push(json!({ "at": json::number(me.host.now()), "error": got.error, "msg": xenonet_text::utf16::whole_head(&tilde(&got.msg, &me.home), 300) }));
                                }
                            }
                            me.exited(Some(gen), why.unwrap_or_else(|_| "it exited".into()));
                            return;
                        }
                    }
                }
            });
        })
    }

    fn exited(&self, gen: Option<u64>, why: String) {
        let w = {
            let mut i = self.inner.locked();
            if gen.is_some() && i.child.as_ref().map(|c| c.gen) != gen {
                return;
            }
            i.child = None;
            if let Some(f) = &self.pid_file {
                let _ = std::fs::remove_file(f);
            }
            match i.want.clone() {
                Some(w) if !i.stopping => w,
                _ => {
                    drop(i);
                    return self.set_state("off", None);
                }
            }
        };
        let t = self.host.now();
        let (count, said) = {
            let mut i = self.inner.locked();
            i.exits.retain(|at| t - at < WINDOW_MS);
            i.exits.push(t);
            let last = i.lines.iter().rev().find(|l| l["error"] == json!(true)).and_then(|l| l["msg"].as_str()).map(str::to_string);
            (i.exits.len(), last.map_or(why.clone(), |l| format!("{why}: {l}")))
        };
        (self.hooks.log)("gateway.tunnel", &said);
        if count > BACKOFF_MS.len() {
            self.inner.locked().failed_at = t;
            return self.set_state("failed", Some(said));
        }
        let wait = BACKOFF_MS[count - 1];
        self.set_state("failed", Some(format!("{said}; trying again in {} s", (wait / 1000.0).round())));
        let me = self.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
            let again = {
                let mut i = me.inner.locked();
                i.timer = None;
                i.want.as_ref().map(|x| x.id) == Some(w.id) && i.child.is_none()
            };
            if again {
                me.child_up(w).await;
            }
        });
        self.inner.locked().timer = Some(handle);
    }

    fn child_down(&self) {
        let mut i = self.inner.locked();
        i.stopping = true;
        if let Some(t) = i.timer.take() {
            t.abort();
        }
        i.exits.clear();
        let c = i.child.take();
        if let Some(f) = &self.pid_file {
            let _ = std::fs::remove_file(f);
        }
        drop(i);
        if let Some(c) = c {
            (c.kill)();
        }
    }

    pub async fn down(&self) {
        let was = self.inner.locked().want.take();
        self.child_down();
        if was.is_some_and(|w| matches!(w.kind.run, Run::Funnel)) {
            self.funnel_down().await;
        }
        self.set_state("off", None);
    }

    /// Brings the tunnel picked up, stopping another kind first. `take_over`
    /// (Repair) lets Tailscale Funnel replace what it forwards to.
    pub async fn up(&self, kind_id: &str, name: Option<&str>, host: Option<&str>, take_over: bool) -> Result<Value, String> {
        let Some(kind) = kind(kind_id) else { return Err(format!("no such tunnel: {kind_id}")) };
        let (same, had) = {
            let i = self.inner.locked();
            let same = i.want.as_ref().is_some_and(|w| w.kind.id == kind_id && w.name.as_deref() == name && w.host.as_deref() == host);
            (same, i.want.is_some())
        };
        if had && !same {
            self.down().await;
        }
        {
            let i = self.inner.locked();
            if same && (i.child.is_some() || i.state.0 == "up") && !take_over {
                drop(i);
                return Ok(self.view());
            }
        }
        let w = {
            let mut i = self.inner.locked();
            // The lock was let go since `same` was read, so a down() in
            // between may have taken the want: then it's picked anew.
            let w = match i.want.clone() {
                Some(w) if same => w,
                _ => {
                    i.next += 1;
                    Want { kind, name: name.map(str::to_string), host: host.map(str::to_string), id: i.next }
                }
            };
            i.want = Some(w.clone());
            i.exits.clear();
            w
        };
        match kind.run {
            Run::Owners => self.set_state("yours", None),
            Run::Funnel => self.funnel_up(take_over).await,
            Run::Child(_) if self.inner.locked().child.is_none() => self.child_up(w).await,
            Run::Child(_) => {}
        }
        Ok(self.view())
    }

    /// From the clock and after a failed check: Funnel set up again if it
    /// went, and a child that gave up started again after ten minutes.
    pub async fn ensure(&self) {
        let (w, idle, failed_at) = {
            let i = self.inner.locked();
            (i.want.clone(), i.child.is_none() && i.timer.is_none(), i.failed_at)
        };
        let Some(w) = w else { return };
        if matches!(w.kind.run, Run::Funnel) {
            return self.funnel_up(false).await;
        }
        if matches!(w.kind.run, Run::Child(_)) && idle && self.host.now() - failed_at >= WINDOW_MS {
            self.inner.locked().exits.clear();
            self.child_up(w).await;
        }
    }

    /// On XenoNet's way out: its child stops; Funnel stays set up, so the
    /// gateway is back as soon as XenoNet is.
    pub fn stop(&self) {
        self.inner.locked().want = None;
        self.child_down();
        self.set_state("off", None);
    }

    pub fn view(&self) -> Value {
        let i = self.inner.locked();
        let k = i.want.as_ref().map(|w| w.kind);
        let log: Vec<Value> = i.lines.iter().rev().take(6).rev().cloned().collect();
        json!({
            "kind": k.map(|k| k.id),
            "label": k.map(|k| k.label),
            "through": k.map(|k| k.through),
            "state": i.state.0,
            "why": i.state.1,
            "since": json::number(i.state.2),
            "pid": i.child.as_ref().and_then(|c| c.pid),
            "log": log,
            // What's on the internet: the gateway's whole "port", or only
            // the "paths" in `public`, as Funnel's were last read.
            "exposes": k.and_then(Kind::exposes),
            "public": if k.is_some_and(|k| matches!(k.run, Run::Funnel)) { i.public.clone().unwrap_or(Value::Null) } else { Value::Null },
        })
    }

    /// Each kind, and whether its tool is on this computer.
    pub async fn kinds(&self) -> Value {
        let mut out = Vec::new();
        for k in &KINDS {
            let found = match k.tool {
                Some(t) => self.tool(t).await,
                None => Vec::new(),
            };
            // Tailscale's: the command that matches the Tailscale running.
            let fresh = self.inner.locked().tailscale_bin.as_ref().is_some_and(|(at, _)| self.host.now() - at < TOOL_MS);
            let funnel = matches!(k.run, Run::Funnel);
            if funnel && found.len() > 1 && !fresh {
                self.matching().await;
            }
            let bin = self.inner.locked().tailscale_bin.as_ref().map(|(_, b)| b.path.clone());
            let used = (if funnel { bin.and_then(|b| found.iter().find(|t| t.path == b).cloned()) } else { None }).or_else(|| found.first().cloned());
            let asks = {
                let mut a = serde_json::Map::new();
                if let Some(n) = k.asks_name {
                    a.insert("name".into(), json!(n));
                }
                if let Some(h) = k.asks_host {
                    a.insert("host".into(), json!(h));
                }
                Value::Object(a)
            };
            out.push(json!({
                "kind": k.id, "label": k.label, "through": k.through, "short": k.short, "tool": k.tool.map(|t| t.name),
                "found": k.tool.is_none() || !found.is_empty(),
                "path": used.as_ref().map(|u| tilde(&u.path, &self.home)),
                "version": used.as_ref().and_then(|u| u.version.clone()),
                "stable": k.stable, "asks": asks, "needs": k.needs, "note": k.note, "docs": k.docs,
            }));
        }
        Value::Array(out)
    }
}
