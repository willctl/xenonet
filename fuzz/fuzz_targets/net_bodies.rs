#![no_main]

// The engine's side of what other hosts send (docs/design/network.md,
// sections 5, 6, 8 and 10): presence, claims and the person's actions as
// the network passes them on once a frame checked and opened, through
// `network::receive`, and messages, receipts and handoffs as entries of
// the sending member's feed (`network/message/v3`), signed by its machine
// key, through `network::entry_in`, on a real engine with its own state
// folder and store. Each run takes a few bodies, each one of the
// schemas' own with the input's fields over it, or the input's JSON
// alone, and then reads them back as the engine does, through its driver
// as the routes call it: other hosts' agents for peers and the console, a
// view of one by id, their claims on a file a session here is about to
// edit (its PreToolUse hook), and the handoffs open to a session (its
// SessionStart briefing).
//
// Nothing may panic. What another host says lands as that host's: its
// agents, the senders of its messages and the makers of its handoffs, are
// ones its machine's key named (an `agt_` is one machine's alone), and a
// message from you is taken only with the person's device signature, which
// no input here can make: the engine decides each act on its own copy of
// the network's chain and the person's (the fixed network's), never on what
// the body says of itself.

use async_trait::async_trait;
use libfuzzer_sys::fuzz_target;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use xenonet_fuzz::net::{body_for, clock, entry_after, overlay, Choices, AGENTS, DESK, LAPTOP, NET};
use xenonet_id::sign::Signer as _;
use xenonet_model::ids::AgentId;
use xenonet_model::ops::{Host, Incoming, Kind, Me, Net, Outgoing, To};
use xenonet_net::ground::within;
use xenonet_net::share::Sharing;
use xenonet_service::compose::runtime::engine::EngineDriver;
use xenonet_service::compose::runtime::network;
use xenonet_service::compose::runtime::{Runtime, Setup};
use xenonet_service::config::Config;
use xenonet_service::cores::{Cores, Engine as _, State, R};
use xenonet_service::wire::WireEnv;
use xenonet_text::time::now_ms;

const A: &str = "claude:aaaaaaaa-0001";
const B: &str = "codex:cccccccc-0001";
const HOSTS: [(&str, bool); 3] = [("laptop", true), ("desk", true), ("vm1", false)];
/// How many runs one engine takes before a new one, so its files don't grow.
const RUNS: u64 = 400;

/// studio's network: laptop, desk and vm1 online; what it sends is kept.
/// It is studio's first, so it is shown everything (`Gov::sharing`).
#[derive(Default)]
struct FakeNet {
    sent: Mutex<Vec<Outgoing>>,
}

impl Net for FakeNet {
    fn networks(&self) -> Vec<Me> {
        vec![Me { network: NET.into(), name: "home".into(), host: "studio".into() }]
    }
    // studio was never removed from it.
    fn live_networks(&self) -> Vec<Me> {
        self.networks()
    }
    fn networks_with(&self, host: &str) -> Vec<String> {
        HOSTS.iter().filter(|(h, _)| *h == host).map(|_| NET.into()).collect()
    }
    fn networks_for(&self, _project: Option<&str>) -> Vec<String> {
        vec![NET.into()]
    }
    fn networks_for_actor(&self, _slug: &str) -> Vec<String> {
        vec![NET.into()]
    }
    // No actor is shared by name: the network is shown them all.
    fn unshare_actor(&self, _slug: &str) -> Result<(), String> {
        Ok(())
    }
    fn hosts(&self) -> Vec<Host> {
        HOSTS.iter().map(|(h, window)| Host { id: (*h).into(), window: *window, online: true, seen: Some(1_792_512_000_000.0) }).collect()
    }
    fn hosts_in(&self, network: &str) -> Vec<Host> {
        if network == NET {
            self.hosts()
        } else {
            Vec::new()
        }
    }
    fn send(&self, out: Outgoing) -> Result<(), String> {
        if let Some(n) = out.network.as_deref().filter(|n| *n != NET) {
            return Err(format!("this machine isn't in {n}"));
        }
        if let To::Host(h) = &out.to {
            if self.networks_with(h).is_empty() {
                return Err(format!("{h} isn't in the network"));
            }
        }
        if let Ok(mut s) = self.sent.lock() {
            s.push(out);
        }
        Ok(())
    }
}

