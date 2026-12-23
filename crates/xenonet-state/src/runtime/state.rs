//! The map's state: `MapState`, what the service knows,
//! refreshed. A refresh gathers each app's sessions, scans the projects
//! folder, reads the wiki, builds the map and links identities. Nothing
//! polls: the watcher (through the live tailer, which follows the
//! transcripts) says what changed and the map is made again a moment
//! later, or when the clock alone would change it (a session leaving its
//! active window), and the reconcile every 10 minutes is the backstop.
//! What a refresh
//! decides, and what it remembers from one to the next, are
//! `crate::state` (`Memory`); the gathering, the timers, the
//! map's index and the events (pulse, activity, refusal, tokens, graph,
//! live) are here.

use crate::runtime::blocks::{health_of, Blocks, Reported};
use crate::runtime::config::MapConfig;
use crate::runtime::demo::DemoWorld;
use crate::runtime::gatherer::{Gather, Options};
use crate::runtime::git::{same_status, RepoWatch};
use crate::runtime::identities::IdentityWatch;
use crate::runtime::listing::Listing;
use crate::runtime::live::{Event, Live};
use crate::runtime::projects::{Projects, Scanned};
use crate::runtime::refreshes::{Phases, Refreshes};
use crate::runtime::rooted::{Parts, Rooted};
use crate::runtime::saved::Saved;
use crate::runtime::search::TranscriptSearch;
use crate::runtime::stats::Stats;
use crate::runtime::util::{get, items, lock, log, num, obj, s};
use crate::runtime::vendor::Vendor;
use crate::state::{self as decide, Memory};
use crate::{classify, digest, redact, rename, workspace};
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use xenonet_adapter::apps::{tailed_or_text, untailed, App};
use xenonet_adapter::reader::{Lister, ListerEnv};
use xenonet_adapter::watch::WatchSpec;
use xenonet_adapter::Platform;
use xenonet_api::cores::{CoreError, Decider, Runs, State, R};
use xenonet_api::wire::{Emitter, Slot, WireEnv};
use xenonet_api::From;
use xenonet_os::paths::path_key;
use xenonet_sources::reported_runs::ReportedRuns;
use xenonet_text::text::{display, truthy};

// An event's fields, as the telemetry takes them (undefined as None).
type Fields = Vec<(String, Option<Value>)>;

const LIVE_THROTTLE_MS: u64 = 500;
// How soon the map is made again after the watcher says an app's sessions
// changed (a new transcript, a record, a session gone), and after the lines
// of one that's working: changes that come together make one map.
const SETTLE_MS: u64 = 1000;
const LINES_SETTLE_MS: u64 = 5000;
// A moment past a window's end, so the map made then is past it.
const CLOCK_SLACK_MS: u64 = 50;
// How soon a repo's status is read again once a session works in it: its
// edits are in no file the repo's watch sees.
const REPO_SETTLE_MS: u64 = 5000;
// The keys other owners' watches are under, on the live tailer's watcher.
const REPO_WATCH: &str = "git:";
const WIKI_WATCH: &str = "wiki";
const OBSERVED_WATCH: &str = "observed:";
const HEARTBEAT_MS: u64 = 2000;
const DEMO_STEP_MS: u64 = 2200;
// The map made again this long after a change in the wiki's folder, once
// its writes settle.
const WIKI_SETTLE_MS: u64 = 800;

/// What the map is read from: the demo's made-up world, or this machine's
/// apps, through the adapters' listers.
pub enum Readers {
    Demo(Arc<DemoWorld>),
    Real,
}

/// The map as the last refresh made it, and its index.
#[derive(Default)]
struct Map_ {
    graph: Option<Value>,
    index: HashMap<String, usize>,
    /// Ids two nodes hold from different folders she named (a copied
    /// folder), whose folder a turn can't be told from.
    clashes: HashSet<String>,
    parent: HashMap<String, String>,
    sources: Value,
    projects: Vec<Value>,
    scan: Option<Value>,
    session_dirs: Vec<Value>,
}

struct Inner {
    map: Map_,
    /// The projects of each folder scanned, as its last scan that could read
    /// it found them (`keep_projects`).
    kept: HashMap<String, Vec<Value>>,
    memory: Memory,
    /// The projects folder in use (`crate::workspace`).
    projects_dir: String,
    /// The names you gave the demo's sessions, which exist only in XenoNet.
    demo_titles: Vec<(String, Value)>,
    /// Just after the projects folder changed: its key, for a refresh that
    /// reads the repos' status first.
    repo_pass_for: Option<String>,
}

type Done = Option<Result<Value, String>>;

/// Each app's watches, as the registry gives them.
type Watches = Vec<(Arc<dyn Platform>, Vec<WatchSpec>)>;

