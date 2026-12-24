//! Whatever order the entries of three machines reach each other in, each
//! ends with the same claims, the same claim standing, and the same end of
//! every intent (docs/design/network.md, "The engine across machines").
//!
//! A random schedule drives the engines through what the service itself
//! calls: claims made, made again and let go on clocks that are apart,
//! intents made, taken, given out, finished and cancelled, feeds compacted,
//! and entries that come late, twice or before the one ahead of them. When
//! one breaks a property it is cut down to the steps that still do, which
//! is what the failure prints. `XENONET_COORD_CASES` runs more of them, and
//! `XENONET_COORD_SEED` others.

use super::*;
use std::cell::Cell;
use std::collections::BTreeMap;
use xenonet_api::cores::door::Attestation;
use xenonet_api::cores::Reporter;
use xenonet_engine::host::{Clock, Collaborators};
use xenonet_log::feed::{live_set, Pos, VerifiedCompacted};
use xenonet_net::compaction::{drops, open_set};
use xenonet_net::sink::CompactedIn;
use xenonet_service::compose::runtime::engine::Side;
use xenonet_service::compose::runtime::{ground, intents};
use xenonet_store::feed::WriterAt;
use xenonet_store::intents::IntentRow;

const HOSTS: [&str; 3] = ["studio", "laptop", "vm1"];
/// The sessions that claim, each with its machine: two on studio.
const AGENTS: [(usize, &str); 4] = [(0, A), (0, A2), (1, B), (2, C)];
/// A folder, a file in it and another folder, in each case's own place.
const PATHS: [&str; 3] = ["src/", "src/a.ts", "lib/"];
const DLG: &str = "dlg_0123456789abcdef";
const MINUTE: f64 = 60e3;

#[derive(Clone, Copy, Debug)]
enum Step {
    Claim {
        agent: usize,
        path: usize,
        minutes: u64,
    },
    /// One path let go, or everything the agent holds.
    Release {
        agent: usize,
        path: Option<usize>,
    },
    /// Time passes, for every machine.
    Wait {
        minutes: u64,
    },
    /// A machine's clock is this far from the others'.
    Skew {
        host: usize,
        minutes: i64,
    },
    /// A machine compacts its feed. `away`: the others missed what they
    /// haven't had yet, and are answered with the compacted range.
    Compact {
        host: usize,
        away: bool,
    },
    /// `target` past the last machine is any machine.
    Make {
        host: usize,
        target: usize,
        arbiter: usize,
    },
    Cancel {
        host: usize,
        intent: usize,
    },
    /// The machine an intent was given to says it's done.
    Done {
        intent: usize,
    },
    /// The next of `from`'s frames for `to`, or the one after it; it comes
    /// again later when `again`.
    Deliver {
        from: usize,
        to: usize,
        ahead: bool,
        again: bool,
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

    fn step(&mut self) -> Step {
        match self.below(24) {
            0..=3 => Step::Claim { agent: self.below(4), path: self.below(3), minutes: [1, 30][self.below(2)] },
            4 => Step::Release { agent: self.below(4), path: Some(self.below(3)) },
            5 => Step::Release { agent: self.below(4), path: None },
            6 => Step::Wait { minutes: 2 },
            7 => Step::Skew { host: self.below(3), minutes: [-5, 0, 5][self.below(3)] },
            8 => Step::Compact { host: self.below(3), away: self.below(2) == 0 },
            9 | 10 => Step::Make { host: self.below(3), target: self.below(5).min(3), arbiter: self.below(3) },
            11 => Step::Cancel { host: self.below(3), intent: self.below(3) },
            12 => Step::Done { intent: self.below(3) },
            _ => Step::Deliver { from: self.below(3), to: self.below(3), ahead: self.below(4) == 0, again: self.below(6) == 0 },
        }
    }
}

/// A machine's clock, in the engine's place for its own.
struct At(f64);

impl Clock for At {
    fn now(&self) -> f64 {
        self.0
    }
    fn time_of(&self, _ms: f64) -> String {
        "9:04 AM".into()
    }
}

#[derive(Clone)]
enum Frame {
    One(Arrived),
    Range(VerifiedCompacted),
}

/// The three machines, kept across the cases: each case claims in a folder
/// of its own, and all of its entries arrive before the next one starts.
struct Lab {
    n: Net3,
    project: String,
    cases: Cell<usize>,
}

impl Lab {
    fn db(&self, host: usize) -> &xenonet_store::Db {
        self.n.w(HOSTS[host]).setup.db.as_deref().unwrap()
    }