/// Two made-up sessions on this host, in folders that aren't git's.
struct Map {
    cwd: String,
}

#[async_trait]
impl State for Map {
    fn graph(&self) -> R<Option<Value>> {
        Ok(Some(json!({})))
    }
    fn graph_version(&self) -> u64 {
        1
    }
    fn nodes(&self) -> R<Vec<Value>> {
        Ok([(A, "Add partial refunds"), (B, "Ledger fixtures")]
            .iter()
            .map(|(id, title)| json!({ "id": id, "kind": "session", "title": title, "cwd": self.cwd, "updatedAt": 1_792_512_000_000.0 }))
            .collect())
    }
    fn node(&self, id: &str) -> R<Option<Value>> {
        Ok(self.nodes()?.into_iter().find(|n| n["id"] == id))
    }
    fn home_of(&self, _id: &str) -> R<Value> {
        Ok(Value::Null)
    }
    fn live_ids(&self) -> R<Vec<(String, Value)>> {
        Ok([A, B].iter().map(|id| ((*id).to_string(), json!(now_ms()))).collect())
    }
    fn live_info(&self, id: &str, _now: f64) -> R<Option<Value>> {
        Ok([A, B].contains(&id).then(|| json!({ "lastEventAt": now_ms(), "endedAt": null, "status": "tool", "needsYou": null, "edits": [] })))
    }
    fn observed_live(&self, _id: &str) -> R<bool> {
        Ok(false)
    }
    fn identities(&self) -> R<Vec<Value>> {
        Ok(Vec::new())
    }
}

struct Engine {
    dir: PathBuf,
    w: Arc<Runtime>,
    net: Arc<FakeNet>,
    here: Here,
    runs: u64,
    /// The last message id the checks read.
    last: f64,
    /// Each host's next kept and loose entry.
    seqs: std::collections::HashMap<&'static str, (u64, u64)>,
    /// Each host's last kept entry in order, which its next one names.
    heads: std::collections::HashMap<&'static str, xenonet_net::feed::Link>,
}

/// What other hosts name of studio's: its two sessions' `agt_`, and the
/// project their folder is a confirmed checkout of.
struct Here {
    agents: [String; 2],
    project: String,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("a runtime"))
}