pub struct MapState {
    me: Weak<MapState>,
    /// When it was made, before anything was read, by the files' clock.
    made: SystemTime,
    pub cfg: MapConfig,
    store: Saved,
    vendor: Arc<Vendor>,
    /// XenoNet's, as a lister tells its app.
    lister_version: String,
    /// One change to the folders she names at a time.
    naming: tokio::sync::Mutex<()>,
    emitter: Emitter,
    /// The decider the project picks ask, once the service has it.
    decider: Slot<Arc<dyn Decider>>,
    readers: Readers,
    pub live: Arc<Live>,
    /// The adapters' listers of their apps' sessions, in the registry's
    /// order.
    listers: Vec<(&'static App, Arc<Rooted>)>,
    projects_scan: Arc<Projects>,
    repos: Arc<RepoWatch>,
    identities: Option<Arc<IdentityWatch>>,
    search: Arc<TranscriptSearch>,
    stats: Arc<Stats>,
    pub blocks: Blocks,
    /// The gatherers of the listed apps' sessions, and of their own
    /// projects for the apps that keep some, in the registry's order.
    gathers: Vec<Gathers>,
    pub runs: Mutex<ReportedRuns>,
    /// What OpenCode's XenoNet plugin says as it happens (state.opencodeEvents).
    pub opencode: Mutex<xenonet_sources::native::plugins::Plugins>,
    /// The native readers and numbat's, when they're on.
    observed: Vec<Arc<crate::runtime::observed::Observed>>,
    inner: Mutex<Inner>,
    refreshing: Mutex<Option<watch::Receiver<Done>>>,
    /// How the refreshes went and where their time went.
    refreshes: Arc<Refreshes>,
    repo_pass: tokio::sync::Mutex<()>,
    version: AtomicU64,
    listening: AtomicBool,
    live_queued: AtomicBool,
    /// The apps' watches, until `begin` starts the watcher with them.
    watches: Mutex<Watches>,
    /// Asks for the map to be made again (`refresh_in`).
    refresher: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Ask>>>,
    /// Each repo watched, by project key: its specs, and its config file.
    repo_watches: Mutex<HashMap<String, (Vec<WatchSpec>, std::path::PathBuf)>>,
    /// The repos whose status is to be read again shortly (`repo_soon`).
    repo_pending: Mutex<HashSet<String>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The events it sent, for the tests to read.
    #[cfg(test)]
    pub sent: Mutex<Vec<(String, Value)>>,
}

/// The roots a refresh couldn't read.
#[derive(Default)]
struct Unread {
    /// Their path keys, each with that of the folder it leads to when it's
    /// a link, which is the path sessions record.
    keys: Vec<String>,
    /// Why not, for the `projects` source.
    why: Vec<String>,
}

impl Unread {
    fn add(&mut self, root: &str, why: String) {
        let at = std::path::Path::new(root);
        // The link itself is still there to read when its drive is out.
        let leads = std::fs::read_link(at).ok().map(|to| at.parent().unwrap_or(at).join(to).to_string_lossy().into_owned());
        self.keys.extend([Some(root.to_string()), leads].into_iter().flatten().filter_map(|p| path_key(&p)));
        self.why.push(why);
    }
}

/// What a refresh gathers for an app the map lists: its sessions, and its
/// own projects when it keeps some.
struct Gathers {
    app: &'static App,
    sessions: Arc<Gather>,
    listing: Listing,
    projects: Option<Arc<Gather>>,
}

/// Polls futures of one output together until each is done: a refresh
/// gathers every app's sessions at once.
async fn all<T>(mut futs: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + '_>>>) -> Vec<T> {
    let mut out: Vec<Option<T>> = futs.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (f, o) in futs.iter_mut().zip(out.iter_mut()) {
            if o.is_none() {
                match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(v) => *o = Some(v),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    out.into_iter().flatten().collect()
}

/// Each node's place in the graph by id. The later node of an id is the
/// one found by it, as it always was.
fn index_of(nodes: &[Value]) -> HashMap<String, usize> {
    nodes.iter().enumerate().map(|(i, n)| (n.get("id").map(display).unwrap_or_default(), i)).collect()
}

/// The ids that the listers found in different folders she named (a copied
/// folder), from the lists before the graph is built: the graph keeps one
/// node for an id, so a clash is only seen here. A folder turn for such an
/// id is refused instead of run in one picked by the order of a scan.
fn clashes_in(lists: &[(&str, bool, &[Value])]) -> HashSet<String> {
    let mut seen: HashMap<String, Option<String>> = HashMap::new();
    let mut clashes = HashSet::new();
    for (_, ok, list) in lists {
        if !ok {
            continue;
        }
        for n in *list {
            let (id, root) = (n.get("id").map(display).unwrap_or_default(), n.get("root").and_then(Value::as_str).map(str::to_string));
            match seen.get(&id) {
                Some(before) if *before != root => {
                    clashes.insert(id);
                }
                Some(_) => {}
                None => {
                    seen.insert(id, root);
                }
            }
        }
    }
    clashes
}

fn err(m: impl Into<String>) -> CoreError {
    CoreError::new(m)
}

fn status(code: u16, m: impl Into<String>) -> CoreError {
    CoreError::status(code, m)
}

/// A gatherer's run as a source of the map: what it found, and how it went.
fn gathered(name: &str, g: &Gather, value: Value) -> (Value, Value) {
    let last = g.last();
    let ok = last.as_ref().is_some_and(|l| l.ok);
    let ms = last.as_ref().map(|l| num(l.ms));
    let error = last.and_then(|l| l.error).map(Value::String);
    let value = if ok { value } else { json!([]) };
    let st = decide::source_status(name, ok, ms.as_ref(), ok.then_some(&value), error.as_ref());
    (value, st)
}

/// The folders an app's transcripts are in, under its folder as the
/// settings have it.
pub fn transcript_dirs(cfg: &MapConfig, app: &str) -> Vec<String> {
    xenonet_adapter::platforms().get(app).map(|p| p.transcript_dirs(cfg.folder(app))).unwrap_or_default()
}

/// The folders an app's transcripts are in under every root it is read from,
/// its default one's first.
pub fn all_transcript_dirs(cfg: &MapConfig, app: &str) -> Vec<String> {
    let Some(p) = xenonet_adapter::platforms().get(app) else { return Vec::new() };
    cfg.roots(app).iter().flat_map(|r| p.transcript_dirs(&r.folder)).collect()
}

/// Each app's transcript folders, in the registry's order.
fn transcripts_by_app(cfg: &MapConfig) -> Vec<(String, Vec<String>)> {
    xenonet_adapter::platforms().iter().map(|p| (p.id().to_string(), all_transcript_dirs(cfg, p.id()))).filter(|(_, d)| !d.is_empty()).collect()
}

/// The folders search indexes, each with its app.
fn searched_dirs(by_app: &[(String, Vec<String>)]) -> Vec<(String, String)> {
    by_app.iter().flat_map(|(app, ds)| ds.iter().map(move |d| (d.clone(), app.clone()))).collect()
}

/// The folder each app writes its transcripts in now, under every root it is
/// read from, which the tailer follows.
pub fn tailed_dirs(cfg: &MapConfig) -> Vec<(String, String)> {
    xenonet_adapter::platforms()
        .iter()
        .flat_map(|p| cfg.roots(p.id()).into_iter().filter_map(|r| Some((p.transcript_dirs(&r.folder).into_iter().next()?, p.id().to_string()))))
        .collect()
}

/// The folders she named whose plan usage is asked for.
pub fn usage_dirs(cfg: &MapConfig) -> Vec<String> {
    cfg.roots(crate::apps::anthropic_usage_app()).into_iter().filter_map(|r| r.root).collect()
}

/// The app whose transcripts name the account they ran as, and the folders
/// they are in.
fn owners(cfg: &MapConfig) -> Option<(String, Vec<String>)> {
    let p = xenonet_adapter::platforms().iter().find(|p| p.signin().is_some_and(|s| s.owners))?;
    Some((p.id().to_string(), cfg.roots(p.id()).into_iter().map(|r| r.folder).collect()))
}

/// What a lister or a watch of one of an app's roots is made with: `folder`
/// is the root's, `own` whether it's the app's own.
fn lister_env<'a>(cfg: &'a MapConfig, folder: &'a str, own: bool, version: &'a str) -> ListerEnv<'a> {
    ListerEnv {
        home_dir: &cfg.home_dir,
        root: folder,
        desktop_dir: if own { cfg.claude_desktop_dir.as_deref() } else { None },
        state_dir: &cfg.state_dir,
        env: &cfg.env,
        version,
        handle: tokio::runtime::Handle::current(),
    }
}

/// An app's roots as its listers and watches take them: its own folder first
/// ("" for an app that keeps none), then those she named.
fn read_roots(cfg: &MapConfig, app: &str) -> Vec<(Option<String>, String)> {
    let roots: Vec<_> = cfg.roots(app).into_iter().map(|r| (r.root, r.folder)).collect();
    if roots.is_empty() {
        vec![(None, String::new())]
    } else {
        roots
    }
}

/// A lister for each of an app's roots, those in `have` kept. None for an
/// app XenoNet lists no sessions of.
fn listers_of(cfg: &MapConfig, p: &dyn Platform, version: &str, have: &Parts) -> Parts {
    read_roots(cfg, p.id())
        .into_iter()
        .filter_map(|(root, folder)| {
            if let Some((_, l)) = have.iter().find(|(r, _)| *r == root) {
                return Some((root, l.clone()));
            }
            let l = p.lister(&lister_env(cfg, &folder, root.is_none(), version))?;
            Some((root, Arc::from(l)))
        })
        .collect()
}

/// What is watched for an app, under all its roots.
fn watch_of(cfg: &MapConfig, p: &dyn Platform, version: &str) -> Vec<WatchSpec> {
    read_roots(cfg, p.id()).iter().flat_map(|(root, folder)| p.watch(&lister_env(cfg, folder, root.is_none(), version))).collect()
}

/// The apps' sign-ins, one for each kind of account (the registry's
/// `identity`), in its order: each in the file its adapter names.
fn signin_files(cfg: &MapConfig) -> Vec<crate::runtime::identities::SigninFile> {
    xenonet_adapter::apps::identities()
        .flat_map(|(kind, a)| {
            let Some(p) = xenonet_adapter::platforms().get(&a.id) else { return Vec::new() };
            let Some(s) = p.signin() else { return Vec::new() };
            let at = cfg.setting(Some(s.setting));
            let file = s.file.map_or_else(|| at.to_string(), |f| std::path::Path::new(at).join(f).to_string_lossy().into_owned());
            let mut out = vec![crate::runtime::identities::SigninFile { kind, root: None, file, read: s.read }];
            // Each root she named has a sign-in file of its own.
            out.extend(
                cfg.roots(&a.id)
                    .into_iter()
                    .filter(|r| r.root.is_some())
                    .filter_map(|r| Some(crate::runtime::identities::SigninFile { kind, root: r.root, file: r.signin?, read: s.read })),
            );
            out
        })
        .collect()
}

/// Whether an app's lister keeps projects of its own.
fn keeps_projects(app: &str) -> bool {
    xenonet_adapter::platforms().get(app).is_some_and(|p| p.keeps_projects())
}

impl MapState {
    /// A state over `cfg`, with a lister for each app the adapters list
    /// sessions of, made on the runtime this is called on: its events,
    /// version and decider are `env`'s.
    pub fn new(cfg: MapConfig, store: Saved, vendor: Arc<Vendor>, env: &WireEnv, readers: Readers, live: Arc<Live>) -> Arc<MapState> {
        let (emitter, decider, version) = (env.emitter.clone(), env.decider.clone(), env.version.as_str());
        let dirs = transcripts_by_app(&cfg);
        let search = TranscriptSearch::new(&std::path::Path::new(&cfg.cache_dir).join("search.sqlite").to_string_lossy(), &searched_dirs(&dirs), vendor.clone());
        let stats = Stats::new(dirs, vendor.clone());
        let identities = cfg.identities.then(|| {
            IdentityWatch::new(
                crate::runtime::identities::Files { home: cfg.home_dir.clone(), signins: signin_files(&cfg), gh_config_dir: cfg.gh_config_dir.clone(), owners: owners(&cfg) },
                vendor.clone(),
                &cfg.env,
                cfg.clock.clone(),
                cfg.git.clone(),
            )
        });
        let gatherer = |name: &str| Arc::new(Gather::new(name, Options { fallback: json!([]), clock: cfg.clock.clone(), ..Default::default() }));
        // The projects folder you chose, if you did (`crate::workspace`).
        let saved = store.workspace_root();
        let root = workspace::root(cfg.env_projects_dir.as_deref(), Some(&saved), &cfg.home_dir);
        let projects_dir = root["path"].as_str().unwrap_or(&cfg.projects_dir).to_string();
        // An app read from several folders has a lister for each, answering
        // as one; its default folder's comes first.
        let listers: Vec<(&'static App, Arc<Rooted>)> = xenonet_adapter::platforms()
            .iter()
            .map(|p| (p.app(), listers_of(&cfg, &**p, version, &Parts::new())))
            .filter(|(_, parts)| !parts.is_empty())
            .map(|(app, parts)| (app, Arc::new(Rooted::new(parts))))
            .collect();
        let watches = xenonet_adapter::platforms().iter().map(|p| (p.clone(), watch_of(&cfg, &**p, version))).filter(|(_, specs)| !specs.is_empty()).collect();
        let gathers = listers
            .iter()
            .filter_map(|(app, _)| {
                let p = xenonet_adapter::platforms().get(&app.id)?;
                Some(Gathers {
                    app,
                    sessions: gatherer(&p.sessions_gatherer()),
                    listing: Listing::default(),
                    projects: p.keeps_projects().then(|| gatherer(&format!("{}-projects", app.id))),
                })
            })
            .collect();
        let state = Arc::new_cyclic(|me| MapState {
            me: me.clone(),
            made: SystemTime::now(),
            store: store.clone(),
            vendor: vendor.clone(),
            lister_version: version.to_string(),
            naming: tokio::sync::Mutex::new(()),
            emitter,
            decider,
            readers,
            live: live.clone(),
            listers,
            projects_scan: Arc::new(Projects::new(cfg.clock.clone())),
            repos: Arc::new(RepoWatch::new(cfg.clock.clone(), cfg.git.clone())),
            identities,
            search,
            stats,
            blocks: Blocks::default(),
            gathers,
            runs: Mutex::new(ReportedRuns::new()),
            opencode: Mutex::new(xenonet_sources::native::plugins::Plugins::new()),
            observed: crate::runtime::observed::Observed::all(&cfg, &vendor),
            inner: Mutex::new(Inner {
                map: Map_ { sources: json!([]), ..Default::default() },
                kept: HashMap::new(),
                memory: Memory::new(),
                projects_dir,
                demo_titles: Vec::new(),
                repo_pass_for: None,
            }),
            refreshing: Mutex::new(None),
            refreshes: Arc::new(Refreshes::new(cfg.clock.clone())),
            repo_pass: tokio::sync::Mutex::new(()),
            version: AtomicU64::new(0),
            listening: AtomicBool::new(false),
            live_queued: AtomicBool::new(false),
            watches: Mutex::new(watches),
            refresher: Mutex::new(None),
            repo_watches: Mutex::new(HashMap::new()),
            repo_pending: Mutex::new(HashSet::new()),
            tasks: Mutex::new(Vec::new()),
            #[cfg(test)]
            sent: Mutex::new(Vec::new()),
            cfg,
        });
        // The building blocks it's made of, for /api/health and the doctor.
        // The ones that read for a source of the map say which.
        let b = &state.blocks;
        // Each listed app's: its sessions' gatherer, its own projects', and
        // the block of a client its lister keeps running.
        for g in &state.gathers {
            let _ = b.add(g.sessions.clone(), Some(g.app.id.as_str()));
            if let Some(p) = &g.projects {
                let _ = b.add(p.clone(), Some(format!("{}-projects", g.app.id).as_str()));
            }
            if let Some(l) = state.lister(&g.app.id).filter(|l| l.block().is_some()) {
                let _ =
                    b.add(Arc::new(Reported(Arc::new(move || l.block().map_or(Value::Null, |h| health_of(h.name, h.kind, &h.life, &[], Value::Null))))), Some(g.app.id.as_str()));
            }
        }
        let _ = b.add(live.block(), Some("live"));
        for l in vendor.blocks() {
            let _ = b.add(l, None);
        }
        if let Some(a) = live.anthropic.clone() {
            let _ = b.add(a, None);
        }
        if let Some((d, _)) = live.desktop.clone() {
            let _ = b.add(d, None);
        }
        if let Some(i) = state.identities.clone() {
            let _ = b.add(i, Some("identities"));
        }
        for o in &state.observed {
            let _ = b.add(o.clone(), Some(o.source));
        }
        let _ = b.add(state.repos.clone(), None);
        let _ = b.add(state.projects_scan.clone(), Some("projects"));
        let _ = b.add(state.refreshes.clone(), None);
        state
    }

    // The time, as the map's clock gives it.
    fn now(&self) -> f64 {
        self.cfg.clock.now()
    }

    fn arc(&self) -> Option<Arc<MapState>> {
        self.me.upgrade()
    }

    fn emit(&self, name: &str, data: Value) {
        #[cfg(test)]
        lock(&self.sent).push((name.to_string(), data.clone()));
        self.emitter.emit(From::State, name, data);
    }

    fn demo(&self) -> Option<&Arc<DemoWorld>> {
        match &self.readers {
            Readers::Demo(d) => Some(d),
            Readers::Real => None,
        }
    }

    /// The gatherer of `app`'s sessions, for the tests to read.
    #[cfg(test)]
    pub fn sessions_gather(&self, app: &str) -> &Arc<Gather> {
        &self.gathers.iter().find(|g| g.app.id == app).expect("a listed app").sessions
    }

    /// The lister of `app`'s sessions, when an adapter brings one.
    fn lister(&self, app: &str) -> Option<Arc<Rooted>> {
        self.listers.iter().find(|(a, _)| a.id == app).map(|(_, l)| l.clone())
    }

    pub fn projects_dir(&self) -> String {
        lock(&self.inner).projects_dir.clone()
    }

    /// `identity_project` from the checkouts and rules the store keeps,
    /// for a folder the map has no project for: the map isn't built yet
    /// (the service just started), or hasn't met the folder. The store is
    /// where a rule is kept, so a start's check never reads "no rule" for
    /// want of a map. Err when the store can't say.
    fn identity_project_kept(&self, want: &str) -> R<Value> {
        let none = json!({ "project": null, "rule": null, "check": null });
        let checkouts = self.store.kept_checkouts().map_err(|why| err(format!("the checkouts XenoNet keeps couldn't be read ({why})")))?;
        // Outside git the store keeps the folder a session ran in at the
        // subfolder itself, below the project it is in, so the deepest
        // checkout is not the project: the deepest one that holds a rule is.
        let saved =
            self.store.identities_strict().map_err(|why| err(format!("the rules XenoNet keeps couldn't be read ({why}), so whether a rule covers this folder is unreadable")))?;
        let ruled = |c: &Value| c.get("id").and_then(Value::as_str).is_some_and(|i| saved.get("rules").and_then(|r| r.get(format!("project:{i}"))).is_some_and(Value::is_object));
        let above: Vec<(usize, &Value)> = checkouts
            .iter()
            .filter_map(|c| {
                let key = c.get("pathKey").and_then(Value::as_str)?;
                xenonet_os::paths::is_under(want, key).then_some((key.len(), c))
            })
            .collect();
        let best = above.iter().max_by_key(|(len, c)| (ruled(c), *len)).map(|(_, c)| *c);
        let Some(ch) = best else { return Ok(none) };
        let id = format!("project:{}", ch.get("id").and_then(Value::as_str).unwrap_or_default());
        let rule = saved.get("rules").and_then(|r| r.get(&id)).cloned().unwrap_or(Value::Null);
        let name = ch.get("path").and_then(Value::as_str).map(|p| p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p).to_string());
        Ok(json!({ "project": { "id": id, "name": name, "path": ch.get("path").cloned().unwrap_or(Value::Null) }, "rule": rule, "check": null }))
    }

    fn node_of(&self, id: &str) -> Option<Value> {
        let g = lock(&self.inner);
        let i = *g.map.index.get(id)?;
        g.map.graph.as_ref().and_then(|gr| gr.get("nodes")).and_then(|n| n.get(i)).cloned()
    }

    fn has(&self, id: &str) -> bool {
        lock(&self.inner).map.index.contains_key(id)
    }

    fn all_nodes(&self) -> Vec<Value> {
        let g = lock(&self.inner);
        g.map.graph.as_ref().map(|gr| items(gr.get("nodes")).to_vec()).unwrap_or_default()
    }

    fn title(&self, id: &Value) -> Value {
        let n = id.as_str().and_then(|i| self.node_of(i));
        decide::title_of(n.as_ref().and_then(|n| n.get("title")), n.as_ref().and_then(|n| n.get("name")), id)
    }

    fn home(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        let g = lock(&self.inner);
        let nodes = g.map.graph.as_ref().map_or(&[][..], |gr| items(gr.get("nodes")));
        let mut kind_of = |cur: &str| g.map.index.get(cur).and_then(|&i| nodes.get(i)).map(|n| n.get("kind").map_or_else(|| "undefined".into(), display));
        let mut parent_of = |cur: &str| g.map.parent.get(cur).cloned();
        decide::home_of(id, &mut kind_of, &mut parent_of)
    }

    // ---------- refreshing ----------

    /// One refresh at a time: one asked for while another runs shares it.
    /// One that fails says so in the log.
    pub async fn refresh_map(&self) -> Result<Value, String> {
        let Some(me) = self.arc() else { return Err("XenoNet is stopping".into()) };
        let mut rx = {
            let mut g = lock(&self.refreshing);
            match g.as_ref() {
                Some(rx) => rx.clone(),
                None => {
                    let (tx, rx) = watch::channel(None);
                    *g = Some(rx.clone());
                    tokio::spawn(async move {
                        // On a task of its own: a reader that panics fails
                        // this refresh, with its message, and the next one
                        // still starts.
                        let m = me.clone();
                        let r = tokio::spawn(async move { m.refresh_now().await }).await.unwrap_or_else(|e| Err(crate::runtime::util::why_ended(e)));
                        if let Err(e) = &r {
                            me.refreshes.failed(e);
                            log("error", "state.refresh", &format!("refresh failed: {e}"));
                        }
                        *lock(&me.refreshing) = None;
                        let _ = tx.send(Some(r));
                    });
                    rx
                }
            }
        };
        loop {
            if let Some(r) = rx.borrow().clone() {
                return r;
            }
            if rx.changed().await.is_err() {
                return Err("the refresh stopped".into());
            }
        }
    }

