//! The nodes themselves on the simulated network (`sim`), where `link2_tests`
//! drives the protocol with a stand-in: whatever a random schedule does to
//! three to five of them, once it's quiet each holds every other's feed to
//! the end, with the same entries open.
//!
//! A schedule claims and lets go, compacts, cuts machines off from each
//! other, stops them and starts them again, puts one back as an older copy
//! of its store has it, and empties a mailbox. The same seed runs the same
//! every time. One that fails is cut down to the steps that matter, which
//! is what the failure prints. `XENONET_SIM_CASES` runs more of them, and
//! `XENONET_SIM_SEED` others.

use super::link2n;
use crate::admission::Admission;
use crate::codec::b64;
use crate::dial::PeerId;
use crate::endpoint::peer_id;
use crate::files::{Dir, NetFile, KEY};
use crate::identity::Identity;
use crate::keys::{write_private, HostKey};
use crate::node::{Clock, Options};
use crate::nodes::Nodes;
use crate::persist::{Memory, Persist};
use crate::roster::{found, HostRef, NetworkPolicy, Op, Roster, ADMIT};
use crate::sim::{Heard, SimDial};
use crate::sink::{Arrived, CompactedIn, Feeds, LogFn, SinkSlot};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::mpsc;
use xenonet_id::sign::{KeyHome, SeedSigner, Signer};
use xenonet_log::feed::{Kind as EntryKind, Offer, Pos};
use xenonet_model::ops::{Kind, Net, Outgoing, To};
use xenonet_os::sync::Locked;

const NET: &str = "net_00112233445566778899aabbccddeeff";
// 2026-10-20T16:00:00Z: every machine's clock starts here.
const T0: i64 = 1_792_512_000_000;
const HOSTS: [&str; 5] = ["studio", "laptop", "vm1", "vm2", "mini"];
/// The network's mailbox, a member like the others.
const MAILBOX: usize = 2;
/// How long the machines have to agree once nothing else happens: past the
/// longest wait before a dial and before a fetch goes to the next holder.
const QUIET: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug)]
enum Step {
    Claim {
        host: usize,
        path: usize,
    },
    Release {
        host: usize,
        path: usize,
    },
    Compact {
        host: usize,
    },
    /// The two don't reach each other from here on.
    Part {
        a: usize,
        b: usize,
    },
    Meet {
        a: usize,
        b: usize,
    },
    /// It stops, and starts again at `Start` or when it's quiet.
    Stop {
        host: usize,
    },
    Start {
        host: usize,
    },
    /// A copy of its store as it is now, and its store put back from the
    /// last one.
    Copy {
        host: usize,
    },
    Restore {
        host: usize,
    },
    /// The mailbox loses what it keeps.
    Empty,
    Wait {
        ms: u64,
    },
}

/// xorshift64*: the same random sequence every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as usize % n
    }

    /// Two different machines.
    fn two(&mut self, n: usize) -> (usize, usize) {
        let a = self.below(n);
        (a, (a + 1 + self.below(n - 1)) % n)
    }

    fn step(&mut self, n: usize) -> Step {
        match self.below(24) {
            0..=6 => Step::Claim { host: self.below(n), path: self.below(6) },
            7..=9 => Step::Release { host: self.below(n), path: self.below(6) },
            10 => Step::Compact { host: self.below(n) },
            11 | 12 => {
                let (a, b) = self.two(n);
                Step::Part { a, b }
            }
            13 | 14 => {
                let (a, b) = self.two(n);
                Step::Meet { a, b }
            }
            15 => Step::Stop { host: self.below(n) },
            16 => Step::Start { host: self.below(n) },
            17 => Step::Copy { host: self.below(n) },
            18 => Step::Restore { host: self.below(n) },
            19 => Step::Empty,
            20 => Step::Wait { ms: 12_000 },
            _ => Step::Wait { ms: 20 + self.below(1500) as u64 },
        }
    }
}

struct Case {
    seed: u64,
    hosts: usize,
    steps: Vec<Step>,
}

impl Case {
    fn of(seed: u64) -> Case {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hosts = 3 + r.below(3);
        Case { seed, hosts, steps: (0..50).map(|_| r.step(hosts)).collect() }
    }
}

fn transport(n: usize) -> ([u8; 32], [u8; 32]) {
    ([10 * (n as u8 + 1); 32], [10 * (n as u8 + 1) + 1; 32])
}