fn engine() -> Engine {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("xenonet-fuzz-engine-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home/atlas")).expect("the engine's folder");
    let home = dir.join("home").to_string_lossy().into_owned();
    let state = dir.join("state").to_string_lossy().into_owned();
    let vars = [("HOME", home.as_str()), ("XENONET_STATE_DIR", state.as_str()), ("XENONET_CACHE_DIR", state.as_str()), ("XENONET_ACTORS", "off"), ("XENONET_PORT", "47996")];
    let get = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string());
    let config = Config::from(&[], &get);
    let mut cores = Cores::pending(false, false);
    cores.state = Arc::new(Map { cwd: dir.join("home/atlas").to_string_lossy().into_owned() });
    let env = WireEnv::new("0.0.0");
    // As the binary's serve closure gives the engine its settings.
    let setup = Setup {
        demo: config.demo,
        actors: config.actors,
        port: config.port,
        home: config.home.clone(),
        state_dir: config.state_dir.clone(),
        projects_dir: config.projects_dir.clone(),
        version: env.version.clone(),
        root: config.root.clone(),
        runs_bin: config.runs_bin.clone(),
        permission_hold_ms: config.permission_hold_ms,
        launcher_exec: config.launcher_exec.clone(),
        made_up: xenonet_service::compose::runtime::actors::MadeUp::none(),
        db: Some(Arc::new(xenonet_store::Db::open(std::path::Path::new(&config.state_dir)).expect("the engine's store"))),
    };
    xenonet_fuzz::adapters();
    let _in = runtime().enter();
    let w = xenonet_service::compose::runtime::runtime(&cores, setup, &env).expect("the engine's parts");
    let net = Arc::new(FakeNet::default());
    network::set_net(&w, net.clone());
    // The fixed network's chain and its owner's, as studio holds them.
    let identity_dir = dir.join("state").join("identity");
    std::fs::create_dir_all(&identity_dir).expect("the identity's folder");
    let kept: Arc<dyn xenonet_net::persist::Persist> = Arc::new(xenonet_net::persist::Memory::default());
    let owner = xenonet_fuzz::net::person();
    kept.put_person(owner.id().expect("the owner"), true, owner.entries()).expect("the owner's chain");
    let identity = xenonet_net::identity::Identity::open(identity_dir, kept, None).expect("the identity");
    xenonet_service::compose::runtime::ground::set_governance(&w, Some(Arc::new(Gov(identity))));
    let db = w.setup.db.as_ref().expect("the engine's store");
    let here = Here {
        agents: [A, B].map(|id| db.agent_of(id, None, now_ms() as i64).expect("a session's agent").as_str().to_string()),
        project: xenonet_service::compose::runtime::checkouts::project_of(db, &dir.join("home/atlas").to_string_lossy()).expect("the folder's project"),
    };
    Engine { dir, w, net, here, runs: 0, last: 0.0, seqs: std::collections::HashMap::new(), heads: std::collections::HashMap::new() }
}

/// studio's governance: the fixed network's chain, its owner's.
struct Gov(Arc<xenonet_net::identity::Identity>);