    /// A refresh that sees a change just made: one already running read the
    /// state from before it.
    pub async fn refresh_after(&self) -> Result<Value, String> {
        let running = lock(&self.refreshing).clone();
        if let Some(mut rx) = running {
            while rx.borrow().is_none() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }
        self.refresh_map().await
    }

    // Whether a session is in a folder its app is still read from: its own,
    // or one she names now.
    fn still_read(&self, app: &str, session: &Value) -> bool {
        s(session, "root").is_none_or(|r| self.cfg.roots(app).iter().any(|n| n.root.as_deref() == Some(r)))
    }

    async fn gather_sessions(&self, g: &Gathers) -> Result<Value, String> {
        let app = g.app.id.as_str();
        match &self.readers {
            // The made-up sessions of a folder she named, while it's named.
            Readers::Demo(d) => d.sessions(app).map(|list| Value::Array(list.into_iter().filter(|x| self.still_read(app, x)).collect())),
            Readers::Real => {
                let Some(l) = self.lister(app) else { return Err(format!("XenoNet doesn't list {app}'s sessions")) };
                let (vendor, me) = (self.vendor.clone(), self.me.clone());
                let again = move || {
                    if let Some(m) = me.upgrade() {
                        m.ask_refresher(Ask::Late);
                    }
                };
                g.listing.ask(self.cfg.list_within, move || l.sessions(&*vendor), again).await.map(Value::Array)
            }
        }
    }

    // An app's own projects (Codex desktop's), each naming the app, from
    // its lister.
    async fn gather_native(&self, app: &str) -> Result<Value, String> {
        match &self.readers {
            Readers::Demo(d) => Ok(Value::Array(items(Some(&d.native_projects())).iter().filter(|p| s(p, "app") == Some(app)).cloned().collect())),
            Readers::Real => {
                let Some(l) = self.lister(app) else { return Ok(json!([])) };
                let (vendor, app) = (self.vendor.clone(), app.to_string());
                let found = crate::runtime::util::blocking(move || l.projects(&*vendor)).await.unwrap_or_default();
                Ok(Value::Array(
                    found
                        .into_iter()
                        .map(|mut p| {
                            if let Some(o) = p.as_object_mut() {
                                o.entry("app").or_insert_with(|| json!(app));
                            }
                            p
                        })
                        .collect(),
                ))
            }
        }
    }

    // The rules a scan of `root` follows: Codex's picks for that folder,
    // then yours on top.
    fn project_rules(&self, codex: bool, root: &str) -> Value {
        let picks = if codex { self.store.codex_picks(path_key(root).as_deref()) } else { None };
        decide::project_rules(codex, root, picks.as_ref(), &self.store.project_rules())
    }

    async fn refresh_now(&self) -> Result<Value, String> {
        let mut phases = Phases::start();
        // The projects folder as this refresh found it, for all of it.
        let root = self.projects_dir();
        // The apps that keep projects of their own come first, each with its
        // projects after its sessions, as the map has always listed them.
        let mut order: Vec<&Gathers> = self.gathers.iter().collect();
        order.sort_by_key(|g| !keeps_projects(&g.app.id));
        let mut runs: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send + '_>>> = Vec::new();
        for g in &order {
            let id = g.app.id.as_str();
            runs.push(Box::pin(g.sessions.run(false, None, move || self.gather_sessions(g))));
            if let Some(p) = &g.projects {
                runs.push(Box::pin(p.run(false, None, move || self.gather_native(id))));
            }
        }
        let mut found = all(runs).await.into_iter();
        // Each app's sessions and their source, then its projects' and theirs.
        let mut lists_found: Vec<(&str, Value, Value)> = Vec::new();
        let mut native = Vec::new();
        let mut gather_st = Vec::new();
        for g in &order {
            let (list, st) = gathered(&g.app.id, &g.sessions, found.next().unwrap_or(Value::Null));
            gather_st.push(st.clone());
            lists_found.push((g.app.id.as_str(), list, st));
            if let Some(p) = &g.projects {
                let (v, st) = gathered(&format!("{}-projects", g.app.id), p, found.next().unwrap_or(Value::Null));
                native.extend(items(Some(&v)).iter().cloned());
                gather_st.push(st);
            }
        }
        let native = Value::Array(native);
        phases.end("sessions");
        // Keep the previous sessions for a source that failed this round, so
        // a transient error doesn't make half the graph vanish: all but those
        // of a folder she took away since.
        let prev: Vec<Value> = self.all_nodes().into_iter().filter(|n| s(n, "kind") == Some("session") && self.still_read(s(n, "app").unwrap_or_default(), n)).collect();
        // Observed runs, unless XenoNet reads the same run itself.
        let readers = self.observed.clone();
        crate::runtime::util::blocking(move || readers.iter().for_each(|o| o.read())).await;
        let observed = self.observed_sessions();
        let titles: HashMap<String, Value> = lock(&self.inner).demo_titles.iter().cloned().collect();
        let ok = |st: &Value| st.get("ok") == Some(&Value::Bool(true));
        let lists: Vec<(&str, bool, &[Value])> = lists_found.iter().map(|(app, list, st)| (*app, ok(st), items(Some(list)))).collect();
        let clashes = clashes_in(&lists);
        let mut sessions = decide::merge_sessions(&prev, &lists, &observed, &titles);
        // What XenoNet saw the confined ones reach for, from its own records.
        crate::runtime::evidence::mark(&self.cfg.state_dir, &mut sessions);
        phases.end("observed");
        // Where sessions ran is evidence of where the projects are, so the
        // scan comes after the session lists.
        let session_dirs = decide::session_dirs(&sessions);
        lock(&self.inner).map.session_dirs.clone_from(&session_dirs);
        let rules = self.project_rules(true, &root);
        let t0 = self.now();
        let scanned = self.projects_scan.scan(&root, session_dirs.clone(), rules.clone(), self.cfg.project_limits.clone(), false, None).await;
        let ms = num(self.now() - t0);
        let scan = scanned.as_ref().ok().map(|f| f.scan.clone());
        let mut unread = Unread::default();
        let mut projects = self.keep_projects(&root, scanned, &mut unread);
        phases.end("projects");
        // The other roots you named, each scanned on a walk of its own; a
        // folder two of them hold is listed once.
        let roots = self.store.roots();
        for r in &roots {
            let rules = self.project_rules(false, r);
            let scanned = self.projects_scan.scan(r, session_dirs.clone(), rules, self.cfg.project_limits.clone(), true, None).await;
            for p in self.keep_projects(r, scanned, &mut unread) {
                if !projects.iter().any(|q| q.get("key") == p.get("key")) {
                    projects.push(p);
                }
            }
        }
        let all_read = unread.why.is_empty();
        let mut projects_st = decide::source_status("projects", all_read, Some(&ms), Some(&json!(projects)), Some(&json!(unread.why.join("; "))));
        for p in &mut projects {
            let key = p.get("key").map(display).unwrap_or_default();
            if let Some(m) = p.as_object_mut() {
                m.insert("rule".into(), rules.get(&key).cloned().unwrap_or(Value::Null));
            }
        }
        phases.end("roots");
        // The store and the repos are read off the runtime's threads.
        let Some(me) = self.arc() else { return Err("XenoNet is stopping".into()) };
        let (m, unread) = (me.clone(), unread.keys);
        let projects = crate::runtime::util::blocking(move || {
            m.checkouts(&mut projects, &session_dirs, &unread);
            projects
        })
        .await;
        phases.end("checkouts");
        // Each of this machine's sessions is an agent, its id made the
        // first time the map lists it; a run in a cell is not one, since
        // nothing is ever sent to it.
        let mine: Vec<String> = sessions
            .iter()
            .filter(|s| s.get("host").is_none() && s.get("observed").is_none() && s.get("runsIn") != Some(&json!("cell")))
            .filter_map(|s| s.get("id").and_then(Value::as_str).map(String::from))
            .collect();
        let store = self.store.clone();
        let agents = crate::runtime::util::blocking(move || store.agents_of(&mine)).await;
        for s in &mut sessions {
            if let Some(a) = s.get("id").and_then(Value::as_str).and_then(|id| agents.get(id)).cloned() {
                if let Some(m) = s.as_object_mut() {
                    m.insert("agent".into(), Value::String(a));
                }
            }
        }
        phases.end("agents");
        if let Some(sc) = scan.as_ref().filter(|_| all_read) {
            projects_st["count"] = sc.get("projects").cloned().unwrap_or(Value::Null);
            projects_st["note"] = json!(decide::projects_note(sc));
        }
        let repo_pass = {
            let mut g = lock(&self.inner);
            g.map.projects.clone_from(&projects);
            g.map.scan.clone_from(&scan);
            let key = path_key(&root);
            let now = g.repo_pass_for.is_some() && g.repo_pass_for == key;
            if now {
                g.repo_pass_for = None;
            }
            now
        };
        let list = projects.clone();
        crate::runtime::util::blocking(move || me.sync_watches(&list)).await;
        phases.end("watches");
        // Just after the projects folder changed, its repos' status and git
        // identities are read first, so the new map goes out whole.
        if repo_pass {
            self.repo_pass().await;
        }
        phases.end("repos");
        let wiki = match &self.cfg.wiki_dir {
            Some(dir) => {
                let (dir, list, rootv, server, now) = (dir.clone(), Value::Array(projects.clone()), json!(root), self.cfg.wiki_server.clone(), self.now());
                // A project space is tied to its project by id only when
                // the store says its marker holds (Xenolith's key, the
                // project's owner); the folder's file alone ties nothing.
                let store = self.store.clone();
                crate::runtime::util::blocking(move || {
                    xenonet_sources::wiki::read_wiki(&dir, Some(&list), Some(&rootv), now, xenonet_sources::wiki::Out::Json(server), &|m| store.space_tie(m))
                        .ok()
                        .and_then(|o| crate::runtime::util::wiki_out(&o))
                })
                .await
                .filter(|w| !w.is_null())
            }
            None => None,
        };
        phases.end("wiki");
        let hidden = self.cfg.hidden();
        let mut resources: Vec<Value> = items(self.live.snapshot().get("resources")).to_vec();
        if self.cfg.demo {
            resources.push(json!({ "server": "reference-library", "ts": null }));
        }
        resources.retain(|r| r.get("server").map(display).is_some_and(|srv| decide::visible_resource(&srv, &hidden)));
        let input = json!({
            "projectsDir": root,
            "roots": roots,
            "homeDir": self.cfg.home_dir,
            "projects": projects,
            "sessions": sessions,
            "nativeProjects": native,
            "resources": resources,
            "wiki": wiki,
            "repos": self.repos.status().into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "layout": self.store.layout(),
            "now": num(self.now()),
            "windows": self.cfg.windows,
        });
        let parent_of = crate::projects::relations(&projects).map_err(|e| e.0)?.0;
        let mut graph = crate::graph::build_graph(&input, &parent_of.into_iter().collect());
        if let Some(Value::Array(nodes)) = graph.get_mut("nodes") {
            for n in nodes.iter_mut() {
                let acts = xenonet_adapter::open::actions_for(Some(n));
                if let Some(m) = n.as_object_mut() {
                    m.insert("actions".into(), Value::Array(acts));
                }
            }
        }
        phases.end("graph");
        // Who each session ran as, and whose each project is.
        let identities_st = match &self.identities {
            None => None,
            Some(w) => {
                let t0 = self.now();
                if let Some(d) = self.demo() {
                    for (id, rule) in d.rules_to_set(items(graph.get("nodes"))) {
                        self.store.set_identity_rule(&id, Some(&rule));
                    }
                }
                let linked = w.link(&mut graph, &self.store);
                if linked.is_ok() {
                    self.note_signins();
                }
                Some(match linked {
                    Ok(list) => {
                        let v = Value::Array(list.clone());
                        let mut st = decide::source_status("identities", true, Some(&num(self.now() - t0)), Some(&v), None);
                        st["note"] = json!(decide::identities_note(&list));
                        st
                    }
                    Err(e) => decide::source_status("identities", false, Some(&num(self.now() - t0)), None, Some(&json!(e))),
                })
            }
        };
        phases.end("identities");
        if let Some(g) = graph.as_object_mut() {
            g.entry("identities").or_insert_with(|| json!([]));
            g.insert("hideIdentities".into(), Value::Bool(self.cfg.hide_identities));
            // The demo's sessions exist only in XenoNet.
            g.insert("demo".into(), Value::Bool(self.cfg.demo));
        }
        let live = lock(&self.live.status).clone();
        let search = self.search.status_json();
        let mut sources = vec![projects_st];
        sources.extend(gather_st);
        sources.extend(self.observed.iter().map(|o| o.status()));
        sources.push(json!({ "name": "live", "ok": live.watching, "count": live.files }));
        // A folder in a format XenoNet doesn't read is there, but not read.
        let problem = wiki.as_ref().and_then(|w| w.get("problem")).filter(|p| p.is_string());
        let mut wiki_st = json!({ "name": "wiki", "ok": wiki.is_some() && problem.is_none(), "count": wiki.as_ref().map_or(0, |w| items(w.get("pages")).len()) });
        if wiki.is_none() {
            wiki_st["error"] = json!("Xenolith folder not found");
        } else if let Some(p) = problem {
            wiki_st["error"] = p.clone();
        }
        sources.push(wiki_st);
        sources.push(json!({ "name": "search", "ok": !truthy(search.get("errors")), "count": search.get("docs").cloned().unwrap_or(Value::Null), "ms": search.get("ms").cloned().unwrap_or(Value::Null) }));
        if let Some(st) = identities_st {
            sources.push(st);
        }
        let sources = Value::Array(sources);
        graph["sources"] = sources.clone();
        let (pulses, changed) = {
            let mut g = lock(&self.inner);
            let pulses = g.memory.updated(&sessions);
            let changed = g.map.graph.as_ref().is_none_or(|before| decide::map_changed(before, &graph));
            let nodes = items(graph.get("nodes"));
            let index = index_of(nodes);
            for id in clashes.difference(&g.map.clashes) {
                log("warn", "map.clash", &format!("{id} is in more than one folder she named; a turn for it is refused until one is taken away"));
            }
            g.map.index = index;
            g.map.clashes = clashes;
            g.map.parent = items(graph.get("links"))
                .iter()
                .filter(|l| s(l, "kind") != Some("lineage-cross"))
                .map(|l| (l.get("target").map(display).unwrap_or_default(), l.get("source").map(display).unwrap_or_default()))
                .collect();
            g.map.sources.clone_from(&sources);
            g.map.graph = Some(graph.clone());
            (pulses, changed)
        };
        phases.end("index");
        self.version.fetch_add(1, Ordering::SeqCst);
        // Made again when the clock alone would change it.
        let now = self.now();
        if let Some(at) = crate::graph::next_change(&graph, now, Some(&self.cfg.windows)) {
            self.refresh_in(Duration::from_millis((at - now).ceil() as u64 + CLOCK_SLACK_MS));
        }
        if changed {
            self.emit("graph", graph.clone());
        }
        for id in pulses {
            self.emit("pulse", json!({ "nodeId": id, "reason": "updated" }));
        }
        phases.end("events");
        self.refreshes.done(&phases, &sources);
        Ok(graph)
    }