fn keys(n: usize) -> crate::keys::PublicKeys {
    let (sign, seal) = transport(n);
    *HostKey::from_secrets(&sign, seal).unwrap().public()
}

fn machine_seed(n: usize) -> [u8; 32] {
    [10 * (n as u8 + 1) + 2; 32]
}

fn machine(n: usize) -> SeedSigner {
    SeedSigner::from_seed(&machine_seed(n), KeyHome::File).unwrap()
}

fn author(n: usize) -> String {
    machine(n).public().id()
}

/// Machine `n`'s two key files, in `dir`.
fn write_keys(dir: &Dir, n: usize) {
    let (sign, seal) = transport(n);
    write_private(&dir.file(KEY), json!({ "v": 1, "sign": b64(&sign), "seal": b64(&seal) }).to_string().as_bytes()).unwrap();
    let file = dir.identity_dir().join(xenonet_keys::MACHINE_FILE);
    write_private(&file, json!({ "v": 1, "seed": b64(&machine_seed(n)) }).to_string().as_bytes()).unwrap();
}

/// What every machine of the network starts with: its chain, and its
/// person's, made on studio with the first `hosts` machines in it and a
/// mailbox named.
fn network(dir: &Path, hosts: usize) -> Arc<Memory> {
    let kept = Arc::new(Memory::default());
    let files = Dir::new(dir.join("person/network"), kept.clone());
    write_keys(&files, 0);
    let identity = Identity::open(files.identity_dir(), kept.clone(), Some(Arc::new(xenonet_keys::Fake { allow: true }))).unwrap();
    identity.found(true, HOSTS[0], T0).unwrap();
    let key = identity.machine_key().unwrap();
    let me = HostRef { id: HOSTS[0].into(), keys: keys(0), window: true, device: identity.device_id(), machine: key.public() };
    let mut roster = Roster::with_policy(NetworkPolicy::with(identity.clone()));
    roster.offer(found(NET, me.clone(), key.as_ref(), identity.person_id(), identity.head(), None, T0).unwrap()).unwrap();
    for (n, host) in HOSTS.iter().enumerate().take(hosts).skip(1) {
        let at = T0 + n as i64;
        let member = HostRef { id: (*host).into(), keys: keys(n), window: false, device: None, machine: machine(n).public() };
        let mut add = roster.draft(Op::Add, member, None, at);
        add.person_head = identity.head();
        let block = identity.prove(true, ADMIT, &add.digest(), "", at).unwrap();
        add.sign_with(HOSTS[0], key.as_ref(), Some(block)).unwrap();
        roster.offer(add).unwrap();
    }
    let at = T0 + hosts as i64;
    let mut named = roster.draft(Op::Mailboxes, me, None, at);
    named.person_head = identity.head();
    named.mailboxes = Some(vec![HOSTS[MAILBOX].into()]);
    let what = named.presence_for(&roster.view()).unwrap();
    let block = identity.prove(true, what, &named.digest(), "", at).unwrap();
    named.sign_with(HOSTS[0], key.as_ref(), Some(block)).unwrap();
    roster.offer(named).unwrap();
    let base = Arc::new(Memory::default());
    for (id, _, entries) in kept.persons().unwrap() {
        base.put_person(&id, false, &entries).unwrap();
    }
    base.put_roster(NET, roster.entries()).unwrap();
    base
}

/// When a machine applied each entry it holds of the others' feeds, by
/// author and place.
type Applied = Arc<Mutex<BTreeMap<(String, Pos), Duration>>>;

/// The feeds a machine takes of the others, in its store: what the engine's
/// do (`compose::runtime::network` in xenonet-service), short of applying
/// the claims.
struct Taking {
    kept: Arc<Memory>,
    now: Clock,
    nodes: OnceLock<Weak<Nodes>>,
    log: LogFn,
    applied: Applied,
}

impl Taking {
    fn answer(&self, host: &str, author: &str, at: Pos, offer: &Offer) {
        let how = match offer {
            Offer::New(es) => format!("applied, with {} held", es.len() - 1),
            Offer::Gap(want) => format!("held, and {}.{} on wanted", want.inc, want.from),
            other => format!("{other:?}"),
        };
        (self.log)("", &format!("{}.{} of {host}'s feed: {how}", at.inc, at.seq));
        if let Offer::New(entries) = offer {
            for e in &**entries {
                self.applied.locked().insert((e.author.clone(), e.pos()), turmoil::sim_elapsed().unwrap_or_default());
            }
        }
        let Some(net) = self.nodes.get().and_then(Weak::upgrade) else { return };
        match offer {
            Offer::New(_) | Offer::Duplicate | Offer::Stale => {
                if let Some((_, at)) = self.kept.feed_heads(NET).unwrap().into_iter().find(|(a, _)| a == author) {
                    net.ack(NET, host, at.inc, at.seq);
                }
            }
            Offer::Gap(want) => net.want(NET, host, want.inc, want.from, (at.inc, at.seq)),
            Offer::Fork(_) | Offer::Frozen(_) | Offer::Expired => {}
        }
    }
}