    fn top(&self, host: usize) -> String {
        self.n.dir.join(["studio/atlas", "laptop/work/atlas", "vm1/atlas"][host]).to_string_lossy().into_owned()
    }

    /// An agent as every machine names it.
    fn agt(&self, host: usize, agent: &str) -> String {
        if agent.starts_with("agt_") {
            agent.to_string()
        } else {
            self.n.agt(HOSTS[host], agent)
        }
    }

    /// Runs `steps`, then lets every entry arrive: what doesn't hold, if
    /// anything. Whatever came of it, the case leaves no claim behind.
    fn run(&self, steps: &[Step]) -> Result<(), String> {
        let mut c = Case {
            lab: self,
            dir: format!("case{}", self.cases.replace(self.cases.get() + 1)),
            time: now(),
            latest: 0.0,
            skew: [0.0; 3],
            intents: Vec::new(),
            frames: BTreeMap::new(),
        };
        for s in steps {
            c.step(*s);
        }
        c.settle();
        let held = c.claims_agree().and_then(|()| c.intents_agree()).and_then(|()| c.one_stands());
        for (host, agent) in AGENTS {
            c.engine(host, |e, x| e.release(x, agent, &Value::Null));
        }
        c.settle();
        held.and_then(|()| c.claims_agree()).and_then(|()| {
            let left: usize = (0..3).map(|h| c.claims(h, h).len()).sum();
            (left == 0).then_some(()).ok_or_else(|| format!("{left} claims outlived their release"))
        })
    }
}

/// An intent the case made: whether anyone cancelled it, and whether its
/// machine said it's done.
struct Made {
    id: String,
    cancelled: bool,
    done: bool,
}

struct Case<'a> {
    lab: &'a Lab,
    dir: String,
    /// The time, which passes only when a step says so: two machines that
    /// claim with no wait between them do at the same one.
    time: f64,
    /// The latest any machine's clock has said.
    latest: f64,
    skew: [f64; 3],
    intents: Vec<Made>,
    /// What each machine sent each other one that hasn't come, in order.
    frames: BTreeMap<(usize, usize), Vec<Frame>>,
}

/// A claim as every machine should hold it: its agent, path and when it was
/// made.
type Claimed = (String, String, String);