    /// The projects a scan of `root` found; when it couldn't be read (its
    /// drive is out, or its permission gone for a moment), the ones it had
    /// before, with the root noted in `unread`: an unread folder isn't an
    /// empty one.
    fn keep_projects(&self, root: &str, scanned: Result<Scanned, String>, unread: &mut Unread) -> Vec<Value> {
        let why = match scanned {
            Ok(f) if truthy(f.scan.get("ok")) => {
                lock(&self.inner).kept.insert(root.to_string(), f.projects.clone());
                return f.projects;
            }
            Ok(f) => f.scan.get("error").and_then(Value::as_str).map_or_else(|| format!("couldn't read {root}"), String::from),
            Err(e) => e,
        };
        unread.add(root, why);
        lock(&self.inner).kept.get(root).cloned().unwrap_or_default()
    }

    /// Every project the scans found and every folder a session ran in,
    /// diffed into the store's checkouts; each project then names its
    /// checkout, the project it's in (or would join) and whether you
    /// confirmed it there. The checkouts in a root that can't be read now
    /// (`unread`, path keys) stay as the store has them: looked for on the
    /// disk, they'd be gone.
    fn checkouts(&self, projects: &mut [Value], session_dirs: &[Value], unread: &[String]) {
        let mut found: Vec<Value> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for p in projects.iter() {
            let Some(path) = p.get("path").and_then(Value::as_str) else { continue };
            let why = if p.get("git").is_some_and(|g| !g.is_null()) { "repo" } else { "folder" };
            if seen.insert(path.to_string()) {
                found.push(json!({ "path": path, "why": why }));
            }
        }
        for d in session_dirs {
            if let Some(path) = d.as_str().filter(|p| seen.insert((*p).to_string())) {
                found.push(json!({ "path": path, "why": "session" }));
            }
        }
        let Some(by_key) = self.store.reconcile_checkouts(found, unread) else { return };
        for p in projects.iter_mut() {
            let Some(ch) = p.get("key").and_then(Value::as_str).and_then(|k| by_key.get(k)).cloned() else { continue };
            if let Some(m) = p.as_object_mut() {
                m.insert("checkout".into(), ch["id"].clone());
                m.insert("projectId".into(), ch["project"].clone());
                m.insert("confirmed".into(), ch["confirmed"].clone());
            }
        }
    }

    /// The runs XenoNet observes without a reader of its own, and the
    /// runs actors report.
    fn observed_sessions(&self) -> Vec<Value> {
        let mut all: Vec<Value> = self.observed.iter().flat_map(|o| o.sessions()).collect();
        // The person's own runs in a cell, from XenoNet's records of them.
        all.extend(crate::runtime::cell_runs::sessions(&self.cfg.state_dir));
        all.extend(lock(&self.runs).sessions(self.now()).iter().filter_map(crate::runtime::util::native_out));
        // One session per id: the first source to list it wins.
        let ids: Vec<Option<Value>> = all.iter().map(|x| x.get("id").cloned()).collect();
        let first = xenonet_sources::reported_runs::firsts(&ids);
        let now = self.now();
        let mut events = lock(&self.opencode);
        all.into_iter()
            .zip(first)
            .filter(|(_, f)| *f)
            .map(|(mut x, _)| {
                // For an app whose plugin reports (OpenCode's), the plugin's
                // model is the newest, and its usage stands in for a row's
                // that has none.
                let st = x.get("id").and_then(Value::as_str).and_then(|id| events.state(id, now));
                if let (Some(st), Some(o)) = (st, x.as_object_mut()) {
                    if let Some(m) = st.model {
                        o.insert("model".into(), json!(m));
                    }
                    if let Some(u) = st.usage.filter(|_| o.get("usage").is_none_or(Value::is_null)) {
                        o.insert("usage".into(), u);
                    }
                }
                x
            })
            .collect()
    }

    // A sign-in that changed since the last refresh goes to the activity
    // feed.
    fn note_signins(&self) {
        let Some(w) = &self.identities else { return };
        let accounts = w.accounts();
        let events = lock(&self.inner).memory.note_signins(&accounts, self.now());
        for ev in events {
            self.emit("activity", ev);
        }
    }

    // The git status loop's pass, with each repo's git identity read on the
    // same beat, over the projects as they are when it starts. One at a
    // time. Says whether anything changed.
    async fn repo_pass(&self) -> bool {
        let _one = self.repo_pass.lock().await;
        let projects = lock(&self.inner).map.projects.clone();
        let before = self.repos.status();
        self.repos.refresh(&projects).await;
        let ids = match &self.identities {
            Some(w) => w.refresh_repos(&projects).await,
            None => false,
        };
        let now = self.repos.status();
        ids || before.len() != now.len() || before.iter().zip(&now).any(|((a, was), (b, is))| a != b || !same_status(Some(was), Some(is)))
    }