impl Feeds for Taking {
    fn entry(&self, a: Arrived) {
        let (author, at) = (a.entry.author.clone(), a.entry.pos());
        let offer = self.kept.take((self.now)() as u64, |f| f.offer(a.entry));
        self.answer(&a.host, &author, at, &offer);
    }

    fn compacted(&self, a: CompactedIn) {
        let (author, at) = (a.compacted.compact().author.clone(), a.compacted.compact().pos());
        let offer = self.kept.take((self.now)() as u64, |f| f.offer_compacted(a.compacted));
        self.answer(&a.host, &author, at, &offer);
    }

    fn unfreeze(&self, _author: &str, _network: &str) -> Result<usize, String> {
        Err("nobody unfreezes a feed here".into())
    }
}

type Job = Box<dyn FnOnce(&Nodes, &SimDial) + Send>;

/// A machine: its folder, its store and what runs on it.
struct Machine {
    n: usize,
    dir: PathBuf,
    hosts: usize,
    kept: Mutex<Arc<Memory>>,
    /// The last copy of its store.
    copy: Mutex<Arc<Memory>>,
    /// What's done on it, on its own simulated host while it runs: a
    /// socket is written only from the host it's on.
    jobs: Mutex<Option<mpsc::UnboundedSender<Job>>>,
    log: Arc<Mutex<Vec<String>>>,
    applied: Applied,
    /// When it was first restored.
    restored: OnceLock<Duration>,
}

impl Machine {
    fn new(n: usize, dir: &Path, hosts: usize, base: &Memory, log: Arc<Mutex<Vec<String>>>) -> Arc<Machine> {
        let kept = Arc::new(base.copy());
        kept.put_network(&NetFile { id: NET.into(), name: "home".into(), host: HOSTS[n].into(), founder: HOSTS[0].into(), titles_only: false, share_load: true, joined: T0 })
            .unwrap();
        let dir = dir.join(HOSTS[n]).join("network");
        write_keys(&Dir::new(dir.clone(), kept.clone()), n);
        Arc::new(Machine {
            n,
            dir,
            hosts,
            copy: Mutex::new(Arc::new(kept.copy())),
            kept: Mutex::new(kept),
            jobs: Mutex::default(),
            log,
            applied: Applied::default(),
            restored: OnceLock::new(),
        })
    }

    fn kept(&self) -> Arc<Memory> {
        self.kept.locked().clone()
    }

    fn do_on(&self, job: impl FnOnce(&Nodes, &SimDial) + Send + 'static) {
        if let Some(jobs) = self.jobs.locked().as_ref() {
            let _ = jobs.send(Box::new(job));
        }
    }

    fn claims(&self, op: &'static str, path: usize) {
        let body = json!({ "op": op, "agent": "agt_a", "project": "prj_atlas", "path": format!("src/{path}.rs") });
        self.do_on(move |nodes, _| nodes.send(Outgoing { network: None, to: To::All, kind: Kind::Claims, body, authority: None }).unwrap());
    }