impl Case<'_> {
    fn clock(&mut self, host: usize) -> f64 {
        let t = self.time + self.skew[host];
        self.latest = self.latest.max(t);
        t
    }

    /// A call of the engine's at `host`, by its clock, and what it sent.
    fn engine<T>(&mut self, host: usize, f: impl FnOnce(&xenonet_engine::engine::Engine, &Collaborators<'_>) -> xenonet_engine::engine::Result<T>) -> T {
        let clock = At(self.clock(host));
        let w = self.lab.n.w(HOSTS[host]);
        let side = Side::new(w, None);
        let out = f(&w.engine, &Collaborators { clock: &clock, ..side.collaborators() }).map_err(|_| "the engine refused").unwrap();
        self.collect();
        out
    }

    /// Whom `agent`'s claim of `path` finds standing.
    fn claim(&mut self, agent: usize, path: usize, minutes: u64) -> String {
        let (host, me) = AGENTS[agent];
        let ask = json!({ "paths": [format!("{}/{}/{}", self.lab.top(host), self.dir, PATHS[path])], "minutes": minutes });
        let said = self.engine(host, |e, c| e.claim(c, me, &ask));
        self.lab.agt(host, said["first"].as_str().unwrap())
    }

    /// The entries the machines wrote since: kept on their author's side of
    /// the feed, as the node keeps them, and on their way to the others.
    /// What a gap asked for again is left out, since nothing here is lost.
    fn collect(&mut self) {
        let sent: Vec<(String, Outgoing)> = self.lab.n.hub.queue.lock().unwrap().drain(..).collect();
        for (from, out) in sent.into_iter().filter(|(_, o)| o.kind.fed() && matches!(o.to, To::All)) {
            let a = self.lab.n.arrived(&from, &out.body["entry"], out.authority);
            let from = HOSTS.iter().position(|h| *h == from).unwrap();
            self.wrote(from, &a.entry);
            for to in (0..3).filter(|t| *t != from) {
                self.frames.entry((from, to)).or_default().push(Frame::One(a.clone()));
            }
        }
    }

    fn wrote(&self, host: usize, e: &FeedEntry) {
        let w = self.lab.n.nets[HOSTS[host]].writer.lock().unwrap();
        let at = WriterAt { inc: w.inc(), kept: w.kept(), loose: w.loose(), link: w.link(), head: w.head() };
        self.lab.db(host).put_feed_writer(NET, &e.author, at, Some(e)).unwrap();
    }

    /// `host` compacts its feed as its node does.
    fn compact(&mut self, host: usize, away: bool) {
        let at = self.clock(host) as u64;
        let (lab, net) = (self.lab, &self.lab.n.nets[HOSTS[host]]);
        let inc = net.writer.lock().unwrap().inc();
        let held = lab.db(host).feed_out_after(NET, Pos::new(inc, 0), usize::MAX).unwrap();
        let open = open_set(&held, at);
        let live = live_set(&held, inc, at, |e| open.contains(&e.seq)).unwrap();
        if !drops(&held, &live) {
            return;
        }
        let e = net.writer.lock().unwrap().compact(net.key.as_ref(), at, &live).unwrap();
        net.kept.lock().unwrap().push(e.clone());
        self.wrote(host, &e);
        for to in (0..3).filter(|t| *t != host) {
            let queue = self.frames.entry((host, to)).or_default();
            let has = xenonet_net::feed::Feed::new(lab.db(to).feeds()).ack(&e.author, NET).unwrap().map_or(Pos::new(0, 0), |a| Pos::new(a.inc, a.high));
            match lab.db(host).feed_compacted(NET, has).unwrap() {
                Some(range) if away => *queue = vec![Frame::Range(range.verify(&net.key.public()).unwrap())],
                _ => queue.push(Frame::One(lab.n.arrived(HOSTS[host], &e.to_json(), None))),
            }
        }
    }

    fn take(&mut self, from: usize, to: usize, frame: Frame) {
        let w = self.lab.n.w(HOSTS[to]);
        xenonet_net::ground::within(NET, || match frame {
            Frame::One(a) => network::entry_in(w, a),
            Frame::Range(compacted) => network::compacted_in(w, CompactedIn { host: HOSTS[from].into(), compacted, window: true }),
        });
        self.collect();
    }

    fn step(&mut self, s: Step) {
        let lab = self.lab;
        match s {
            Step::Claim { agent, path, minutes } => drop(self.claim(agent, path, minutes)),
            Step::Release { agent, path } => {
                let (host, me) = AGENTS[agent];
                let paths = path.map_or(Value::Null, |p| json!([format!("{}/{}/{}", lab.top(host), self.dir, PATHS[p])]));
                self.engine(host, |e, c| e.release(c, me, &paths));
            }
            Step::Wait { minutes } => self.time += minutes as f64 * MINUTE,
            Step::Skew { host, minutes } => self.skew[host] = minutes as f64 * MINUTE,
            Step::Compact { host, away } => self.compact(host, away),
            Step::Make { host, target, arbiter } => {
                let ask =
                    json!({ "goal": "tidy the docs", "target": HOSTS.get(target).copied().unwrap_or("any"), "arbiter": HOSTS[arbiter], "project": lab.project, "delegation": DLG });
                let made = intents::make(lab.n.w(HOSTS[host]), &ask, true).map_err(|e| e.message).unwrap();
                self.intents.push(Made { id: made["id"].as_str().unwrap().into(), cancelled: false, done: false });
                self.collect();
            }
            Step::Cancel { host, intent } => {
                let Some(m) = self.intents.get_mut(intent) else { return };
                if lab.db(host).intent(&m.id).unwrap().is_some_and(|i| i.open()) {
                    intents::cancel(lab.n.w(HOSTS[host]), &m.id, true).map_err(|e| e.message).unwrap();
                    m.cancelled = true;
                    self.collect();
                }
            }
            Step::Done { intent } => {
                let Some(m) = self.intents.get_mut(intent) else { return };
                let Some((host, me)) =
                    AGENTS.into_iter().find(|(h, _)| lab.db(*h).intent(&m.id).unwrap().is_some_and(|i| i.state == "assigned" && i.worked_on() == Some(HOSTS[*h])))
                else {
                    return;
                };
                lab.db(host).set_intent_agent(&m.id, &lab.agt(host, me)).unwrap();
                let by = Reporter::Session { id: me.into(), attestation: Attestation::ProcessChecked };
                intents::report(lab.n.w(HOSTS[host]), by, &m.id, "done", &json!({ "outcome": "tidy" })).map_err(|e| e.message).unwrap();
                m.done = true;
                self.collect();
            }
            Step::Deliver { from, to, ahead, again } => {
                let Some(queue) = self.frames.get_mut(&(from, to)).filter(|q| !q.is_empty()) else { return };
                let at = usize::from(ahead && queue.len() > 1);
                let frame = if again { queue[at].clone() } else { queue.remove(at) };
                self.take(from, to, frame);
            }
        }
    }

    /// Everything on its way arrives, and what that sends.
    fn settle(&mut self) {
        while let Some((from, to)) = self.frames.iter().find(|(_, q)| !q.is_empty()).map(|(k, _)| *k) {
            let frame = self.frames.get_mut(&(from, to)).unwrap().remove(0);
            self.take(from, to, frame);
        }
    }

    /// Past every machine's clock, so a claim that ran out on one has on all.
    fn end(&self) -> f64 {
        self.latest + 1.0
    }

    /// The claims of the case that `at` holds of `of`'s.
    fn claims(&self, of: usize, at: usize) -> Vec<Claimed> {
        let rows = self.lab.n.w(HOSTS[at]).store.with(|s| s.claims_in(&self.lab.project, self.end())).unwrap();
        let mut out: Vec<Claimed> = rows
            .iter()
            .filter(|r| r.text("path").is_some_and(|p| p.starts_with(&format!("{}/", self.dir))) && r.text("host") == (of != at).then_some(HOSTS[of]))
            .map(|r| (self.lab.agt(at, r.text("agent").unwrap()), r.text("path").unwrap().to_string(), r.num("created_at").unwrap().to_string()))
            .collect();
        out.sort();
        out
    }

    /// Every machine holds of each other one the claims it holds itself.
    fn claims_agree(&self) -> Result<(), String> {
        for (of, whose) in HOSTS.iter().enumerate() {
            let own = self.claims(of, of);
            for at in (0..3).filter(|a| *a != of) {
                let held = self.claims(of, at);
                if held != own {
                    return Err(format!("{} holds {held:?} of {whose}'s claims, which are {own:?}", HOSTS[at]));
                }
            }
        }
        Ok(())
    }

    /// Every machine names the same claim as the one that stands on a path
    /// somebody holds. Asking claims the path too, later than all of them.
    fn one_stands(&mut self) -> Result<(), String> {
        self.skew = [0.0; 3];
        self.time = self.end();
        let held: Vec<String> = (0..3).flat_map(|h| self.claims(h, h)).map(|(_, p, _)| p).collect();
        let holds = |p: &str| held.iter().any(|h| *h == format!("{}/{p}", self.dir));
        // The folder and the file in it are one another's.
        let paths: Vec<usize> = (0..3).filter(|p| holds(PATHS[*p]) || (*p < 2 && (holds(PATHS[0]) || holds(PATHS[1])))).collect();
        for path in paths {
            let named: Vec<String> = [0, 2, 3].into_iter().map(|agent| self.claim(agent, path, 30)).collect();
            if named.iter().any(|x| *x != named[0]) {
                return Err(format!("the machines name {named:?} as who stands on {}", PATHS[path]));
            }
        }
        Ok(())
    }

    fn intents_agree(&self) -> Result<(), String> {
        for m in &self.intents {
            let rows: Vec<Option<IntentRow>> = (0..3).map(|h| self.lab.db(h).intent(&m.id).unwrap()).collect();
            let rows: Vec<IntentRow> = rows.into_iter().flatten().collect();
            let is: Vec<_> = rows.iter().map(|i| (i.state.as_str(), i.worked_on().unwrap_or("no one"))).collect();
            let all = |state: &str| rows.len() == 3 && rows.iter().all(|i| i.state == state);
            let mut given: Vec<_> = rows.iter().filter_map(|i| i.worked_on()).collect();
            given.sort_unstable();
            given.dedup();
            let right = match (m.cancelled, m.done) {
                (true, false) => all("cancelled"),
                // Whichever came first at each machine.
                (true, true) => rows.len() == 3 && rows.iter().all(|i| ["cancelled", "done"].contains(&i.state.as_str())),
                (false, true) => all("done") && given.len() == 1,
                (false, false) => all("assigned") && given.len() == 1,
            };
            if !right || given.len() > 1 {
                return Err(format!("an intent {} is {is:?} on the machines", if m.cancelled { "that was cancelled" } else { "nobody cancelled" }));
            }
        }
        Ok(())
    }
}