    /// The repos' pass, and a refresh when it changed something.
    pub async fn refresh_repos(&self) {
        if self.repo_pass().await {
            let _ = self.refresh_map().await;
        } else {
            let running = lock(&self.refreshing).clone();
            if let Some(mut rx) = running {
                while rx.borrow().is_none() {
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    // Watches each repo the map has (its head, refs and config, as its
    // checkout says), in place of the ones it had: only what changed is
    // watched again. The projects folder itself isn't watched: on a Mac
    // that would hear every file written under it (builds included); a
    // folder made there shows with its first session, or the reconcile.
    // A repo the map keeps while its drive is out can't be opened, so it's
    // let go here and watched anew once it's back: a drive takes the
    // system's watches of its folders with it when it goes.
    fn sync_watches(&self, projects: &[Value]) {
        let want: HashMap<String, (Vec<WatchSpec>, std::path::PathBuf)> = projects
            .iter()
            .filter(|p| truthy(p.get("git")))
            .filter_map(|p| {
                let c = xenonet_adapter::repo::checkouts().open(std::path::Path::new(s(p, "path")?))?;
                Some((s(p, "key")?.to_string(), (c.watch, c.config)))
            })
            .collect();
        let mut have = lock(&self.repo_watches);
        // The watcher follows by itself (`Live::watch_many`): on a Mac a
        // change to what it watches can take seconds, which a refresh
        // doesn't wait for.
        let removes: Vec<String> = have.keys().filter(|k| !want.contains_key(*k)).map(|k| format!("{REPO_WATCH}{k}")).collect();
        let adds: Vec<(String, Vec<WatchSpec>)> = want.iter().filter(|(k, w)| have.get(*k) != Some(*w)).map(|(k, w)| (format!("{REPO_WATCH}{k}"), w.0.clone())).collect();
        if !removes.is_empty() || !adds.is_empty() {
            self.live.watch_many(&removes, adds);
        }
        *have = want;
    }

    // What another owner's watch heard: a repo's (its status read again,
    // and its identity when its config changed), the wiki's, or an
    // observed reader's (the map made again).
    fn other(&self, key: &str, paths: &[std::path::PathBuf], whole: bool) {
        if let Some(k) = key.strip_prefix(REPO_WATCH) {
            let config = whole || lock(&self.repo_watches).get(k).is_some_and(|(_, c)| paths.iter().any(|p| p == c));
            let Some(me) = self.arc() else { return };
            let k = k.to_string();
            tokio::spawn(async move { me.repo_changed(&k, config).await });
        } else if key == WIKI_WATCH {
            self.refresh_in(Duration::from_millis(WIKI_SETTLE_MS));
        } else if key.starts_with(OBSERVED_WATCH) {
            // A harness that writes its records as it works is read as a
            // working session's lines are.
            self.refresh_in(Duration::from_millis(LINES_SETTLE_MS));
        }
    }

    // Watches just made miss what came before them. A repo's status and
    // identity are read again. The wiki, the observed readers and the cells'
    // runs are read with the whole map, every app's sessions listed too, so
    // the map is made again only when something of theirs has changed since
    // the start.
    fn missed(&self, owners: Vec<(String, Vec<WatchSpec>)>) {
        let Some(me) = self.arc() else { return };
        let (repos, others): (Vec<_>, Vec<_>) = owners.into_iter().partition(|(k, _)| k.starts_with(REPO_WATCH));
        tokio::spawn(async move {
            let since = me.made;
            if crate::runtime::util::blocking(move || others.iter().flat_map(|(_, specs)| specs).any(|w| changed_since(w, &w.root, since))).await {
                me.refresh_in(Duration::ZERO);
            }
            if !repos.is_empty() {
                me.refresh_repos().await;
            }
        });
    }

    // A repo read again, and the map made again when that changed it.
    async fn repo_changed(&self, key: &str, config: bool) {
        let mut changed = self.repos.changed(key, config).await;
        if config {
            if let Some(w) = &self.identities {
                let projects = lock(&self.inner).map.projects.clone();
                changed |= w.refresh_repos(&projects).await;
            }
        }
        if changed {
            self.refresh_in(Duration::ZERO);
        }
    }

    // A repo whose sessions work: its status read again shortly, once for
    // all the edits made meanwhile.
    fn repo_soon(&self, key: &str) {
        if !self.repos.knows(key) || !lock(&self.repo_pending).insert(key.to_string()) {
            return;
        }
        let Some(me) = self.arc() else { return };
        let key = key.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(REPO_SETTLE_MS)).await;
            lock(&me.repo_pending).remove(&key);
            me.repo_changed(&key, false).await;
        });
    }

    /// Each repo's status, by project key, as the last pass read it.
    pub fn repo_status(&self) -> Vec<(String, Value)> {
        self.repos.status()
    }

    // ---------- live ----------

    /// The tailer's snapshot as the page gets it.
    pub fn snapshot(&self) -> Value {
        let mut snap = self.live.snapshot();
        let acks = self.store.acks();
        let signed_in = lock(&self.inner).memory.signed_in();
        let hidden = self.cfg.hidden();
        let g = lock(&self.inner);
        let nodes = g.map.graph.as_ref().map_or(&[][..], |gr| items(gr.get("nodes")));
        let mut node = |id: &str| g.map.index.get(id).and_then(|&i| nodes.get(i)).cloned();
        // OpenCode sessions whose plugin speaks for them (working, waiting
        // on a permission) are live sessions like the tailer's.
        let extra = lock(&self.opencode).snapshot(self.now(), &|id| g.map.index.contains_key(id));
        if let Some(Value::Array(list)) = snap.get_mut("sessions") {
            list.extend(extra);
        }
        decide::live_snapshot(snap, &hidden, &acks, signed_in.as_ref(), &mut node)
    }

    // Snapshots go out at most every LIVE_THROTTLE_MS.
    fn queue_live(&self) {
        if self.live_queued.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(me) = self.arc() else { return };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(LIVE_THROTTLE_MS)).await;
            me.live_queued.store(false, Ordering::SeqCst);
            let snap = me.snapshot();
            me.emit("live", snap);
        });
    }

    // When an agent ends a turn in a repo with uncommitted work, nudge (at
    // most every 30 minutes a project). Not a turn you stopped.
    fn maybe_ship_it(&self, ev: &Value) {
        if s(ev, "kind") != Some("turn-end") || truthy(get(ev, "interrupted")) {
            return;
        }
        let home = self.home(s(ev, "sessionId").unwrap_or_default());
        let node = home.as_deref().and_then(|h| self.node_of(h));
        let nudge = {
            let mut g = lock(&self.inner);
            let target = match (&home, &node) {
                (Some(h), Some(n)) if truthy(n.get("repo")) => Some((h.as_str(), n.get("name").cloned().unwrap_or(Value::Null), n.get("repo").cloned().unwrap_or(Value::Null))),
                _ => None,
            };
            g.memory.ship_it(ev, target.as_ref().map(|(h, n, r)| (*h, n, r)), self.now())
        };
        if let Some(n) = nudge {
            self.emit("activity", n);
        }
    }

    fn heard(&self, events: Vec<Event>) {
        let listening = self.listening.load(Ordering::SeqCst);
        for e in events {
            match e {
                // Refusals, from history as it's read too.
                Event::Refusal(v) => self.emit("refusal", v),
                Event::Activity(v) if listening => {
                    self.emit("activity", v.clone());
                    self.maybe_ship_it(&v);
                    self.queue_live();
                    // What the map shows of a working session (when it was
                    // last written, its title) follows its lines, and its
                    // repo's status its edits.
                    self.refresh_in(Duration::from_millis(LINES_SETTLE_MS));
                    let home = self.home(s(&v, "sessionId").unwrap_or_default());
                    let key = home.and_then(|h| self.node_of(&h)).filter(|n| s(n, "kind") == Some("project")).and_then(|n| s(&n, "key").map(String::from));
                    if let Some(key) = key {
                        self.repo_soon(&key);
                    }
                }
                Event::Tokens(v) if listening => self.emit("tokens", v),
                // A brand-new transcript means a new session, and a record
                // that changed or a session gone change the map: it's made
                // again, a moment later.
                Event::NewFile(_) | Event::Changed { .. } if listening => self.refresh_in(Duration::from_millis(SETTLE_MS)),
                Event::Watched(owners) if listening => self.missed(owners),
                // The reconcile read what the watcher missed: the repos'
                // status and identities are read again too.
                Event::Reconciled { app: None, .. } if listening => {
                    self.refresh_in(Duration::ZERO);
                    if let Some(me) = self.arc() {
                        tokio::spawn(async move { me.refresh_repos().await });
                    }
                }
                Event::Reconciled { .. } if listening => self.refresh_in(Duration::ZERO),
                Event::Other { key, paths, reconcile } if listening => self.other(&key, &paths, reconcile.is_some()),
                _ => {}
            }
        }
    }

    /// Starts reading: the transcripts' history, then the first refresh,
    /// and the timers that keep the map current.
    pub async fn begin(&self) -> Result<(), String> {
        let Some(me) = self.arc() else { return Err("XenoNet is stopping".into()) };
        let weak = self.me.clone();
        self.live.listen(Arc::new(move |events| {
            if let Some(s) = weak.upgrade() {
                s.heard(events);
            }
        }));
        let watches = std::mem::take(&mut *lock(&self.watches));
        self.live.start(watches).await;
        self.listening.store(true, Ordering::SeqCst);
        let mut tasks = Vec::new();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        *lock(&self.refresher) = Some(tx);
        tasks.push(tokio::spawn(refresher(self.me.clone(), rx)));
        if let Some(demo) = self.demo().cloned() {
            tasks.push(tokio::spawn(async move {
                let mut every = tokio::time::interval(Duration::from_millis(DEMO_STEP_MS));
                every.tick().await;
                let mut k = 0usize;
                loop {
                    every.tick().await;
                    let d = demo.clone();
                    crate::runtime::util::blocking(move || d.step(k)).await;
                    k += 1;
                }
            }));
        }
        // The first map reads every repo's status and git identity before
        // it goes out, so it goes out whole: from then on a repo's watch
        // says when to read it again.
        let root = self.projects_dir();
        lock(&self.inner).repo_pass_for = path_key(&root);
        let _ = self.refresh_map().await;
        let m = me.clone();
        tasks.push(tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(HEARTBEAT_MS));
            every.tick().await;
            loop {
                every.tick().await;
                let snap = m.snapshot();
                m.emit("live", snap);
            }
        }));
        // A change in the wiki's folder makes the map again, once its
        // writes settle; one in what an observed reader reads, a moment
        // later.
        let mut others: Vec<(String, Vec<WatchSpec>)> = Vec::new();
        if let Some(dir) = self.cfg.wiki_dir.clone() {
            others.push((WIKI_WATCH.into(), vec![WatchSpec::tree("wiki", dir, &[])]));
        }
        others.extend(self.observed.iter().map(|o| (format!("{OBSERVED_WATCH}{}", o.source), o.watch())));
        // A run in a cell moving from running to finished makes the map again.
        others.push((format!("{OBSERVED_WATCH}cell-runs"), vec![WatchSpec::tree("cell-runs", crate::runtime::cell_runs::dir(&self.cfg.state_dir), &["*/record.json"])]));
        self.live.watch_many(&[], others);
        // Build the search index in the background, then keep it current.
        let search = self.search.clone();
        tasks.push(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let mut every = tokio::time::interval(Duration::from_secs(60));
            loop {
                every.tick().await;
                search.index().await;
            }
        }));
        lock(&self.tasks).extend(tasks);
        Ok(())
    }

    /// Asks for the map to be made again within `within`: asks that come
    /// together make one map, the soonest one's. Nothing before `begin`.
    pub fn refresh_in(&self, within: Duration) {
        self.ask_refresher(Ask::Within(within));
    }

    fn ask_refresher(&self, ask: Ask) {
        if let Some(tx) = lock(&self.refresher).as_ref() {
            let _ = tx.send(ask);
        }
    }

    pub fn end(&self) {
        *lock(&self.refresher) = None;
        for t in lock(&self.tasks).drain(..) {
            t.abort();
        }
        self.live.stop();
        for (_, l) in &self.listers {
            l.stop();
        }
        self.search.close();
    }

    // ---------- the folders she named for an app ----------

    /// The folders she names for an app, in place of those before: saved, then
    /// read.
    async fn name_folders(&self, app: Value, roots: Value) -> R<Value> {
        let app = app.as_str().unwrap_or_default().to_string();
        let Some(p) = xenonet_adapter::platforms().get(&app).filter(|p| p.root_paths("/").is_some()) else {
            return Err(status(400, format!("{app} keeps one folder, so there is nothing to name")));
        };
        let _one = self.naming.lock().await;
        let mut all = self.store.app_roots();
        let saved = all.get(&app).cloned().unwrap_or_default();
        let mut out: Vec<String> = Vec::new();
        for r in roots.as_array().into_iter().flatten() {
            // One saved already stays or goes as she says, whatever is on
            // the disk now: refused for being gone, it would keep every
            // other folder in the list too.
            if let Some(r) = r.as_str().filter(|r| saved.iter().any(|s| s == r)) {
                if !out.iter().any(|o| o == r) {
                    out.push(r.to_string());
                }
                continue;
            }
            let v = workspace::validate(Some(r), &self.cfg.home_dir, &self.cfg.platform);
            if v["ok"] != true {
                return Err(status(400, v["error"].as_str().unwrap_or("That folder can't be read").to_string()));
            }
            let path = v["path"].as_str().unwrap_or_default().to_string();
            if p.root_paths(&path).is_some_and(|l| l.folder == self.cfg.folder(&app)) {
                return Err(status(400, format!("That is {}'s own folder, which is always read", p.app().name)));
            }
            if !out.contains(&path) {
                out.push(path);
            }
        }
        if out.is_empty() {
            all.remove(&app);
        } else {
            all.insert(app, out);
        }
        self.store.set_app_roots(&all).map_err(err)?;
        self.read_named(p, &all).await;
        self.app_roots()
    }

    /// Reads the folders she named (`named`, by app; `p`'s changed) from now
    /// on: what is read of an app's folder starts for a new one and ends for
    /// one taken away, and goes on as it was for the rest. The folders are
    /// saved by now, so nothing here fails the change: what can't be read is
    /// said where it's read.
    async fn read_named(&self, p: &Arc<dyn Platform>, named: &std::collections::BTreeMap<String, Vec<String>>) {
        let Some(me) = self.arc() else { return };
        let (before, dirs_before) = (self.cfg.roots(p.id()), all_transcript_dirs(&self.cfg, p.id()));
        // A turn for a session of a folder taken away is refused from here
        // on (`app_account_roots`), before anything else is let go.
        self.cfg.name_roots(named);
        if self.cfg.roots(p.id()) == before {
            return;
        }
        let dirs = transcripts_by_app(&self.cfg);
        let now = all_transcript_dirs(&self.cfg, p.id());
        let gone: Vec<String> = dirs_before.into_iter().filter(|d| !now.contains(d)).collect();
        if let Some(w) = &self.identities {
            w.read_from(signin_files(&self.cfg), owners(&self.cfg));
        }
        let mut ended = Parts::new();
        if let Some(l) = self.lister(p.id()) {
            let have = l.parts();
            let parts = listers_of(&self.cfg, &**p, &self.lister_version, &have);
            ended = have.into_iter().filter(|(r, _)| !parts.iter().any(|(q, _)| q == r)).collect();
            l.set(parts);
        }
        // After the listers are the new ones: what is asked from here on is
        // of these folders.
        if let Some(g) = self.gathers.iter().find(|g| g.app.id == p.id()) {
            g.listing.moved();
        }
        self.stats.read_from(dirs.clone());
        self.live.usage_roots(&usage_dirs(&self.cfg));
        let watch = (p.clone(), watch_of(&self.cfg, &**p, &self.lister_version));
        // The new folders' transcripts are read, and the index is written.
        crate::runtime::util::blocking(move || {
            me.live.read_from(&tailed_dirs(&me.cfg), &gone, watch);
            if let Err(e) = me.search.read_from(&searched_dirs(&dirs), &gone) {
                log("warn", "search.roots", &format!("what search holds of a folder taken away stays: {e}"));
            }
        })
        .await;
        // A refresh that fails says so itself.
        let _ = self.after_change().await;
        // A lister let go is stopped once no refresh that began with it runs:
        // asked again, Codex's would start its app server again. A list that
        // is late still runs, and asks none that was let go (`Rooted`).
        for (_, l) in ended {
            l.stop();
        }
        if self.listening.load(Ordering::SeqCst) {
            let search = self.search.clone();
            lock(&self.tasks).push(tokio::spawn(async move { search.index().await }));
        }
    }

    // ---------- the projects folder ----------

    async fn detection(&self) -> Result<Value, CoreError> {
        let root = self.projects_dir();
        let codex = self.store.codex_picks(path_key(&root).as_deref());
        let current = match &codex {
            Some(_) => Some(json!(self.outline(&root).await?.1)),
            None => None,
        };
        let scan = lock(&self.inner).map.scan.clone();
        Ok(decide::project_detection(&root, scan.as_ref(), &self.store.project_rules(), codex.as_ref(), current.as_ref()))
    }

    // What Codex would be sent: the folders as XenoNet reads them on its
    // own rules and yours, without Codex's earlier picks.
    async fn outline(&self, root: &str) -> Result<(Vec<Value>, String), CoreError> {
        let dirs = lock(&self.inner).map.session_dirs.clone();
        let found = self.projects_scan.scan(root, dirs, self.project_rules(false, root), self.cfg.project_limits.clone(), true, None).await.map_err(err)?;
        let outline = classify::outline_folders(&found.folders);
        let fp = classify::fingerprint(&outline);
        Ok((outline, fp))
    }

    async fn after_change(&self) -> R<()> {
        self.refresh_after().await.map(|_| ()).map_err(err)
    }

    // ---------- transcripts ----------

    async fn transcript(&self, node: &Value, cursor: Option<&str>, limit: f64) -> Result<Value, String> {
        let raw = s(node, "rawId").unwrap_or_default().to_string();
        match &self.readers {
            Readers::Demo(d) => d.transcript(&raw),
            // A session of an app XenoNet doesn't tail isn't read as Claude
            // Code's.
            Readers::Real => {
                let Some(app) = tailed_or_text(s(node, "app"), None) else { return Err(untailed(s(node, "app").unwrap_or_default())) };
                let Some(l) = self.lister(app) else { return Err(format!("XenoNet doesn't read {app}'s transcripts")) };
                let (vendor, stats, cursor) = (self.vendor.clone(), self.stats.clone(), cursor.map(str::to_string));
                let id = s(node, "id").unwrap_or_default().to_string();
                crate::runtime::util::blocking(move || {
                    // The session's files as the map finds them, for a
                    // reader that falls back to them (a Codex rollout).
                    let files = || stats.files(&id).into_iter().map(|(f, _)| f).collect();
                    l.transcript(&*vendor, &raw, cursor.as_deref(), limit, &files)
                })
                .await
            }
        }
    }

    fn day(&self) -> Value {
        let history = self.live.history();
        let live = self.snapshot();
        let repos: Vec<Value> = {
            let projects = lock(&self.inner).map.projects.clone();
            projects
                .iter()
                .filter_map(|p| {
                    let key = p.get("key").map(display)?;
                    let st = self.repos.status_of(&key).filter(|st| truthy(st.get("dirty")))?;
                    let mut m = Map::new();
                    m.insert("name".into(), p.get("name").cloned().unwrap_or(Value::Null));
                    for (k, v) in st.as_object().into_iter().flatten() {
                        m.insert(k.clone(), v.clone());
                    }
                    Some(Value::Object(m))
                })
                .collect()
        };
        let mut title = |id: &Value| Ok::<Value, Infallible>(self.title(id));
        let mut home = |id: &Value| Ok::<Value, Infallible>(id.as_str().and_then(|i| self.home(i)).map_or(Value::Null, Value::String));
        let mut name = |id: &Value| {
            Ok::<Value, Infallible>(id.as_str().and_then(|i| self.node_of(i)).and_then(|n| n.get("name").cloned().filter(|v| !v.is_null())).unwrap_or_else(|| id.clone()))
        };
        let hooks = digest::DayHooks { title_of: Some(&mut title), home_of: Some(&mut home), name_of: Some(&mut name) };
        match digest::day_log(&history, self.now(), hooks, Some(&live), &repos) {
            Ok(v) => v,
            Err(never) => match never {},
        }
    }

    fn salt(&self) -> String {
        redact::poster_salt(Some(&self.cfg.state_dir)).unwrap_or_default()
    }

    /// The live state's own simulations (the simulate route's).
    fn simulate_live(&self, kind: &str, a: Option<String>, b: Option<String>) -> Option<Value> {
        use xenonet_sources::live::telemetry::MapOp;
        let now = self.now();
        let (mut a, mut b) = (a, b);
        // Without sessions named, the most recently active ones on the map.
        if kind != "clear" && (a.is_none() || (kind == "collision" && b.is_none())) {
            let mut recent: Vec<(String, f64)> = self.live.ids().into_iter().filter(|(id, _)| self.has(id)).map(|(id, at)| (id, at.as_f64().unwrap_or(0.0))).collect();
            recent.sort_by(|x, y| y.1.total_cmp(&x.1));
            if a.is_none() {
                a = recent.first().map(|r| r.0.clone());
            }
            if b.is_none() {
                b = recent.iter().find(|r| Some(&r.0) != a.as_ref()).map(|r| r.0.clone());
            }
        }
        let mut t = lock(&self.live.telemetry);
        let ia = a.as_deref().and_then(|x| t.find(x));
        let ib = b.as_deref().and_then(|x| t.find(x));
        let mut acts: Vec<(String, Fields)> = Vec::new();
        let f = |pairs: Vec<(&str, Value)>| pairs.into_iter().map(|(k, v)| (k.to_string(), Some(v))).collect::<Vec<_>>();
        match kind {
            "needs-you" => {
                let i = ia?;
                let text = "Should I run the migration against the shared staging database, or only the local fixture?";
                let s = t.at_mut(i);
                s.set("question", Some(json!({ "callId": "sim-q", "text": text, "ts": num(now) })));
                s.map_op("inflight", MapOp::Set(Some(json!("sim-q")), Some(json!({ "name": "AskUserQuestion", "ts": num(now) }))));
                s.set("lastEventAt", Some(num(now)));
                acts.push((a.clone().unwrap_or_default(), f(vec![("kind", json!("needs-you")), ("detail", json!(text)), ("ts", num(now))])));
            }
            "collision" => {
                let (i, j) = (ia?, ib?);
                let file = std::path::Path::new(&self.projects_dir()).join("ledger").join("scripts").join("local-dev").join("app.ps1").to_string_lossy().into_owned();
                let _ = t.at_mut(i).add_edits(&[json!({ "path": file, "kind": "edit", "diff": "- $port = 3000\n+ $port = 3030\n  Start-Process node" })], now - 90e3);
                let _ = t
                    .at_mut(j)
                    .add_edits(&[json!({ "path": file, "kind": "update", "diff": "@@ -12,3 +12,4 @@\n-$port = 3000\n+$port = 3100\n+$env:NODE_ENV = 'development'" })], now - 20e3);
                t.at_mut(i).map_op("files", MapOp::Set(Some(json!(file)), Some(num(now - 90e3))));
                t.at_mut(j).map_op("files", MapOp::Set(Some(json!(file)), Some(num(now - 20e3))));
            }
            "stuck" => {
                let s = t.at_mut(ia?);
                s.reset_stall();
                s.set("question", Some(Value::Null));
                s.set("hookNeed", Some(Value::Null));
                s.map_op("inflight", MapOp::Clear);
                s.set("turn", Some(json!({ "active": true, "startedAt": num(now - 120e3) })));
                s.set("errorStreak", Some(json!(4)));
                s.set("lastErrorAt", Some(num(now)));
                s.set("errorSince", Some(num(now - 20e3)));
                for i in 0..4 {
                    s.push_tool(&json!({ "key": "shell|npm run db:push", "label": "npm run db:push", "loopable": true, "ok": false, "ts": num(now - f64::from(4 - i) * 5e3) }));
                }
                s.set("lastEventAt", Some(num(now)));
            }
            "turn-end" => {
                ia?;
                acts.push((a.clone().unwrap_or_default(), f(vec![("kind", json!("turn-end")), ("duration", json!(42000)), ("ts", num(now))])));
            }
            "wiki-write" => {
                ia?;
                // A note logged through the server that owns the map's
                // wiki: Xenolith's context_log, or wiki_log for a wiki from
                // before it.
                let server = self.cfg.wiki_server.as_str().unwrap_or("xenolith").to_string();
                let tool = if server == "agent-wiki" { "wiki_log" } else { "context_log" };
                acts.push((
                    a.clone().unwrap_or_default(),
                    f(vec![
                        ("kind", json!("tool")),
                        ("tool", json!(format!("mcp__{server}__{tool}"))),
                        ("category", json!("mcp")),
                        ("detail", json!(format!("{server}.{tool}"))),
                        ("server", json!(server)),
                        ("pages", json!(["xenonet", "ledger"])),
                        ("files", json!([])),
                        ("ts", num(now)),
                    ]),
                ));
            }
            "clear" => {
                for id in t.ids() {
                    let Some(i) = t.find(&id) else { continue };
                    let s = t.at_mut(i);
                    let q = s.get("question").flatten();
                    if q.as_ref().and_then(|q| q.get("callId")).and_then(Value::as_str) == Some("sim-q") {
                        s.set("question", Some(Value::Null));
                        s.map_op("inflight", MapOp::Delete(Some(json!("sim-q"))));
                    }
                    s.set("errorStreak", Some(json!(0)));
                    let tools: Vec<Value> = items(s.get("recentTools").flatten().as_ref()).iter().filter(|x| s_of(x, "key") != Some("shell|npm run db:push")).cloned().collect();
                    s.set("recentTools", Some(Value::Array(tools)));
                    if let Some(Some(Value::Array(edits))) = s.map_op("edits", MapOp::Entries) {
                        for kv in edits {
                            let k = kv.get(0).cloned().unwrap_or(Value::Null);
                            if k.as_str().is_some_and(|p| p.replace('\\', "/").ends_with("local-dev/app.ps1")) {
                                s.map_op("edits", MapOp::Delete(Some(k)));
                            }
                        }
                    }
                }
            }
            _ => return None,
        }
        drop(t);
        for (id, ev) in acts {
            self.live.activity(&id, ev);
        }
        let mut out = json!({ "ok": true, "kind": kind });
        if kind != "clear" {
            out["a"] = a.map_or(Value::Null, Value::String);
        }
        if kind == "collision" {
            out["b"] = b.map_or(Value::Null, Value::String);
        }
        Some(out)
    }
}