    /// The machine from its start until it's stopped: its nodes as the
    /// service opens them, on the simulated network.
    async fn run(self: Arc<Self>) -> crate::R<()> {
        let kept = self.kept();
        // One clock for the whole simulation, a restart or not.
        let now: Clock = Arc::new(|| T0 as f64 + 60_000.0 + turmoil::sim_elapsed().unwrap_or_default().as_millis() as f64);
        let (host, log) = (HOSTS[self.n], self.log.clone());
        let log: LogFn = Arc::new(move |_: &str, words: &str| log.locked().push(format!("{:?} {host}: {words}", turmoil::sim_elapsed().unwrap_or_default())));
        let mut o = Options::new(self.dir.clone(), kept.clone(), "0.0.0-test", "linux", log.clone());
        o.clock = now.clone();
        o.compact_after = 10;
        let feeds = Arc::new(Taking { kept, now, nodes: OnceLock::new(), log, applied: self.applied.clone() });
        let sink = Arc::new(SinkSlot::new(Arc::new(Heard::default())));
        sink.set_feeds(feeds.clone());
        let nodes = Nodes::open(o, sink)?;
        let _ = feeds.nodes.set(Arc::downgrade(&nodes));
        for n in nodes.nodes() {
            n.start()?;
        }
        let at: BTreeMap<PeerId, String> = (0..self.hosts).map(|n| (peer_id(&keys(n)), HOSTS[n].to_string())).collect();
        let dial = Arc::new(SimDial::bind(peer_id(&keys(self.n)), at).await?);
        let (to, mut jobs) = mpsc::unbounded_channel::<Job>();
        *self.jobs.locked() = Some(to);
        let (on, wires) = (nodes.clone(), dial.clone());
        tokio::spawn(async move {
            while let Some(job) = jobs.recv().await {
                job(&on, &wires);
            }
        });
        link2n::run_on(Arc::downgrade(nodes.common()), dial, Arc::new(Admission::new())).await;
        Ok(())
    }

    /// Whether this machine had nothing at `at` of `other`'s feed when
    /// `other` was restored.
    fn lacked(&self, other: &Machine, at: Pos) -> bool {
        // A place a compact entry let it skip came with the next one applied.
        let (applied, author) = (self.applied.locked(), author(other.n));
        let when = applied.range((author.clone(), at)..).next().filter(|((a, _), _)| *a == author).map(|(_, when)| *when);
        other.restored.get().is_some_and(|restored| when.is_none_or(|w| w >= *restored))
    }

    /// Whether this machine holds all of `other`'s feed, and has open what
    /// `other` sends of it still.
    fn holds(&self, other: &Machine, all: &[Arc<Machine>]) -> Result<(), String> {
        let (mine, theirs) = (self.kept(), other.kept());
        let author = author(other.n);
        let said = |why: String| Err(format!("{} and {}'s feed: {why}", HOSTS[self.n], HOSTS[other.n]));
        if let Some((_, f)) = mine.frozen_feeds(NET).unwrap().into_iter().find(|(a, _)| *a == author) {
            // One of them had nothing at the place when `other` was restored,
            // so its hello couldn't say there was something, and it was sent
            // the second entry `other` wrote there: a fork that's real, and
            // the person's to end.
            if all.iter().any(|m| m.n != other.n && m.lacked(other, f.at)) {
                return Ok(());
            }
            return said(format!("frozen by a fork at {}.{}", f.at.inc, f.at.seq));
        }
        let end = theirs.feed_writer(NET).unwrap().map_or(Pos::ORIGIN, |w| w.head.at);
        let head = mine.feed_heads(NET).unwrap().into_iter().find(|(a, _)| *a == author).map_or(Pos::ORIGIN, |(_, at)| at);
        if head != end {
            return said(format!("it stands at {head:?}, and the feed ends at {end:?}"));
        }
        let waiting = mine.behind_a_gap(NET, &author);
        if waiting > 0 {
            return said(format!("{waiting} entries wait behind a gap"));
        }
        // Each compact entry is only its author's word on the others.
        let open = mine.open_of(NET, &author);
        let sent: BTreeMap<Pos, String> =
            theirs.feed_out_after(NET, Pos::ORIGIN, usize::MAX).unwrap().into_iter().filter(|e| e.kind != EntryKind::Compact).map(|e| (e.pos(), e.id())).collect();
        if open != sent {
            return said(format!("open here {:?}, and there {:?}", open.keys(), sent.keys()));
        }
        Ok(())
    }
}