impl xenonet_net::ground::Governance for Gov {
    fn facts(&self) -> xenonet_net::ground::Facts {
        xenonet_net::ground::Facts {
            machine: xenonet_authz::MachineId::new("studio").expect("an id"),
            view: Some(xenonet_fuzz::net::roster().view()),
            identity: self.0.clone(),
            synced_at: Some(now_ms() as i64),
            now: now_ms() as i64,
            // studio is in one network, whose chain has its settings.
            narrowed: None,
        }
    }
    fn identity(&self) -> Arc<xenonet_net::identity::Identity> {
        self.0.clone()
    }
    fn sharing(&self, network: &str) -> Sharing {
        Sharing::default_for(network == NET)
    }
    fn want_person(&self, _host: &str, _person: &str) {}
    fn host_of_machine(&self, machine: &str) -> Option<String> {
        xenonet_fuzz::net::roster().view().members.values().find(|m| m.machine.id() == machine).map(|m| m.id.clone())
    }
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

const KINDS: [Kind; 6] = [Kind::Presence, Kind::Claims, Kind::Message, Kind::Receipt, Kind::Handoff, Kind::Operator];

/// A body of `kind`, as studio's engine would get it from `from`.
fn body(kind: Kind, here: &Here, c: &mut Choices<'_>) -> Value {
    if c.rarely(24) {
        return c.value();
    }
    let mut b = body_for(if kind == Kind::Message { "send" } else { kind.as_str() }, c);
    let [ours, ours2] = &here.agents;
    // Any host may name any agent: only its own are taken from it.
    let agents = [AGENTS[LAPTOP], AGENTS[DESK], ours];
    match kind {
        Kind::Message => {
            // The person's signature beside it, as one that doesn't check.
            if c.bool() {
                b["authority"] = json!({ "person": { "person": xenonet_fuzz::net::person().id(), "device": xenonet_fuzz::net::device(xenonet_fuzz::net::STUDIO).public().id(), "sig": xenonet_net::codec::b64(&[1u8; 64]) } });
            }
            b["agent"] = json!(*c.pick(&agents));
            b["target"] = json!(*c.pick(&[ours, ours2, A, "claude:zzzzzzzz-0009", "actor:you", "actor:wren", "@laptop:claude:aaaaaaaa-0001", "hello"]));
            b["sender"] = json!(*c.pick(&["claude:bbbbbbbb-0001", "actor:you", "actor:wren", "@studio:claude:aaaaaaaa-0001", "codex:dddddddd-0002"]));
            if c.bool() {
                b["replyTo"] = json!(format!("msg_{:08x}", c.u16()));
            }
        }
        Kind::Handoff => {
            b["to"] = json!({ "agent": *c.pick(&[Value::Null, json!(ours), json!(A), json!("@laptop:claude:x")]), "projectKey": *c.pick(&[json!(here.project), Value::Null, json!("github.com/acme/atlas")]), "host": *c.pick(&[Value::Null, json!("studio"), json!("laptop")]) });
            b["from"] = json!(*c.pick(&agents));
            b["by"] = json!(*c.pick(&[AGENTS[LAPTOP], AGENTS[DESK], ours, "claude:bbbbbbbb-0001"]));
        }
        Kind::Claims => {
            b["project"] = json!(here.project);
            b["agent"] = json!(*c.pick(&agents));
        }
        Kind::Presence => {
            let agents: Vec<Value> = (0..c.below(4)).map(|_| json!({ "id": *c.pick(&[AGENTS[LAPTOP], AGENTS[DESK], ours, "claude:bbbbbbbb-0001", "actor:you", "claude:"]), "title": String::from_utf8_lossy(c.chunk()), "projectKey": here.project, "cwd": "~/atlas", "state": "working", "edits": ["src/a.ts"] })).collect();
            b["agents"] = Value::Array(agents);
            b["counter"] = json!(now_ms() + f64::from(c.u16()));
        }
        _ => {}
    }
    let over = c.value();
    overlay(b, over, c)
}

/// Whether the store has `agent` as one of `host`'s machine's, by the
/// signing key the network knows that machine by.
fn is_of(w: &Runtime, agent: &str, host: &str) -> bool {
    let (Ok(id), Some(i)) = (AgentId::parse(agent), xenonet_fuzz::net::index_of(host)) else { return false };
    let row = w.store.with(|s| s.db().agent(&id)).ok().flatten();
    row.is_some_and(|r| r.machine == xenonet_fuzz::net::machine(i).id())
}

/// Every message stored after message `last`: a host's own are from its
/// machine's agents, and none is as you, since no input carries the
/// person's device signature.
fn landed_as_theirs(w: &Runtime, last: &mut f64, from: &str, window: bool, b: &Value) {
    while let Ok(Some(m)) = w.store.with(|s| s.message(*last + 1.0)) {
        *last += 1.0;
        let sender = m.text("sender").unwrap_or("").to_string();
        if sender == "actor:you" {
            panic!("a message as you was taken from {from}, with no device signature (window {window}, {b})");
        } else {
            assert!(is_of(w, &sender, from), "a message from {from} landed as {sender}'s");
        }
    }
}

/// Every handoff offered by another host: its maker is that host's own
/// agent, never this host's session or a third host's.
fn offered_by_theirs(w: &Runtime) {
    for h in w.store.with(|s| s.open_handoffs(now_ms())).unwrap_or_default() {
        let (maker, host) = (h.text("maker").unwrap_or(""), h.text("host").unwrap_or(""));
        assert!(is_of(w, maker, host), "a handoff from {host} was kept as offered by {maker}");
    }
}

/// Other hosts' agents, as peers and the console see them: each its own
/// host's machine's, never you or this host's.
fn views_are_theirs(w: &Runtime) {
    for detail in [false, true] {
        for v in network::remote_views(w, detail) {
            let id = v["id"].as_str().unwrap_or("");
            let host = v["host"].as_str().unwrap_or("");
            assert!(HOSTS.iter().any(|(h, _)| *h == host), "a view on a host that isn't in the network: {v}");
            assert!(is_of(w, id, host), "{host} listed {id} as its own");
            assert!(v["title"].as_str().is_none_or(|t| t.chars().count() <= 90), "a title past its limit: {v}");
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let mut c = Choices::new(data);
    let mut slot = ENGINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.as_ref().is_none_or(|e| e.runs >= RUNS) {
        *slot = None;
        *slot = Some(engine());
    }
    let Some(e) = slot.as_mut() else { return };
    e.runs += 1;
    // The engine reads the real clock, and lets go of an entry or a claim
    // from long before it: the bodies are made now.
    clock().store(now_ms() as i64, std::sync::atomic::Ordering::Relaxed);
    let w = &e.w;
    for _ in 0..=c.below(3) {
        let kind = *c.pick(&KINDS);
        let from = *c.pick(&["laptop", "laptop", "desk", "vm1"]);
        let window = HOSTS.iter().find(|(h, _)| *h == from).is_some_and(|(_, win)| *win) || c.rarely(16);
        let b = body(kind, &e.here, &mut c);
        if let (Some(fed), true) = (xenonet_net::sink::entry_kind(kind), b.is_object()) {
            // An entry of `from`'s feed: its next one, or a place picked
            // from the input, so some come past a gap, again, or forked.
            let i = xenonet_fuzz::net::index_of(from).unwrap_or(0);
            let at = e.seqs.entry(from).or_insert((1, 1));
            let kept = fed.class() == xenonet_net::feed::Class::Kept;
            let seq = if c.rarely(8) {
                u64::from(c.u8() % 6) + 1
            } else if kept {
                at.0
            } else {
                at.1
            };
            // The next kept entry in order names the last one by its id.
            let next = kept && seq == at.0;
            // One past a gap: the entry after it has no last one to name.
            if kept && seq > at.0 {
                e.heads.remove(from);
            }
            if kept {
                at.0 = at.0.max(seq + 1)
            } else {
                at.1 = at.1.max(seq + 1)
            }
            let authority = b.get("authority").cloned().unwrap_or_else(|| json!({}));
            let mut inner = b.clone();
            if let Some(o) = inner.as_object_mut() {
                o.remove("authority");
            }
            let prev = if next { e.heads.get(from).copied() } else { None };
            let made = entry_after(i, fed, seq, prev, Value::Object(inner.as_object().cloned().unwrap_or_default()));
            if next {
                e.heads.insert(from, xenonet_net::feed::Link::to(made.pos(), made.hash()));
            }
            let v = made.verify(&xenonet_fuzz::net::machine(i)).expect("its own key");
            let arrived = xenonet_net::sink::Arrived { host: from.into(), entry: v, authority, window };
            xenonet_fuzz::run(data, || within(NET, || network::entry_in(w, arrived.clone())));
        } else {
            let incoming = Incoming { network: NET.into(), from: from.into(), kind, body: b.clone(), at: now_ms(), from_window_host: window };
            xenonet_fuzz::run(data, || within(NET, || network::receive(w, incoming.clone())));
        }
        landed_as_theirs(w, &mut e.last, from, window, &b);
        offered_by_theirs(w);
        if c.is_empty() {
            break;
        }
    }
    views_are_theirs(w);
    // What the engine reads back of it: a view by id, claims on this host's
    // files, and the handoffs open to a session.
    let driver = EngineDriver(w.clone());
    let (_, session) = A.split_once(':').unwrap_or_default();
    let cwd = e.dir.join("home/atlas").to_string_lossy().into_owned();
    let file = format!("{cwd}/src/a.ts");
    let edit = json!({ "session_id": session, "hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": { "file_path": file }, "cwd": cwd });
    let start = json!({ "session_id": session, "hook_event_name": "SessionStart", "source": "startup", "cwd": cwd });
    let typed = xenonet_fuzz::text(c.chunk());
    let remote = if typed.is_empty() { AGENTS[LAPTOP] } else { &typed };
    runtime().block_on(async {
        let _ = driver.view(remote).await;
        let _ = driver.hook("claude", Some("PreToolUse"), &edit).await;
        let _ = driver.hook("claude", Some("SessionStart"), &start).await;
    });
    if let Ok(mut s) = e.net.sent.lock() {
        s.clear();
    };
});