// Whether something `spec` watches under `dir` was written since `since`: one
// of its files, or a folder, which a file taken away or put in place changes.
fn changed_since(spec: &WatchSpec, dir: &std::path::Path, since: SystemTime) -> bool {
    let newer = |m: std::io::Result<std::fs::Metadata>| m.and_then(|m| m.modified()).is_ok_and(|at| at >= since);
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    if spec.recursive && newer(std::fs::metadata(dir)) {
        return true;
    }
    entries.flatten().any(|e| {
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            return spec.recursive && changed_since(spec, &path, since);
        }
        spec.matches(&path) && newer(std::fs::metadata(&path))
    })
}

// What the refresher is asked: the map within a while, or at once because
// an app's late list of its sessions came (`Listing::ask`).
enum Ask {
    Within(Duration),
    Late,
}

// Makes the map again when asked (`MapState::refresh_in`): the first ask
// sets when, a later one may make it sooner, and asks made while the map
// is being made, by it or by anyone else, wait for the next. A late list
// may be from before the change another ask is for, so the refresh that
// takes it leaves that ask its own, which lists the sessions again.
async fn refresher(me: Weak<MapState>, mut asks: tokio::sync::mpsc::UnboundedReceiver<Ask>) {
    let mut due: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)), if due.is_some() => due = None,
            ask = asks.recv() => match ask {
                Some(Ask::Within(d)) => {
                    let at = tokio::time::Instant::now() + d;
                    due = Some(due.map_or(at, |was| was.min(at)));
                    continue;
                }
                Some(Ask::Late) => {}
                None => return,
            },
        }
        let Some(m) = me.upgrade() else { return };
        let _ = m.refresh_after().await;
    }
}

// What the assistant says of a reader's source: its gatherer's health and the live tailer's.
fn source_of(g: &Value, l: &Value, t: f64) -> Value {
    let state = s(g, "state").unwrap_or("idle");
    let last_ok = g.get("lastOk").and_then(Value::as_f64);
    let Some(last_ok) = last_ok.filter(|_| state != "idle") else { return json!({ "state": "unavailable", "observedAt": null, "coverage": "unknown", "reason": "not_started" }) };
    if state == "failed" || state == "stopped" {
        return json!({ "state": "unavailable", "observedAt": num(last_ok), "coverage": "unknown", "reason": if state == "stopped" { "stopped" } else { "read_failed" } });
    }
    let tailing = s(l, "state") == Some("running");
    let degraded = state == "degraded" || !tailing;
    let live_at = if tailing { Some(t) } else { l.get("lastOk").and_then(Value::as_f64) };
    let observed = live_at.map_or(last_ok, |at| last_ok.min(at));
    json!({ "state": if degraded { "degraded" } else { "ready" }, "observedAt": num(observed), "coverage": if degraded { "partial" } else { "complete" }, "reason": if degraded { "read_failed" } else { "ok" } })
}

fn s_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