/// A schedule on the simulated network, and how it stands while it runs.
struct Lab {
    sim: turmoil::Sim<'static>,
    machines: Vec<Arc<Machine>>,
    parted: BTreeSet<(usize, usize)>,
    stopped: BTreeSet<usize>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Lab {
    fn new(dir: &Path, case: &Case, base: &Memory) -> Lab {
        let mut sim = turmoil::Builder::new()
            .rng_seed(case.seed)
            .simulation_duration(Duration::from_secs(3600))
            .tick_duration(Duration::from_millis(2))
            .min_message_latency(Duration::from_millis(1))
            .max_message_latency(Duration::from_millis(40))
            .enable_random_order()
            .build();
        let log = Arc::new(Mutex::default());
        let machines: Vec<Arc<Machine>> = (0..case.hosts).map(|n| Machine::new(n, dir, case.hosts, base, Arc::clone(&log))).collect();
        for m in &machines {
            let m = m.clone();
            sim.host(HOSTS[m.n], move || {
                let m = m.clone();
                async move { Ok(m.run().await?) }
            });
        }
        Lab { sim, machines, parted: BTreeSet::new(), stopped: BTreeSet::new(), log }
    }

    fn wait(&mut self, ms: u64) {
        let end = self.sim.elapsed() + Duration::from_millis(ms);
        while self.sim.elapsed() < end {
            self.sim.step().unwrap();
        }
    }

    /// Both ends of what's between `a` and `b` end: at once, where QUIC
    /// takes its idle timeout.
    fn cut(&self, a: usize, b: usize) {
        for (m, peer) in [(a, b), (b, a)] {
            let peer = peer_id(&keys(peer));
            self.machines[m].do_on(move |_, dial| dial.cut(peer));
        }
    }

    /// Whether anything passes between `a` and `b`, as they stand now.
    fn passes(&mut self, a: usize, b: usize) {
        if self.parted.contains(&(a.min(b), a.max(b))) || self.stopped.contains(&a) || self.stopped.contains(&b) {
            self.sim.partition(HOSTS[a], HOSTS[b]);
        } else {
            self.sim.repair(HOSTS[a], HOSTS[b]);
        }
        // On a repair too: what was half made when they parted.
        self.cut(a, b);
    }

    fn part(&mut self, a: usize, b: usize) {
        if self.parted.insert((a.min(b), a.max(b))) {
            self.passes(a, b);
        }
    }

    fn meet(&mut self, a: usize, b: usize) {
        if self.parted.remove(&(a.min(b), a.max(b))) {
            self.passes(a, b);
        }
    }

    /// As a power cut does: the others hear nothing of it. (Its sockets
    /// close in an order of tokio's own each run, so nothing of that may
    /// reach them.)
    fn stop(&mut self, host: usize) {
        if self.stopped.insert(host) {
            for other in (0..self.machines.len()).filter(|o| *o != host) {
                self.passes(host, other);
            }
            self.sim.crash(HOSTS[host]);
            *self.machines[host].jobs.locked() = None;
        }
    }

    fn start(&mut self, host: usize) {
        if self.stopped.remove(&host) {
            for other in (0..self.machines.len()).filter(|o| *o != host) {
                self.passes(host, other);
            }
            self.sim.bounce(HOSTS[host]);
            self.wait(4);
        }
    }

    fn step(&mut self, step: Step) {
        self.log.locked().push(format!("{:?} {step:?}", self.sim.elapsed()));
        match step {
            Step::Claim { host, path } => self.machines[host].claims("claim", path),
            Step::Release { host, path } => self.machines[host].claims("release", path),
            Step::Compact { host } => self.machines[host].do_on(|nodes, _| {
                nodes.first().shared().compact_if_due(true);
            }),
            Step::Part { a, b } => self.part(a, b),
            Step::Meet { a, b } => self.meet(a, b),
            Step::Stop { host } => self.stop(host),
            Step::Start { host } => self.start(host),
            Step::Copy { host } => {
                let m = &self.machines[host];
                *m.copy.locked() = Arc::new(m.kept().copy());
            }
            Step::Restore { host } => {
                self.stop(host);
                let m = &self.machines[host];
                *m.kept.locked() = Arc::new(m.copy.locked().copy());
                let _ = m.restored.set(self.sim.elapsed());
                let heads: BTreeMap<String, Pos> = m.kept().feed_heads(NET).unwrap().into_iter().collect();
                m.applied.locked().retain(|(author, at), _| heads.get(author).is_some_and(|head| at <= head));
                self.start(host);
            }
            Step::Empty => {
                self.machines[MAILBOX].kept().prune_mail(u64::MAX).unwrap();
            }
            Step::Wait { ms } => self.wait(ms),
        }
        self.wait(20);
    }

    fn agree(&self) -> Result<(), String> {
        for m in &self.machines {
            for other in self.machines.iter().filter(|o| o.n != m.n) {
                m.holds(other, &self.machines)?;
            }
        }
        Ok(())
    }

    fn quiet(&mut self) -> Result<(), String> {
        for (a, b) in self.parted.clone() {
            self.meet(a, b);
        }
        for host in self.stopped.clone() {
            self.start(host);
        }
        let end = self.sim.elapsed() + QUIET;
        while self.agree().is_err() && self.sim.elapsed() < end {
            self.wait(500);
        }
        self.agree()?;
        // And nothing that was still on its way changes that.
        self.wait(5000);
        self.agree()
    }
}

static DIRS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The machines of `case` in one network, each with a claim of its own and
/// a copy of its store, and the folder they're in.
fn started(case: &Case) -> (PathBuf, Lab) {
    let n = DIRS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("xenonet-node-sim-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let base = network(&dir, case.hosts);
    let mut lab = Lab::new(&dir, case, &base);
    lab.wait(100);
    // A restored machine with nothing to write again ends what the others
    // hold of it only at its next entry, so every copy has one.
    for m in &lab.machines {
        m.claims("claim", 9);
    }
    lab.wait(100);
    for m in &lab.machines {
        *m.copy.locked() = Arc::new(m.kept().copy());
    }
    (dir, lab)
}

/// How the schedule ended, and all the machines logged meanwhile.
fn run(case: &Case) -> (Result<(), String>, Vec<String>) {
    let (dir, mut lab) = started(case);
    for step in &case.steps {
        lab.step(*step);
    }
    let ended = lab.quiet();
    let log = std::mem::take(&mut *lab.log.locked());
    drop(lab);
    let _ = std::fs::remove_dir_all(&dir);
    (ended, log)
}

/// `case` without all the steps it can spare and still fail.
fn shrunk(mut case: Case) -> Case {
    let mut cut = case.steps.len() / 2;
    while cut > 0 {
        let mut at = 0;
        while at < case.steps.len() {
            let mut steps = case.steps.clone();
            steps.drain(at..(at + cut).min(steps.len()));
            let fewer = Case { steps, ..case };
            if run(&fewer).0.is_err() {
                case = fewer;
            } else {
                at += cut;
            }
        }
        cut /= 2;
    }
    case
}

#[test]
fn every_member_ends_with_every_feed_whole_whatever_happened_to_them() {
    let from_env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let first = from_env("XENONET_SIM_SEED").unwrap_or(1);
    let cases = from_env("XENONET_SIM_CASES");
    // Two that few schedules come to: in 63 a machine is restored with members
    // connected that hold no more of its feed than it does, and in 1483 a
    // holder's answer ends short of the entry that showed the gap.
    let rare = cases.is_none().then_some([63, 1483]).into_iter().flatten();
    for seed in (first..first + cases.unwrap_or(12)).chain(rare) {
        let case = Case::of(seed);
        if run(&case).0.is_err() {
            let case = shrunk(case);
            let (ended, log) = run(&case);
            panic!("seed {seed}, {} machines: {}\n{:?}\n{}", case.hosts, ended.unwrap_err(), case.steps, log.join("\n"));
        }
    }
}

/// A hello can begin a restored machine's feed again on one thread while
/// another is still sending an entry of the old incarnation. The simulation
/// has one thread, so the entry is sent once the feed has begun again.
#[test]
fn an_entry_of_an_incarnation_that_ended_goes_to_no_one() {
    let (dir, mut lab) = started(&Case { seed: 1, hosts: 3, steps: Vec::new() });
    // The others hold an entry at the place the restored machine writes at.
    lab.step(Step::Claim { host: 0, path: 1 });
    lab.wait(500);
    lab.step(Step::Part { a: 0, b: 1 });
    lab.step(Step::Part { a: 0, b: 2 });
    lab.step(Step::Restore { host: 0 });
    lab.step(Step::Claim { host: 0, path: 2 });
    let kept = lab.machines[0].kept();
    let old = kept.feed_out_after(NET, Pos::ORIGIN, usize::MAX).unwrap().pop().unwrap();
    assert!(lab.machines[1].kept().feed_heads(NET).unwrap().contains(&(author(0), old.pos())), "laptop holds another entry there");
    lab.quiet().unwrap();
    assert!(kept.feed_writer(NET).unwrap().unwrap().inc > old.inc, "the feed began again");
    lab.log.locked().clear();
    let sent = old.clone();
    lab.machines[0].do_on(move |nodes, _| {
        let n = nodes.first();
        n.shared().link2_entry(&n.shared().network().unwrap(), &sent, &[HOSTS[1].into(), HOSTS[2].into()], None);
    });
    lab.wait(1000);
    let came = format!("{}.{} of {}'s feed", old.inc, old.seq, HOSTS[0]);
    let log = lab.log.locked().join("\n");
    assert!(!log.contains(&came), "{log}");
    drop(lab);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_schedule_runs_the_same_every_time() {
    let (first, again) = (run(&Case::of(3)), run(&Case::of(3)));
    assert_eq!(first.1, again.1);
}