/// `steps` without all it can spare and still fail.
fn shrunk(lab: &Lab, mut steps: Vec<Step>) -> Vec<Step> {
    let mut cut = steps.len() / 2;
    while cut > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + cut).min(steps.len()));
            if lab.run(&fewer).is_err() {
                steps = fewer;
            } else {
                at += cut;
            }
        }
        cut /= 2;
    }
    steps
}

#[test]
fn every_machine_ends_with_the_same_claims_and_the_same_end_of_every_intent() {
    // The machines are made on a runtime that is gone by the time they're
    // driven, so an intent given to one waits there and starts nothing.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = {
        let _on = rt.enter();
        net3("coordination")
    };
    clone(&n.dir.join("vm1/atlas"), "git@github.com:acme/atlas.git", "main");
    rt.shutdown_background();
    let identity = |n: &Net3, host: &str| ground::governance(n.w(host)).unwrap().identity();
    let mut d = xenonet_net::identity::person::Delegation::standard(DLG.into(), now() as i64 + 24 * 3_600_000);
    d.devices = xenonet_net::identity::person::DeviceSet::All;
    identity(&n, "studio").delegate(true, d, now() as i64).unwrap();
    let lab = Lab { project: n.project(), cases: Cell::new(0), n };
    for (h, host) in HOSTS.iter().enumerate() {
        assert!(h == 0 || identity(&lab.n, host).adopt(&identity(&lab.n, "studio").chain()));
        assert_eq!(xenonet_service::compose::runtime::checkouts::project_of(lab.db(h), &lab.top(h)), Some(lab.project.clone()));
        intents::confirm_signed(lab.n.w(host), &lab.project).unwrap();
    }
    let from_env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let seed = from_env("XENONET_COORD_SEED").unwrap_or(1);
    for case in 0..from_env("XENONET_COORD_CASES").unwrap_or(60) {
        let mut r = Rng((seed << 32 | (case + 1)).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let steps: Vec<Step> = (0..40).map(|_| r.step()).collect();
        if lab.run(&steps).is_err() {
            let steps = shrunk(&lab, steps);
            panic!("seed {seed}, case {case}: {}\n{steps:#?}", lab.run(&steps).unwrap_err());
        }
    }
}