#[async_trait]
impl State for MapState {
    fn sources(&self) -> R<Value> {
        Ok(lock(&self.inner).map.sources.clone())
    }
    fn blocks(&self) -> R<Value> {
        Ok(Value::Array(
            self.blocks
                .health()
                .into_iter()
                .map(|mut h| {
                    if let Some(m) = h.as_object_mut() {
                        m.shift_remove("budget");
                    }
                    h
                })
                .collect(),
        ))
    }
    fn graph(&self) -> R<Option<Value>> {
        Ok(lock(&self.inner).map.graph.clone())
    }
    async fn refresh(&self) -> R<Value> {
        self.refresh_map().await.map_err(err)
    }
    fn live_snapshot(&self) -> R<Value> {
        Ok(self.snapshot())
    }
    fn history_since(&self, since: f64) -> R<Value> {
        Ok(self.live.history_since(since))
    }
    async fn search_transcripts(&self, q: &str) -> R<Value> {
        let (last, indexing) = {
            let st = lock(&self.search.status);
            (st.last_index_at, st.indexing)
        };
        if self.now() - last > 15000.0 && !indexing {
            self.search.index().await;
        }
        let hits = self.search.search(q, 30.0).await.map_err(err)?;
        Ok(Value::Array(
            hits.into_iter()
                .map(|mut r| {
                    let id = r.get("sessionId").cloned().unwrap_or(Value::Null);
                    r["inGraph"] = json!(id.as_str().is_some_and(|i| self.has(i)));
                    r["title"] = self.title(&id);
                    r
                })
                .collect(),
        ))
    }
    fn search_status(&self) -> R<Value> {
        Ok(self.search.status_json())
    }
    fn node(&self, id: &str) -> R<Option<Value>> {
        Ok(self.node_of(id))
    }
    fn nodes(&self) -> R<Vec<Value>> {
        Ok(self.all_nodes())
    }
    fn home_of(&self, id: &str) -> R<Value> {
        Ok(self.home(id).map_or(Value::Null, Value::String))
    }
    fn title_of(&self, id: Option<&str>) -> R<Value> {
        Ok(self.title(&id.map_or(Value::Null, |i| json!(i))))
    }
    fn collision_diffs(&self, a: Option<&str>, b: Option<&str>) -> R<Value> {
        Ok(self.live.collision_diffs(a.unwrap_or("undefined"), b.unwrap_or("undefined")))
    }
    async fn handoff(&self, node: Option<&str>, target: &str) -> R<Value> {
        let n = node.and_then(|id| self.node_of(id)).filter(|n| s(n, "kind") == Some("session")).ok_or_else(|| err("unknown session"))?;
        let id = s(&n, "id").unwrap_or_default().to_string();
        let mut notes = self.live.session_notes(&id);
        if notes.is_null() {
            notes = json!({ "prompts": [], "messages": [], "files": [], "edits": [] });
        }
        // A session of an app XenoNet doesn't read the transcripts of is
        // handed off with what the tailer saw of it.
        let app = if matches!(self.readers, Readers::Demo(_)) { s(&n, "app") } else { tailed_or_text(s(&n, "app"), None) };
        if let Some(app) = app.filter(|_| decide::handoff_needs_transcript(&notes)) {
            let limit = xenonet_adapter::apps::app(app).map_or_else(|| xenonet_adapter::apps::Handoff::default().entries, |a| a.handoff.entries);
            let page = self.transcript(&n, None, limit).await.map_err(err)?;
            notes = decide::handoff_notes(&notes, Some(&page));
        }
        let folder = n.get("worktree").filter(|w| truthy(Some(w))).or_else(|| n.get("cwd").filter(|c| truthy(Some(c)))).cloned().unwrap_or(Value::Null);
        Ok(json!({ "brief": digest::handoff_brief(&n, &notes, Some(target)), "folder": folder }))
    }
    fn digest(&self, since: f64) -> R<Value> {
        let events = self.live.history_since(since);
        let live = self.snapshot();
        let mut title = |id: &Value| Ok::<Value, Infallible>(self.title(id));
        match digest::summarize(items(Some(&events)), since, self.now(), &mut title, Some(&live)) {
            Ok(v) => Ok(v),
            Err(never) => match never {},
        }
    }
    fn day_log(&self) -> R<Value> {
        Ok(self.day())
    }
    fn constellation(&self, names: bool) -> R<Value> {
        let day = self.day();
        Ok(redact::constellation_of(Some(&day), &self.salt(), self.now(), names, &self.all_nodes()))
    }
    fn export_labels(&self) -> R<Value> {
        let day = self.day();
        Ok(redact::labels_of(&self.all_nodes(), Some(&day), &self.salt(), self.now()))
    }
    async fn narrate(&self, kind: &str, since: f64, leave_out: &[String]) -> R<Value> {
        if self.cfg.demo {
            return Ok(json!(crate::runtime::demo::narration()));
        }
        // What is read out to Codex, which can read the whole disk, has none
        // of the sessions a guest network reached.
        let without = |mut d: Value| {
            if let Some(list) = d.get_mut("sessions").and_then(Value::as_array_mut) {
                list.retain(|s| !s.get("id").and_then(Value::as_str).is_some_and(|id| leave_out.iter().any(|l| l == id)));
            }
            d
        };
        let text =
            if kind == "day" { digest::summary_text(&without(self.day()), "Today so far") } else { digest::summary_text(&without(self.digest(since)?), "While the user was away") };
        crate::runtime::narrate::ask_codex(&self.cfg.sorter_program(), &digest::narrate_prompt(&text), None, &self.cfg.codex_home).await.map(Value::String).map_err(err)
    }
    async fn project_detection(&self) -> R<Value> {
        self.detection().await
    }
    async fn set_project_rule(&self, dir: Value, as_: Value) -> R<Value> {
        let full = xenonet_os::paths::resolve(&match &dir {
            Value::Null => String::new(),
            v => display(v),
        });
        let is_dir = truthy(Some(&as_)) && std::fs::metadata(&full).is_ok_and(|m| m.is_dir());
        if let Some(problem) = decide::rule_problem(Some(&as_), &full, &self.projects_dir(), is_dir) {
            return Err(err(problem));
        }
        let key = path_key(&full).unwrap_or_default();
        self.store.set_project_rule(&key, truthy(Some(&as_)).then(|| json!({ "path": full, "as": as_, "at": num(self.now()) })));
        self.after_change().await?;
        self.detection().await
    }
    async fn clear_project_rules(&self, all: bool) -> R<Value> {
        let key = path_key(&self.projects_dir());
        self.store.clear_project_rules(if all { None } else { key.as_deref() });
        self.after_change().await?;
        self.detection().await
    }
    async fn rescan_projects(&self) -> R<Value> {
        self.projects_scan.forget();
        self.after_change().await?;
        self.detection().await
    }
    async fn codex_outline(&self) -> R<Value> {
        let (outline, fp) = self.outline(&self.projects_dir()).await?;
        Ok(json!({ "outline": outline, "fingerprint": fp }))
    }
    async fn ask_codex_about_projects(&self, expected: Value, decider: bool) -> R<Value> {
        let root = self.projects_dir();
        let (outline, fp) = self.outline(&root).await?;
        if truthy(Some(&expected)) && expected != json!(fp) {
            return Err(status(409, "The folders changed since you looked. Look again before sending."));
        }
        let started = self.now();
        let picks = if self.cfg.demo {
            crate::runtime::demo::picks(&Value::Array(outline.clone()))
        } else if decider {
            match self.decider_picks(&outline).await {
                Ok(p) => p,
                Err(e) if e.is_pending() => return Err(e),
                Err(e) => return Err(status(if e.status == Some(409) { 409 } else { 502 }, format!("The decision model couldn't sort the folders: {}", e.message))),
            }
        } else {
            match crate::runtime::narrate::ask_codex(&self.cfg.sorter_program(), &classify::picks_prompt(&outline), Some(classify::picks_schema()), &self.cfg.codex_home)
                .await
                .and_then(|text| classify::parse_picks(&text, &outline))
            {
                Ok(p) => Value::Array(p),
                Err(e) => return Err(status(502, format!("Codex couldn't sort the folders: {e}"))),
            }
        };
        // Who sorted them: Codex, or the decision model by its name.
        let by = match (decider, self.decider.get()) {
            (true, Some(d)) => d.status().await.ok().and_then(|s| s.get("model").cloned()).unwrap_or(Value::Null),
            (true, None) => Value::Null,
            (false, _) => json!(xenonet_adapter::apps::sorter().map(|a| a.id.as_str())),
        };
        let at = self.now();
        self.store
            .set_codex_picks(
                path_key(&root).as_deref(),
                Some(json!({ "ranAt": num(at), "ms": num(at - started), "fingerprint": fp, "sent": outline.len(), "picks": picks, "by": by })),
            )
            .map_err(err)?;
        self.after_change().await?;
        self.detection().await
    }
    async fn forget_codex_picks(&self) -> R<Value> {
        self.store.set_codex_picks(path_key(&self.projects_dir()).as_deref(), None).map_err(err)?;
        self.after_change().await?;
        self.detection().await
    }
    fn identity_detection(&self) -> R<Value> {
        let (at, ids) = {
            let g = lock(&self.inner);
            let gr = g.map.graph.as_ref();
            (gr.and_then(|gr| gr.get("generatedAt")).cloned(), gr.and_then(|gr| gr.get("identities")).cloned().unwrap_or_else(|| json!([])))
        };
        let saved = self.store.identities();
        let mut node = |id: &str| self.node_of(id);
        Ok(decide::identity_detection(self.identities.is_some(), at.as_ref(), Some(&ids), &saved, &mut node))
    }
    async fn name_identity(&self, id: Value, name: Value) -> R<Value> {
        let known = self.known(&id)?;
        self.store.set_identity_name(&known, decide::clean_identity_name(Some(&name)));
        self.after_change().await?;
        self.identity_detection()
    }
    async fn hide_identity(&self, id: Value, hidden: Value) -> R<Value> {
        let known = self.known(&id)?;
        self.store.set_identity_hidden(&known, truthy(Some(&hidden)));
        self.after_change().await?;
        self.identity_detection()
    }
    async fn pin_identity(&self, node: Value, identity: Value) -> R<Value> {
        let id = match &node {
            Value::String(s) => s.clone(),
            Value::Null => "null".into(),
            v => display(v),
        };
        let kind = match self.node_of(&id) {
            Some(n) => n.get("kind").and_then(Value::as_str).map(str::to_string),
            None => self.store.identities().get("pins").and_then(|p| p.get(&id)).filter(|p| truthy(Some(p))).map(|_| "pinned".to_string()),
        };
        if let Some(problem) = decide::pin_problem(kind.as_deref()) {
            return Err(err(problem));
        }
        let to = if truthy(Some(&identity)) { Some(self.known(&identity)?) } else { None };
        self.store.set_identity_pin(&id, to);
        self.after_change().await?;
        self.identity_detection()
    }
    async fn set_identity_rule(&self, project: Value, rule: Value) -> R<Value> {
        let id = project.as_str().unwrap_or_default().to_string();
        match self.node_of(&id) {
            Some(n) if n.get("kind").and_then(Value::as_str) == Some("project") => {}
            _ => return Err(err("Only a project has a rule")),
        }
        let rule = decide::clean_rule(&rule).map_err(err)?;
        self.store.set_identity_rule(&id, rule.as_ref());
        self.after_change().await?;
        self.identity_detection()
    }
    fn identity_project(&self, path: &str) -> R<Value> {
        let Some(want) = path_key(path) else { return Err(err("give a folder")) };
        // The project whose folder holds this one, the deepest of them.
        let found = self
            .all_nodes()
            .into_iter()
            .filter(|n| n.get("kind").and_then(Value::as_str) == Some("project"))
            .filter_map(|n| {
                let key = path_key(n.get("path").and_then(Value::as_str)?)?;
                xenonet_os::paths::is_under(&want, &key).then_some((key.len(), n))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, n)| n);
        let Some(node) = found else { return self.identity_project_kept(&want) };
        let id = node.get("id").cloned().unwrap_or(Value::Null);
        let saved =
            self.store.identities_strict().map_err(|why| err(format!("the rules XenoNet keeps couldn't be read ({why}), so whether a rule covers this folder is unreadable")))?;
        let rule = id.as_str().and_then(|i| saved.get("rules").and_then(|r| r.get(i)).cloned()).unwrap_or(Value::Null);
        Ok(json!({
            "project": { "id": id, "name": node.get("name").cloned().unwrap_or(Value::Null), "path": node.get("path").cloned().unwrap_or(Value::Null) },
            "rule": rule,
            "check": node.get("identityRule").cloned().unwrap_or(Value::Null),
        }))
    }
    async fn rescan_identities(&self) -> R<Value> {
        if let Some(w) = &self.identities {
            w.forget();
            let projects = lock(&self.inner).map.projects.clone();
            w.refresh_repos(&projects).await;
        }
        self.after_change().await?;
        self.identity_detection()
    }
    fn summary(&self) -> R<Value> {
        let snap = self.snapshot();
        let mut title = |id: &Value| self.title(id);
        let mut out = decide::summary(&snap, &mut title, &decide::url(&self.cfg.host, &self.cfg.port));
        // Projects whose identity rule doesn't match, once there are any.
        let warnings = {
            let g = lock(&self.inner);
            g.map.graph.as_ref().and_then(|gr| gr.get("nodes")).and_then(Value::as_array).map(|n| crate::identities::identity_warnings(n)).unwrap_or_default()
        };
        if !warnings.is_empty() {
            out["identityWarnings"] = Value::Array(warnings);
        }
        Ok(out)
    }
    async fn session_stats(&self, id: &str) -> R<Option<Value>> {
        self.stats.stats(id).await.map_err(err)
    }
    async fn read_transcript(&self, node: &Value, cursor: Option<&str>, limit: f64) -> R<Value> {
        // A session of an app XenoNet doesn't tail is refused, a 400.
        if matches!(self.readers, Readers::Real) && tailed_or_text(s(node, "app"), None).is_none() {
            return Err(status(400, untailed(s(node, "app").unwrap_or_default())));
        }
        self.transcript(node, cursor, limit).await.map_err(err)
    }
    async fn rename_session(&self, node: Value, title: Value) -> R<Value> {
        let n = node.as_str().and_then(|id| self.node_of(id));
        if !rename::renamable(n.as_ref()) {
            return Err(status(404, "XenoNet doesn't know that session"));
        }
        let n = n.unwrap_or(Value::Null);
        let name = rename::clean_title(title.as_str().unwrap_or(""));
        if name.is_empty() {
            return Err(status(400, "A session's name can't be empty"));
        }
        let id = s(&n, "id").unwrap_or_default().to_string();
        let mut saved = Vec::new();
        let mut note = Value::Null;
        match &self.readers {
            Readers::Demo(_) => {
                let mut g = lock(&self.inner);
                match g.demo_titles.iter_mut().find(|(k, _)| *k == id) {
                    Some(slot) => slot.1 = json!(name),
                    None => g.demo_titles.push((id.clone(), json!(name))),
                }
            }
            Readers::Real => {
                // renamable takes the sessions of the apps whose listers
                // rename (Claude Code's and Codex's).
                let app = s(&n, "app").unwrap_or_default();
                let l = self.lister(app).ok_or_else(|| err(format!("XenoNet can't rename {app}'s sessions")))?;
                let (vendor, node, title) = (self.vendor.clone(), n.clone(), name.clone());
                let done = crate::runtime::util::blocking(move || l.rename(&*vendor, &node, &title)).await.map_err(err)?;
                saved = done.saved;
                let (desktop, desktop_error) = match done.desktop {
                    Some(Ok(())) => (true, None),
                    Some(Err(e)) => (false, Some(Value::String(e))),
                    None => (false, None),
                };
                note = decide::rename_note(desktop, desktop_error.as_ref());
            }
        }
        self.after_change().await?;
        let shown = self.node_of(&id).and_then(|n| n.get("title").cloned()).filter(|t| !t.is_null()).unwrap_or_else(|| json!(name));
        Ok(json!({ "id": id, "title": shown, "saved": saved, "note": note, "demo": self.cfg.demo }))
    }
    fn note_hook(&self, id: &str, body: &Value) -> R<()> {
        self.live.note_hook(id, body).map_err(err)
    }
    fn opencode_event(&self, id: &str, events: &Value, cwd: Option<&str>) -> R<usize> {
        Ok(lock(&self.opencode).ingest(id, events, cwd, self.now()))
    }
    fn root_info(&self) -> R<Value> {
        let mut r = workspace::root(self.cfg.env_projects_dir.as_deref(), Some(&self.store.workspace_root()), &self.cfg.home_dir);
        r["scan"] = lock(&self.inner).map.scan.clone().unwrap_or(Value::Null);
        Ok(r)
    }
    fn roots(&self) -> R<Value> {
        Ok(json!({ "roots": self.store.roots() }))
    }
    async fn set_roots(&self, roots: Value) -> R<Value> {
        let mut out: Vec<String> = Vec::new();
        for r in roots.as_array().into_iter().flatten() {
            let v = workspace::validate(Some(r), &self.cfg.home_dir, &self.cfg.platform);
            if v["ok"] != true {
                return Err(status(400, v["error"].as_str().unwrap_or("That folder can't be read").to_string()));
            }
            if let Some(p) = v["path"].as_str().filter(|p| !out.iter().any(|o| o == p)) {
                out.push(p.to_string());
            }
        }
        self.store.set_roots(&out).map_err(err)?;
        self.after_change().await?;
        self.roots()
    }
    fn session_root(&self, session: &str) -> R<Option<String>> {
        if lock(&self.inner).map.clashes.contains(session) {
            return Err(err(format!("{session} is in more than one folder she named, so XenoNet can't tell which a turn for it belongs in")));
        }
        Ok(self.node_of(session).and_then(|n| n.get("root")?.as_str().map(str::to_string)))
    }
    fn app_account_roots(&self, app: &str) -> Vec<(Option<String>, Option<String>)> {
        let Some(w) = &self.identities else { return Vec::new() };
        let Some(kind) = xenonet_adapter::apps::app(app).and_then(|a| a.identity.clone()) else { return Vec::new() };
        let accounts = w.accounts();
        self.cfg
            .roots(app)
            .into_iter()
            .map(|r| {
                let key = r.root.as_ref().map_or_else(|| kind.clone(), |x| format!("{kind}@{x}"));
                let email = accounts.get(&key).and_then(|a| a.get("handle")).and_then(Value::as_str).map(str::to_string);
                (r.root, email)
            })
            .collect()
    }
    fn app_roots(&self) -> R<Value> {
        let apps: Vec<Value> = xenonet_adapter::platforms()
            .iter()
            .filter(|p| p.root_paths("/").is_some())
            .map(|p| {
                let roots: Vec<Value> =
                    self.cfg.roots(p.id()).iter().map(|r| json!({ "root": r.root, "folder": r.folder, "signin": r.signin, "named": r.root.is_some() })).collect();
                json!({ "app": p.id(), "name": p.app().name, "roots": roots, "candidates": self.cfg.root_candidates(p.id()) })
            })
            .collect();
        Ok(json!({ "apps": apps }))
    }
    async fn set_app_roots(&self, app: Value, roots: Value) -> R<Value> {
        self.name_folders(app, roots).await
    }
    async fn set_root(&self, path: Value) -> R<Value> {
        if let Some(why) = workspace::locked(self.cfg.env_projects_dir.as_deref(), &self.cfg.home_dir) {
            return Err(status(409, why));
        }
        if let Some(d) = self.demo() {
            d.clients_ready().await;
        }
        let full = if path.is_null() {
            None
        } else {
            let v = workspace::validate(Some(&path), &self.cfg.home_dir, &self.cfg.platform);
            if v["ok"] != true {
                return Err(status(400, v["error"].as_str().unwrap_or("That folder can't be read").to_string()));
            }
            v["path"].as_str().map(str::to_string)
        };
        let before = self.projects_dir();
        let default = workspace::root(self.cfg.env_projects_dir.as_deref(), Some(&self.store.workspace_root()), &self.cfg.home_dir)["default"].as_str().unwrap_or("").to_string();
        self.store.set_workspace_root(workspace::chosen(full.as_deref(), &default));
        let after = workspace::root(self.cfg.env_projects_dir.as_deref(), Some(&self.store.workspace_root()), &self.cfg.home_dir)["path"].as_str().unwrap_or("").to_string();
        let changed = path_key(&before) != path_key(&after);
        {
            let mut g = lock(&self.inner);
            g.projects_dir.clone_from(&after);
            if changed {
                g.repo_pass_for = path_key(&after);
            }
        }
        if changed {
            self.projects_scan.forget();
            self.after_change().await?;
        }
        let mut out = self.root_info()?;
        out["changed"] = json!(changed);
        Ok(out)
    }
    async fn check_root(&self, path: Value) -> R<Value> {
        if let Some(d) = self.demo() {
            d.clients_ready().await;
        }
        let markers: Vec<&str> = crate::projects::VCS_MARKERS.to_vec();
        let start = workspace::check_start(Some(&path), &self.cfg.home_dir, &self.projects_dir(), &self.cfg.platform, &markers);
        if let Some(done) = start.get("done") {
            return Ok(done.clone());
        }
        let full = workspace::resolve_folder(Some(&path), &self.cfg.home_dir);
        let rules = full.as_deref().map_or_else(|| json!({}), |f| self.project_rules(true, f));
        let dir = start["path"].as_str().unwrap_or("").to_string();
        let dirs = lock(&self.inner).map.session_dirs.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let scan = self.projects_scan.scan(&dir, dirs, rules, self.cfg.project_limits.clone(), true, Some(stop.clone()));
        let found = match tokio::time::timeout(Duration::from_millis(5000), scan).await {
            Ok(Ok(f)) => Some(f.scan),
            Ok(Err(_)) => None,
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                None
            }
        };
        Ok(workspace::check_finish(&start, found.as_ref(), 5000.0))
    }
    fn simulate(&self, kind: &str, a: Option<String>, b: Option<String>) -> R<Option<Value>> {
        Ok(self.simulate_live(kind, a, b))
    }
    fn someone_waits(&self, now: f64) -> R<bool> {
        Ok(self.live.someone_waits(now))
    }
    async fn refresh_after_change(&self) -> R<()> {
        self.after_change().await
    }
    fn live_ids(&self) -> R<Vec<(String, Value)>> {
        Ok(self.live.ids())
    }
    fn live_info(&self, id: &str, now: f64) -> R<Option<Value>> {
        if let Some(i) = self.live.info(id, now) {
            return Ok(Some(i));
        }
        let read = self.observed(id, now);
        // An OpenCode session whose plugin is talking: what it says goes
        // before what its database says, which stays the fallback.
        let Some(ev) = lock(&self.opencode).live(id, now) else { return Ok(read) };
        Ok(Some(merge_opencode(read, ev)))
    }
    fn observed_live(&self, id: &str) -> R<bool> {
        Ok(self.observed(id, self.now()).is_some())
    }
    fn identities(&self) -> R<Vec<Value>> {
        Ok(lock(&self.inner).map.graph.as_ref().map(|g| items(g.get("identities")).to_vec()).unwrap_or_default())
    }
    fn recent_session(&self) -> R<Option<String>> {
        let mut live: Vec<(String, f64)> = self.live.ids().into_iter().filter(|(id, _)| self.has(id)).map(|(id, at)| (id, at.as_f64().unwrap_or(0.0))).collect();
        live.sort_by(|x, y| y.1.total_cmp(&x.1));
        if let Some((id, _)) = live.into_iter().next() {
            return Ok(Some(id));
        }
        Ok(self.all_nodes().into_iter().find(|n| s(n, "kind") == Some("session")).and_then(|n| n.get("id").and_then(Value::as_str).map(str::to_string)))
    }
    fn assistant_sources(&self, now: f64) -> R<Value> {
        use crate::runtime::blocks::Block;
        let tail = self.live.block().health();
        Ok(Value::Object(self.gathers.iter().map(|g| (g.app.id.clone(), source_of(&g.sessions.health(), &tail, now))).collect()))
    }
    fn graph_version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }
    fn forget_layout(&self, prefix: &str) -> R<usize> {
        let gone: Vec<String> = self.store.layout().as_object().map(|m| m.keys().filter(|k| k.starts_with(prefix)).cloned().collect()).unwrap_or_default();
        if !gone.is_empty() {
            self.store.forget_layout(&gone);
        }
        Ok(gone.len())
    }
    async fn start(&self) -> R<()> {
        self.begin().await.map_err(err)
    }
    fn stop(&self) {
        self.end();
    }
    fn session_costs(&self, now: f64) -> R<Vec<Value>> {
        Ok(items(Some(&lock(&self.live.telemetry).session_costs(now))).to_vec())
    }
    async fn codex_request(&self, method: &str, params: Value) -> R<Value> {
        // The app whose own server lists its MCP servers (the registry's
        // mcpStatus) is the one asked.
        let asked = xenonet_adapter::apps::apps().iter().find(|a| a.mcp_status);
        let Some(l) = asked.and_then(|a| self.lister(&a.id)) else { return Err(err(format!("XenoNet has no {} to ask", asked.map_or("app's server", |a| a.name.as_str())))) };
        let (vendor, method, params) = (self.vendor.clone(), method.to_string(), params);
        crate::runtime::util::blocking(move || l.request(&*vendor, &method, params))
            .await
            .map_err(|e| CoreError::new(e.message).with_extra(e.rpc.map_or(Value::Null, |rpc| json!({ "rpc": rpc }))))
    }
    fn add_block(&self, health: Arc<dyn Fn() -> Value + Send + Sync>, source: Option<String>) -> R<()> {
        self.blocks.add(Arc::new(Reported(health)), source.as_deref()).map_err(err)
    }
}

impl MapState {
    // The decision model's picks (`crate::classify`): the
    // outline as one choice a folder, a batch at a time.
    async fn decider_picks(&self, outline: &[Value]) -> R<Value> {
        let Some(decider) = self.decider.get().cloned() else { return Err(CoreError::pending("core/decide.js")) };
        let state = json!({ "about": classify::DECIDER_ABOUT, "folders": outline });
        let mut picks = Vec::new();
        let mut offset = 0.0;
        for batch in classify::jev_questions(outline) {
            let r = decider.decide(json!({ "kind": "projects", "state": state, "questions": batch.get("questions").cloned().unwrap_or(Value::Null) })).await?;
            let folders = items(batch.get("folders")).to_vec();
            picks.extend(classify::picks_from_answers(r.get("answers").unwrap_or(&Value::Null), &folders, offset));
            offset += folders.len() as f64;
        }
        Ok(Value::Array(picks))
    }

    fn known(&self, id: &Value) -> R<String> {
        let ids = lock(&self.inner).map.graph.as_ref().map(|g| items(g.get("identities")).to_vec()).unwrap_or_default();
        let known = self.store.identities().get("known").cloned().unwrap_or_else(|| json!({}));
        decide::known_identity(Some(id), &ids, &known).ok_or_else(|| err("XenoNet doesn't know that identity"))
    }

    // A run an actor reported, or another observed one, as the engine reads
    // a live session.
    fn observed(&self, id: &str, now: f64) -> Option<Value> {
        if let Some(l) = self.observed.iter().find_map(|o| o.live(id)) {
            return Some(l);
        }
        let runs = lock(&self.runs);
        let r = runs.runs.get(id)?;
        let st = runs.status_of(id, r.serial, (r.ended_at, r.updated_at), now);
        Some(obj(vec![
            ("observed", json!(true)),
            ("lastEventAt", num(r.updated_at)),
            ("endedAt", r.ended_at.map_or(Value::Null, num)),
            ("status", json!(st)),
            ("edits", json!([])),
        ]))
    }
}

/// The reader's live view of an OpenCode run with the plugin's over it: its
/// status and wait, the later last event, and the edits of both, a file's
/// newest.
fn merge_opencode(read: Option<Value>, ev: Value) -> Value {
    let mut out = read.unwrap_or_else(|| json!({ "endedAt": null }));
    let at = |v: &Value| v.get("lastEventAt").and_then(Value::as_f64).unwrap_or(0.0);
    let last = at(&out).max(at(&ev));
    let mut edits: Vec<Value> = items(out.get("edits")).to_vec();
    for e in items(ev.get("edits")) {
        edits.retain(|x| x.get("path") != e.get("path"));
        edits.push(e.clone());
    }
    if let Some(o) = out.as_object_mut() {
        o.insert("observed".into(), json!(false));
        o.insert("lastEventAt".into(), json!(last));
        o.insert("status".into(), ev["status"].clone());
        o.insert("needsYou".into(), ev["needsYou"].clone());
        o.insert("edits".into(), Value::Array(edits));
    }
    out
}

/// Runs an actor reports from elsewhere (state.reportedRuns).
pub struct RunsCore(pub Arc<MapState>);

impl Runs for RunsCore {
    fn report(&self, actor: &str, run: Value) -> Value {
        let text = |k: &str| run.get(k).and_then(Value::as_str).map(str::to_string);
        let app = run.get("app").filter(|a| !a.is_null()).map(display).unwrap_or_default();
        // presence = "working" when it isn't given.
        let presence = match run.get("presence") {
            None => Some("working".to_string()),
            Some(p) => p.as_str().map(str::to_string),
        };
        let clock = self.0.cfg.clock.clone();
        let mut now = || clock.now();
        match lock(&self.0.runs).report(actor, text("run").as_deref(), &app, text("title").as_deref(), presence.as_deref(), &mut now) {
            Ok(id) => json!({ "ok": true, "id": id }),
            Err(error) => json!({ "ok": false, "error": error }),
        }
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;

#[cfg(test)]
mod opencode_events_tests {
    use super::*;

    #[test]
    fn the_plugins_word_goes_before_the_databases_and_the_edits_of_both_stay() {
        let read =
            json!({ "observed": false, "lastEventAt": 5000.0, "endedAt": null, "status": "idle", "edits": [{ "path": "/w/a.js", "ts": 1.0 }, { "path": "/w/b.js", "ts": 2.0 }] });
        let ev = json!({ "observed": false, "lastEventAt": 9000.0, "status": "working", "needsYou": "permission", "edits": [{ "path": "/w/a.js", "ts": 8.0 }] });
        let m = merge_opencode(Some(read), ev.clone());
        assert_eq!((m["status"].as_str(), m["needsYou"].as_str(), m["lastEventAt"].as_f64()), (Some("working"), Some("permission"), Some(9000.0)));
        assert_eq!(m["edits"], json!([{ "path": "/w/b.js", "ts": 2.0 }, { "path": "/w/a.js", "ts": 8.0 }]));
        let alone = merge_opencode(None, ev);
        assert_eq!((alone["status"].as_str(), alone["endedAt"].is_null()), (Some("working"), true), "a session the database hasn't read yet");
    }
}
