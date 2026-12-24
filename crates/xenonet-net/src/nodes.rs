//! This machine in every network it is in (phase 5, commit 13): one node
//! per network (`node::Node`), each with its own chain, roster, feed
//! writer, settings and services, and what they share
//! (`node::Common`): the person here, one link/2 endpoint with one
//! connection per peer, the HLC and the entries taken lately.
//!
//! - Creating or joining a network adds a node; leaving one takes its node
//!   out, and the others go on as they were.
//! - What names a network (`--network <id|name>`, an `Outgoing`'s
//!   network, the network a body arrived in, through `ground::within`)
//!   goes to that network's node alone. With nothing named, a machine in
//!   one network uses it; one in several is asked to say which, except
//!   for what the engine sends with no network: presence goes into every
//!   network, each shown what is shared into it; a claim goes into each
//!   network its project is shared into; a body for a host goes to the
//!   network that host is in, and is refused when the host id names
//!   different machines in two networks; anything else goes to the first.
//! - The endpoint's relays are the ones every network lists (revision 9),
//!   so no network's members route through an operator another network
//!   chose; with none such, the person picks: the relays this machine
//!   adds of its own (`own_relays`) are for its own dials and its home,
//!   and an address record goes into a network carrying the home relay
//!   only when that network lists it.

use crate::files::Dir;
use crate::ground::{self, Facts, Governance};
use crate::identity::Identity;
use crate::node::{link2n, Common, Node, Options, Shared};
use crate::sink::SinkSlot;
use crate::{NetError, R};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, RwLock, Weak};
use tokio::task::JoinHandle;
use xenonet_model::ops::{Host, Kind, Me, Net, Outgoing, Reach, To};
use xenonet_os::sync::{Locked, ReadWrite};

/// The relays a machine whose networks list `lists` makes its home: the
/// ones every network lists, in the first list's order. A relay only some
/// networks list would carry the others' members' traffic through an
/// operator they didn't name, so it isn't taken (revision 9).
pub fn home(lists: &[Vec<String>]) -> Vec<String> {
    let Some((first, rest)) = lists.split_first() else { return Vec::new() };
    let mut out: Vec<String> = first.iter().filter(|u| rest.iter().all(|l| l.contains(u))).cloned().collect();
    out.dedup();
    out
}

/// n0's public relays, as iroh names them: the person's to pick, labelled
/// as n0's, never a default (rate-limited, run by n0).
pub fn n0_relays() -> Vec<String> {
    use iroh::defaults::prod::{AP_RELAY_HOSTNAME, EU_RELAY_HOSTNAME, NA_EAST_RELAY_HOSTNAME, NA_WEST_RELAY_HOSTNAME};
    [NA_EAST_RELAY_HOSTNAME, NA_WEST_RELAY_HOSTNAME, EU_RELAY_HOSTNAME, AP_RELAY_HOSTNAME].iter().map(|h| format!("https://{}", h.trim_end_matches('.'))).collect()
}

/// A relay as the person gives it: `n0` for n0's public relays, or the
/// URL of an iroh-relay (their own, say).
pub fn relay_urls(given: &str) -> R<Vec<String>> {
    let given = given.trim();
    if given.eq_ignore_ascii_case("n0") {
        return Ok(n0_relays());
    }
    let url = given.trim_end_matches('/').to_string();
    if !xenonet_log::network::is_relay_url(&url) {
        return Err(NetError::bad(format!("{given} isn't a relay's URL: give an iroh-relay's https:// address, or n0 for n0's public relays")));
    }
    Ok(vec![url])
}

/// Where a new transport key waits while its `rekey` entries go out.
const NEXT_KEY: &str = "host.key.next";

/// How long the members connected have to take a `rekey` entry before the
/// endpoint moves to the new key.
const REKEY_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

pub struct Nodes {
    this: Weak<Nodes>,
    opts: Options,
    sink: Arc<SinkSlot>,
    common: Arc<Common>,
    nets: RwLock<Vec<Arc<Node>>>,
    /// A node in no network: what reads of "the network" see while this
    /// machine is in none.
    empty: Arc<Node>,
    /// link/2's task, while it runs.
    link2: Mutex<Option<JoinHandle<()>>>,
    /// The look at every feed for a compaction due, every
    /// `compaction::EVERY_MS`, while the machine runs.
    compactor: Mutex<Option<JoinHandle<()>>>,
    /// Held across a read-modify-write of what a network is shown, so a share
    /// and an actor's removal never write over each other. Taken through
    /// `at_sharing`, inside the store's turn.
    sharing_lock: Mutex<()>,
}

/// A store from before every network got a sharing row lacks one only for
/// the first network (a later one was given "nothing" when it was adopted),
/// and a missing row then meant "everything": that row is written now, so
/// the network stays as it was. `networks` is in the order they were
/// adopted. Any other network with no row (lost, or never written) is left
/// without one and shown nothing, however often the store is opened. If the
/// store can't say or write, nothing is written, the safe side.
fn write_missing_first_row(persist: &dyn crate::persist::Persist, networks: &[crate::files::NetFile]) {
    if let Some(first) = networks.first() {
        if persist.sharing(&first.id).is_ok_and(|row| row.is_none()) {
            let _ = persist.put_sharing(&first.id, &crate::share::Sharing::All);
        }
    }
}

impl Nodes {
    /// Every network this machine is in, from `<state>/network` and the
    /// store, with a sink that takes what arrives; nothing runs until
    /// `start`.
    pub fn open(opts: Options, sink: Arc<SinkSlot>) -> R<Arc<Nodes>> {
        let dir = Dir::new(opts.dir.clone(), opts.persist.clone());
        let identity = Identity::open(dir.identity_dir(), opts.persist.clone(), opts.vault.clone())?;
        let common = Common::new(identity.clone());
        let mut nets = Vec::new();
        let found = dir.read_networks()?;
        write_missing_first_row(opts.persist.as_ref(), &found);
        for net in found {
            nets.push(Node::open_in(opts.clone(), sink.clone(), common.clone(), Some(net))?);
        }
        let empty = Node::open_in(opts.clone(), sink.clone(), common.clone(), None)?;
        let nodes = Arc::new_cyclic(|this| Nodes {
            this: this.clone(),
            opts,
            sink,
            common,
            nets: RwLock::new(nets),
            empty,
            link2: Mutex::new(None),
            compactor: Mutex::new(None),
            sharing_lock: Mutex::new(()),
        });
        nodes.listed();
        // What the person appends here, every network's other machines hear.
        let weak = Arc::downgrade(&nodes);
        identity.on_append(Box::new(move |e| {
            if let Some(n) = weak.upgrade() {
                for s in n.common.shareds() {
                    s.push_person(e.n);
                }
            }
        }));
        Ok(nodes)
    }

    fn listed(&self) {
        self.common.set_nets(self.nets.reading().iter().map(|n| Arc::downgrade(n.shared())).collect());
    }

    pub fn common(&self) -> &Arc<Common> {
        &self.common
    }

    pub fn sink(&self) -> &Arc<SinkSlot> {
        &self.sink
    }

    /// What the engine sends through.
    pub fn net(&self) -> Arc<dyn Net> {
        self.this.upgrade().expect("open") as Arc<dyn Net>
    }

    /// The node of every network this machine is in, first joined first.
    pub fn nodes(&self) -> Vec<Arc<Node>> {
        self.nets.reading().iter().filter(|n| n.shared().network().is_some()).cloned().collect()
    }

    /// The first network's node, or one in none.
    pub fn first(&self) -> Arc<Node> {
        self.nodes().into_iter().next().unwrap_or_else(|| self.empty.clone())
    }

    /// The node of the network `which` names, by its id or its name; with
    /// none named, the one network this machine is in. A machine in
    /// several is asked to say which.
    pub fn pick(&self, which: Option<&str>) -> R<Arc<Node>> {
        let nets = self.nodes();
        let Some(w) = which.map(str::trim).filter(|w| !w.is_empty()) else {
            return match nets.len() {
                0 => Err(NetError::new(409, "no-network", "this machine isn't in a XenoNet network")),
                1 => Ok(nets[0].clone()),
                _ => Err(NetError::new(409, "which-network", format!("this machine is in {} networks ({}): say which with --network <id|name>", nets.len(), names(&nets)))),
            };
        };
        if let Some(n) = nets.iter().find(|n| n.shared().network().is_some_and(|f| f.id == w)) {
            return Ok(n.clone());
        }
        let named: Vec<&Arc<Node>> = nets.iter().filter(|n| n.shared().network().is_some_and(|f| f.name == w)).collect();
        match named.as_slice() {
            [one] => Ok((*one).clone()),
            [] => {
                Err(NetError::new(404, "no-network", format!("this machine isn't in a network named {w} ({})", if nets.is_empty() { "it's in none".into() } else { names(&nets) })))
            }
            _ => Err(NetError::new(409, "which-network", format!("two networks here are named {w}: say which by its id"))),
        }
    }

    /// Starts each network's node, and link/2 for them all.
    pub fn start(&self) -> R<()> {
        for n in self.nodes() {
            n.start()?;
        }
        self.start_link2();
        let mut c = self.compactor.locked();
        if c.as_ref().is_none_or(JoinHandle::is_finished) {
            *c = Some(tokio::spawn(compact_clock(Arc::downgrade(&self.common))));
        }
        Ok(())
    }

    pub fn stop(&self) {
        for n in self.nodes() {
            n.stop();
        }
        if let Some(t) = self.link2.locked().take() {
            t.abort();
        }
        if let Some(t) = self.compactor.locked().take() {
            t.abort();
        }
        link2n::stop(&self.common);
    }

    fn start_link2(&self) {
        if self.nodes().is_empty() {
            return;
        }
        let mut task = self.link2.locked();
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            self.common.relays_due.notify_one();
            return;
        }
        *task = Some(tokio::spawn(supervise(self.this.clone())));
    }

    /// The relays the endpoint has: the ones every network lists and the
    /// ones this machine adds of its own.
    fn relays_wanted(&self) -> Vec<String> {
        let mut want = home(&self.relay_lists().into_iter().map(|(_, l)| l).collect::<Vec<_>>());
        for r in self.opts.persist.own_relays().unwrap_or_default() {
            if !want.contains(&r) {
                want.push(r);
            }
        }
        want
    }

    fn relay_lists(&self) -> Vec<(String, Vec<String>)> {
        self.common
            .shareds()
            .iter()
            .filter(|s| !s.is_removed())
            .filter_map(|s| Some((s.network()?.id, s.roster().view_ref().map(|v| v.relays.clone()).unwrap_or_default())))
            .collect()
    }

    /// How the home relay stands, as the state shows it: the relays every
    /// network lists (the endpoint's), this machine's own, the ones only
    /// some networks list, which the person may pick from by adding one of
    /// its own, and the networks that list none the endpoint has, which
    /// reach this machine only by a direct path or its own dial.
    pub fn relays_json(&self) -> Value {
        let lists = self.relay_lists();
        let every = home(&lists.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>());
        let own = self.opts.persist.own_relays().unwrap_or_default();
        let mut choose: Vec<String> = lists.iter().flat_map(|(_, l)| l.iter().cloned()).filter(|u| !every.contains(u) && !own.contains(u)).collect();
        choose.sort();
        choose.dedup();
        let has: Vec<String> = every.iter().chain(own.iter()).cloned().collect();
        let direct: Vec<String> = lists.iter().filter(|(_, l)| !l.iter().any(|u| has.contains(u))).map(|(n, _)| n.clone()).collect();
        let url = self.common.link2.reading().as_ref().and_then(|t| t.dial.home_relay(&has));
        json!({ "url": url, "every": every, "own": own, "choose": choose, "directOnly": direct, "n0": n0_relays() })
    }

    /// The relays this machine adds of its own, for its dials and its home,
    /// never listed in a chain: `add` puts one in, else it goes. A
    /// setting of this machine's, so yours from your terminal too.
    pub fn own_relay(&self, given: &str, add: bool) -> R<Value> {
        let urls = relay_urls(given)?;
        let mut own = self.opts.persist.own_relays()?;
        if add {
            for u in urls {
                if !own.contains(&u) {
                    own.push(u);
                }
            }
            if own.len() > xenonet_log::network::MAX_RELAYS {
                return Err(NetError::bad(format!("a machine adds at most {} relays of its own", xenonet_log::network::MAX_RELAYS)));
            }
        } else {
            own.retain(|u| !urls.contains(u));
        }
        self.opts.persist.put_own_relays(&own)?;
        self.common.relays_due.notify_one();
        Ok(self.state())
    }

    /// A relay (`given`: a URL, or n0) into the chain of the network
    /// `which` names (`add`, which widens: with the person's presence, so
    /// from the window) or out of it; with `mine`, into or out of the
    /// relays this machine adds of its own.
    pub async fn relay(&self, which: Option<&str>, given: &str, add: bool, mine: bool, at_window: bool) -> R<Value> {
        if mine {
            return self.own_relay(given, add);
        }
        let urls = relay_urls(given)?;
        let node = self.pick(which)?;
        let mut out = node.set_relays(&urls, add, at_window).await?;
        if out.get("proposed") == Some(&json!(true)) {
            let mut state = self.state();
            state["proposed"] = json!(true);
            out = state;
        } else {
            out = self.state();
        }
        Ok(out)
    }

    /// A member of the network `which` names as one of its mailboxes
    /// (`add`, which widens: with the person's presence, so from the
    /// window) or off them.
    pub async fn mailbox(&self, which: Option<&str>, host: &str, add: bool, at_window: bool) -> R<Value> {
        let node = self.pick(which)?;
        let out = node.set_mailboxes(host.trim(), add, at_window).await?;
        let mut state = self.state();
        if out.get("proposed") == Some(&json!(true)) {
            state["proposed"] = json!(true);
        }
        Ok(state)
    }

    /// A new transport key for this machine (`host.key`), in place of one
    /// that was copied, without taking it out of its networks: a `rekey`
    /// entry in every network's chain, under the machine signing key with
    /// the person's presence, so only from the window. The entries go to
    /// the members connected on the old key; once they've had `REKEY_GRACE`
    /// to arrive, the new key takes the old one's place in the file and
    /// the endpoint starts again on it, and the members refuse the old
    /// endpoint id from then on. A network with other members needs one of
    /// them connected, or nothing would tell them of the new key: the
    /// rest take the entry from any member, as every chain entry goes.
    pub async fn rekey(&self, at_window: bool) -> R<Value> {
        let nodes = self.nodes();
        if nodes.is_empty() {
            return Err(NetError::new(409, "no-network", "this machine isn't in a XenoNet network"));
        }
        if !at_window {
            return Err(crate::identity::not_at_window("A new network key"));
        }
        let t = self.common.link2.reading().clone();
        for n in &nodes {
            let s = n.shared();
            let Some(net) = s.network() else { continue };
            let others: Vec<crate::dial::PeerId> =
                s.roster().view_ref().map(|v| v.members.values().filter(|m| m.id != net.host).map(|m| crate::endpoint::peer_id(&m.keys)).collect()).unwrap_or_default();
            if !others.is_empty() && !others.iter().any(|p| t.as_ref().is_some_and(|t| t.links.is_connected(*p))) {
                return Err(NetError::new(
                    409,
                    "not-connected",
                    format!("none of {}'s other machines is connected: a new key is given while one is, so it can tell the rest", net.name),
                ));
            }
        }
        let file = self.opts.dir.join(crate::files::KEY);
        // Made once and kept beside the key until it takes its place, so a
        // rekey stopped half way gives the same key when it's done again.
        let next = self.opts.dir.join(NEXT_KEY);
        let fresh = Arc::new(crate::keys::HostKey::load_or_create(&next)?);
        let mut entries = Vec::new();
        for n in &nodes {
            entries.push((n.clone(), n.rekey_entry(*fresh.public(), at_window).await?));
        }
        for (n, e) in entries {
            n.submit_rekey(e)?;
        }
        tokio::time::sleep(REKEY_GRACE).await;
        std::fs::rename(&next, &file)?;
        for s in self.common.shareds() {
            s.set_key(fresh.clone());
        }
        // The window's key is certified for the old endpoint id.
        *self.common.window.locked() = None;
        self.common.restart.store(true, std::sync::atomic::Ordering::SeqCst);
        self.common.relays_due.notify_one();
        if let Some(s) = self.common.shareds().into_iter().next() {
            s.log("net.rekey", &format!("this machine has a new network key, {}: its old one is refused from now on", fresh.key_id()));
        }
        Ok(self.state())
    }

    /// How this machine finds its networks' members on the LAN: by mDNS
    /// when the person turned it on, never until they answered (the
    /// machine's own default, `Options::lan`, which is off then).
    pub fn lan(&self) -> crate::endpoint::LanLookup {
        lan_of(self.opts.persist.lan().ok().flatten(), self.opts.lan)
    }

    /// The person's answer to mDNS on the LAN for link/2, a setting of this
    /// machine: on announces its endpoint id, which stays the same, on
    /// every LAN it joins, so it's theirs to give. The endpoint starts
    /// again with it when it changed.
    pub fn set_lan(&self, on: bool) -> R<Value> {
        let had = self.lan();
        self.opts.persist.put_lan(on)?;
        if self.lan() != had && self.common.link2.reading().is_some() {
            self.common.restart.store(true, std::sync::atomic::Ordering::SeqCst);
            self.common.relays_due.notify_one();
        }
        Ok(self.state())
    }

    /// Whether a window host that takes this machine's load is connected
    /// now, so the service reads its load only then.
    pub fn wants_load(&self) -> bool {
        link2n::wants_load(&self.common)
    }

    /// This machine's load (system/v1) to the connected window hosts of
    /// the networks that share it.
    pub fn send_load(&self, reading: &Value) {
        link2n::link2_load(&self.common, reading);
    }

    /// The machine another machine's agent is on, by the agt_ its
    /// presence lists it by.
    pub fn host_of_agent(&self, id: &str) -> Option<String> {
        self.common.shareds().iter().find_map(|s| s.host_of_agent(id))
    }

    /// The latest load each other machine of this one's networks sent.
    pub fn loads(&self) -> Vec<Value> {
        link2n::loads(&self.common)
    }

    /// What the person shares into the network `which` names: `sharing` is
    /// "all" or a list of project ids and actors (`actor:<slug>`). Sharing more publishes what another
    /// network's members see, so it's the window's; less is done anywhere.
    /// Each peer is sent this machine's presence whole again at once, shown
    /// what it may see now.
    pub fn share(&self, which: Option<&str>, sharing: &Value, at_window: bool, has_actor: &dyn Fn(&str) -> bool) -> R<Value> {
        let to = crate::share::Sharing::parse(sharing).ok_or_else(|| NetError::bad("sharing is \"all\" or a list of project ids (prj_…) and actors (actor:<slug>)"))?;
        self.at_sharing(|| {
            // Actors shared by name are ones this machine has, and never you: asked
            // here, under the lock a removal's unsharing takes, so one removed
            // meanwhile isn't shared after it.
            if let crate::share::Sharing::Projects(p) = &to {
                if let Some(slug) = p.iter().filter_map(|e| e.strip_prefix("actor:")).find(|slug| *slug == "you" || !has_actor(&format!("actor:{slug}"))) {
                    return Err(NetError::bad(format!("this machine has no actor {slug} to share")));
                }
            }
            let node = self.pick(which)?;
            let s = node.shared();
            let net = s.network().ok_or_else(|| NetError::new(409, "no-network", "this machine isn't in that network"))?;
            let had = s.sharing(&net.id);
            let widens = match (&had, &to) {
                (_, crate::share::Sharing::Projects(p)) if p.is_empty() => false,
                (crate::share::Sharing::All, _) => false,
                (crate::share::Sharing::Projects(_), crate::share::Sharing::All) => true,
                (crate::share::Sharing::Projects(a), crate::share::Sharing::Projects(b)) => !b.is_subset(a),
            };
            if widens && !at_window {
                return Err(crate::identity::not_at_window("sharing more projects into a network"));
            }
            self.opts.persist.put_sharing(&net.id, &to)?;
            s.log("net.sharing", &format!("what {} sees of this machine changed", net.name));
            Ok(())
        })?;
        self.sharing_changed();
        Ok(self.state())
    }

    /// `xenonet net create`: a new network, beside any this machine is in
    /// already, with the relay the person names (`relay`: their own
    /// iroh-relay's URL, n0 for n0's public ones, or none).
    pub async fn create(&self, name: &str, host: &str, relay: Option<&str>, mdns: Option<bool>, at_window: bool) -> R<Value> {
        let relays = relay.map(str::trim).filter(|r| !r.is_empty()).map(relay_urls).transpose()?;
        if self.nodes().iter().any(|n| n.shared().network().is_some_and(|f| f.name == name.trim())) {
            return Err(NetError::new(409, "taken", format!("this machine is in a network named {} already: give the new one another name", name.trim())));
        }
        // The question of mDNS is asked when the network is set up; the
        // answer is the machine's, kept before its endpoint starts.
        if let Some(on) = mdns {
            self.set_lan(on)?;
        }
        let fresh = Node::open_in(self.opts.clone(), self.sink.clone(), self.common.clone(), None)?;
        fresh.create(name, host, at_window)?;
        self.added(fresh.clone());
        if let Some(urls) = relays {
            if let Err(e) = fresh.set_relays(&urls, true, at_window).await {
                fresh.shared().log("net.create", &format!("the network was made, without its relay: {}", e.message));
                let mut out = self.state();
                out["relayRefused"] = json!(e.message);
                return Ok(out);
            }
        }
        Ok(self.state())
    }

    /// `xenonet net join <invite> <code>` over join/2: one network more.
    pub async fn join_invite(&self, invite: &str, code: &str, at: Option<&str>, lan: bool) -> R<Value> {
        let inv = crate::join::Invite::parse(invite)?;
        if let Some(n) = self.common.shared_of(&inv.network).and_then(|s| s.network()) {
            return Err(NetError::new(409, "in-network", format!("this machine is in the network {} already, as {}", n.name, n.host)));
        }
        let fresh = Node::open_in(self.opts.clone(), self.sink.clone(), self.common.clone(), None)?;
        fresh.join_invite(invite, code, at, lan).await?;
        self.added(fresh);
        Ok(self.state())
    }

    fn added(&self, node: Arc<Node>) {
        self.nets.writing().push(node.clone());
        self.listed();
        self.start_link2();
        // Its members kept connected now it's listed, where link/2 runs
        // already for another network.
        node.shared().members_changed();
        self.common.take_joined();
    }

    /// `xenonet net leave`: the network `which` names goes; the others stay
    /// as they were.
    pub fn leave(&self, which: Option<&str>, force: bool) -> R<Value> {
        let node = self.pick(which)?;
        let out = node.leave(force)?;
        self.nets.writing().retain(|n| !Arc::ptr_eq(n, &node));
        self.listed();
        if self.nodes().is_empty() {
            if let Some(t) = self.link2.locked().take() {
                t.abort();
            }
            link2n::stop(&self.common);
        } else {
            for n in self.common.shareds() {
                n.members_changed();
            }
        }
        Ok(out)
    }

    /// `network/state/v1`: the first network at the top, as the page and
    /// the command read it, and every network in `networks`, each with
    /// this machine's host id in it and its own members, link and settings.
    pub fn state(&self) -> Value {
        let states: Vec<Value> = self.nodes().iter().map(|n| n.state()).collect();
        let mut out = states.first().cloned().unwrap_or_else(|| self.empty.state());
        out["networks"] = Value::Array(states.iter().map(Node::network_of).collect());
        out["relaysHere"] = self.relays_json();
        out["mdns"] = json!(match self.opts.persist.lan().ok().flatten() {
            Some(true) => "on",
            Some(false) => "off",
            None => "unasked",
        });
        out
    }

    /// The network a call is in: the one the body in hand arrived in
    /// (`ground::within`), else the one network this machine is in. A call
    /// in no frame from a machine in several networks is in none of them,
    /// and so is one in a frame of a network this machine isn't in. What it
    /// decides, it decides on no network's chain; what it reads of the
    /// settings, it reads as `narrowest` does.
    fn current(&self) -> Option<Arc<Shared>> {
        match ground::current() {
            Some(n) => self.common.shared_of(&n),
            None => {
                // A network this machine was removed from no longer counts:
                // with one other, this machine is in one network. (In none
                // but a removed one, that one still names it.)
                let mut all = self.common.shareds();
                if all.len() > 1 {
                    all.retain(|s| !s.is_removed());
                }
                (all.len() == 1).then(|| all.remove(0))
            }
        }
    }

    /// The network that names this machine when nothing decides on it: the
    /// call's own, else the one joined first (`Net::me`).
    fn named(&self) -> Option<Arc<Shared>> {
        self.current().or_else(|| self.common.shareds().into_iter().next())
    }
}

/// The LAN lookup the endpoint runs with: the person's answer, or the
/// machine's default until they gave one.
pub fn lan_of(answer: Option<bool>, default: crate::endpoint::LanLookup) -> crate::endpoint::LanLookup {
    match answer {
        Some(true) => crate::endpoint::LanLookup::On,
        Some(false) => crate::endpoint::LanLookup::Off,
        None => default,
    }
}

fn names(nets: &[Arc<Node>]) -> String {
    nets.iter().filter_map(|n| n.shared().network()).map(|f| format!("{} ({})", f.name, f.id)).collect::<Vec<_>>().join(", ")
}

// Every `compaction::EVERY_MS`, each network's feed of this machine's is
// compacted when that's due: entries whose retention ran out while nothing
// was written go then.
async fn compact_clock(common: Weak<Common>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(crate::compaction::EVERY_MS)).await;
        let Some(c) = common.upgrade() else { return };
        for s in c.shareds() {
            s.compact_if_due(true);
        }
    }
}

// link/2 for every network, started again when the relays it needs go
// from none to some or back; told of relay changes otherwise.
async fn supervise(nodes: Weak<Nodes>) {
    loop {
        let (common, mut have, task) = {
            let Some(n) = nodes.upgrade() else { return };
            let want = n.relays_wanted();
            (n.common.clone(), want.clone(), tokio::spawn(link2n::run(Arc::downgrade(&n.common), want, n.lan())))
        };
        let restart = loop {
            common.relays_due.notified().await;
            let Some(n) = nodes.upgrade() else {
                task.abort();
                return;
            };
            if common.restart.swap(false, std::sync::atomic::Ordering::SeqCst) {
                break true;
            }
            let want = n.relays_wanted();
            if want == have {
                continue;
            }
            let Some(t) = common.link2.reading().clone() else { continue };
            let relays = link2n::relays_of(&want);
            match t.dial.set_relays(relays).await {
                Ok(()) => have = want,
                Err(e) if e.code == "restart-needed" => break true,
                Err(e) => {
                    if let Some(s) = common.shareds().into_iter().next() {
                        s.log("net.link2", &format!("the relays weren't taken: {}", e.message));
                    }
                    have = want;
                }
            }
        };
        if restart {
            // What the ended task held of the endpoint goes with it, and the
            // endpoint closes: the next takes its port, where the others
            // know this machine.
            task.abort();
            let _ = task.await;
            link2n::stopped(&common).await;
        }
    }
}

/// Whether a network shown `sharing` is shown what `out` is about: a
/// claim's project, a handoff's project (a handoff that names none is for
/// whatever takes it, shown only where everything is). What is about no
/// project is nobody's to hold back.
fn shown_in(out: &Outgoing, sharing: &crate::share::Sharing) -> bool {
    match out.kind {
        Kind::Claims => sharing.shows_project(out.body.get("project").and_then(Value::as_str).unwrap_or("")),
        Kind::Handoff => match out.body.pointer("/to/projectKey").and_then(Value::as_str) {
            Some(p) => sharing.shows_project(p),
            None => *sharing == crate::share::Sharing::All,
        },
        _ => true,
    }
}

/// Whether `s`, a network, can take `out`: a handoff that names the one
/// machine it is for goes only into networks that machine is in.
fn holds_target(out: &Outgoing, s: &Shared) -> bool {
    match (out.kind, out.body.get("for").and_then(Value::as_str)) {
        (Kind::Handoff, Some(h)) => s.roster().view_ref().is_some_and(|v| v.member(h).is_some()),
        _ => true,
    }
}

impl Nodes {
    /// `f` with `sharing_lock` held, and the store's turn taken before it: a
    /// registered actor is removed inside a store transaction, which unshares
    /// it, so a share that held the lock while it waited for the store would
    /// have both wait for good. What `f` kept goes again when it fails.
    fn at_sharing(&self, f: impl FnOnce() -> R<()>) -> R<()> {
        let mut f = Some(f);
        self.opts.persist.in_turn(&mut || {
            let _held = self.sharing_lock.locked();
            f.take().map_or(Ok(()), |f| f())
        })
    }

    /// Each peer is sent this machine's presence again, as its sharing shows
    /// it now.
    fn sharing_changed(&self) {
        link2n::presence_again(&self.common);
        xenonet_model::ops::Sink::gap(self.sink.as_ref());
    }

    /// The actor `slug` out of every network's sharing, for a caller in
    /// `at_sharing`: whether one named it.
    fn unshare_actor_held(&self, slug: &str) -> R<bool> {
        let key = crate::share::actor_key(slug);
        let mut changed = false;
        // Every network this machine has a record of, not only those loaded.
        for file in self.opts.persist.networks()? {
            let crate::share::Sharing::Projects(mut kept) = self.opts.persist.sharing(&file.id)?.unwrap_or_else(|| crate::share::Sharing::default_for(false)) else {
                continue;
            };
            if kept.remove(&key) {
                self.opts
                    .persist
                    .put_sharing(&file.id, &crate::share::Sharing::Projects(kept))
                    .map_err(|e| NetError::internal(format!("{} still shows the actor {slug}: {}", file.name, e.message)))?;
                changed = true;
            }
        }
        Ok(changed)
    }
}

impl Net for Nodes {
    /// Takes the actor `slug` out of what every network is shown, as its
    /// removal does: a share is by name, so an actor made later under the
    /// same slug must not inherit it. Narrowing needs no presence. Each peer
    /// whose view changed is sent this machine's presence again.
    fn unshare_actor(&self, slug: &str) -> Result<(), String> {
        self.unshare_actor_then(slug, &mut || Ok(()))
    }

    fn unshare_actor_then(&self, slug: &str, then: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let mut changed = false;
        self.at_sharing(|| {
            changed = self.unshare_actor_held(slug)?;
            then().map_err(NetError::internal)
        })
        .map_err(|e| e.message)?;
        if changed {
            self.sharing_changed();
        }
        Ok(())
    }
    fn networks(&self) -> Vec<Me> {
        self.common.shareds().iter().filter_map(|s| s.network()).map(|n| Me { network: n.id, name: n.name, host: n.host }).collect()
    }

    fn me(&self) -> Option<Me> {
        let s = self.named()?;
        let n = s.network()?;
        Some(Me { network: n.id, name: n.name, host: n.host })
    }

    fn live_networks(&self) -> Vec<Me> {
        self.common.shareds().iter().filter(|s| !s.is_removed()).filter_map(|s| s.network()).map(|n| Me { network: n.id, name: n.name, host: n.host }).collect()
    }

    fn networks_for(&self, project: Option<&str>) -> Vec<String> {
        self.common.shareds().iter().flat_map(|s| Net::networks_for(s.as_ref(), project)).collect()
    }

    fn networks_for_actor(&self, slug: &str) -> Vec<String> {
        self.common.shareds().iter().flat_map(|s| Net::networks_for_actor(s.as_ref(), slug)).collect()
    }

    fn networks_with(&self, host: &str) -> Vec<String> {
        self.common.shareds().iter().flat_map(|s| Net::networks_with(s.as_ref(), host)).collect()
    }

    fn networks_of_machine(&self, host: &str) -> Vec<String> {
        let shareds = self.common.shareds();
        let Some(machine) = shareds.iter().find_map(|s| s.roster().view_ref().and_then(|v| v.member(host).map(|m| m.machine.id()))) else { return Vec::new() };
        shareds
            .iter()
            .filter(|s| !s.is_removed())
            .filter_map(|s| {
                let net = s.network()?;
                s.roster().view_ref()?.by_machine(&machine)?;
                Some(net.id.clone())
            })
            .collect()
    }

    fn hosts(&self) -> Vec<Host> {
        let mut out: Vec<Host> = Vec::new();
        for s in self.common.shareds() {
            for h in Net::hosts(s.as_ref()) {
                if !out.iter().any(|o| o.id == h.id) {
                    out.push(h);
                }
            }
        }
        out
    }

    fn hosts_in(&self, network: &str) -> Vec<Host> {
        self.common.shared_of(network).map(|s| Net::hosts(s.as_ref())).unwrap_or_default()
    }

    fn send(&self, out: Outgoing) -> Result<(), String> {
        let nets = self.common.shareds();
        if nets.is_empty() {
            return Err("this machine isn't in a XenoNet network".into());
        }
        // A network named, or the one the body in hand came in: there alone.
        if let Some(id) = out.network.clone().or_else(ground::current) {
            let s = self.common.shared_of(&id).ok_or_else(|| format!("this machine isn't in {id}"))?;
            // What is about a project goes only into a network shown it,
            // in a frame's network too.
            if !shown_in(&out, &s.sharing(&id)) || !holds_target(&out, &s) {
                return Ok(());
            }
            let presence = (out.kind == Kind::Presence).then(|| out.body.clone());
            s.send(out.within(id))?;
            if let Some(body) = presence {
                link2n::link2_presence(&self.common, &body);
            }
            return Ok(());
        }
        match out.kind {
            // Into every network, each shown what is shared with its
            // members; once on link/2 for each peer.
            Kind::Presence => {
                let body = out.body.clone();
                let mut sent = 0;
                let mut why = String::new();
                for s in &nets {
                    let Some(id) = s.network().map(|n| n.id) else { continue };
                    match s.send(Outgoing { network: Some(id), ..out.clone() }) {
                        Ok(()) => sent += 1,
                        Err(e) => why = e,
                    }
                }
                link2n::link2_presence(&self.common, &body);
                if sent == 0 {
                    return Err(why);
                }
                Ok(())
            }
            // Into each network its project is shared into; a handoff
            // that names no project only into a network shown everything.
            Kind::Claims | Kind::Handoff => {
                for s in &nets {
                    let Some(id) = s.network().map(|n| n.id) else { continue };
                    if !s.is_removed() && shown_in(&out, &s.sharing(&id)) && holds_target(&out, s) {
                        s.send(Outgoing { network: Some(id), ..out.clone() })?;
                    }
                }
                Ok(())
            }
            _ => match &out.to {
                To::Host(h) => {
                    let holding: Vec<(&Arc<Shared>, String)> =
                        nets.iter().filter(|s| !s.is_removed()).filter_map(|s| Some((s, s.roster().view_ref()?.member(h)?.machine.id()))).collect();
                    let Some((s, machine)) = holding.first() else { return Err(format!("{h} isn't in a network this machine is in")) };
                    if holding.iter().any(|(_, m)| m != machine) {
                        return Err(format!("{h} names different machines in this machine's networks: the network has to be named"));
                    }
                    let id = s.network().map(|n| n.id).ok_or("this machine is leaving that network")?;
                    s.send(out.within(id))
                }
                // One network, or none named: with several, a body for
                // everyone has to say which of them it is for.
                To::All => {
                    // One it was removed from doesn't make it several.
                    let live: Vec<&Arc<Shared>> = nets.iter().filter(|s| !s.is_removed()).collect();
                    let live = if live.is_empty() { nets.iter().collect() } else { live };
                    let [s] = live.as_slice() else {
                        return Err(format!("this machine is in several networks ({}), so a body for everyone has to name the one it goes in", live.len()));
                    };
                    let id = s.network().map(|n| n.id).ok_or("this machine is leaving that network")?;
                    s.send(out.within(id))
                }
            },
        }
    }

    // A call in no network, from a machine in several, reads the narrowest
    // of them: titles only if any network asks for it, load shared only if
    // every network takes it, a window host only where it is one in all,
    // and no roster head, which is a network's own.
    fn roster_head(&self) -> Option<String> {
        self.current().and_then(|s| Net::roster_head(s.as_ref()))
    }

    fn titles_only(&self) -> bool {
        match self.current() {
            Some(s) => Net::titles_only(s.as_ref()),
            None => self.common.shareds().iter().filter(|s| !s.is_removed()).any(|s| Net::titles_only(s.as_ref())),
        }
    }

    fn share_load(&self) -> bool {
        match self.current() {
            Some(s) => Net::share_load(s.as_ref()),
            None => self.common.shareds().iter().filter(|s| !s.is_removed()).all(|s| Net::share_load(s.as_ref())),
        }
    }

    fn is_window_host(&self) -> bool {
        match self.current() {
            Some(s) => Net::is_window_host(s.as_ref()),
            None => {
                let all: Vec<_> = self.common.shareds().into_iter().filter(|s| !s.is_removed()).collect();
                !all.is_empty() && all.iter().all(|s| Net::is_window_host(s.as_ref()))
            }
        }
    }

    fn reach(&self) -> Reach {
        match self.current() {
            Some(s) => Net::reach(s.as_ref()),
            None => Reach::narrowest(&self.common.shareds().iter().filter(|s| !s.is_removed()).map(|s| Net::reach(s.as_ref())).collect::<Vec<_>>()),
        }
    }

    fn host_can(&self, host: &str, what: &str) -> bool {
        self.common.shareds().iter().any(|s| Net::host_can(s.as_ref(), host, what))
    }

    fn ack(&self, network: &str, host: &str, inc: u64, high: u64) {
        if let Some(s) = self.common.shared_of(network) {
            Net::ack(s.as_ref(), network, host, inc, high);
        }
    }

    fn want(&self, network: &str, host: &str, inc: u64, from: u64, held: (u64, u64)) {
        if let Some(s) = self.common.shared_of(network) {
            Net::want(s.as_ref(), network, host, inc, from, held);
        }
    }
}

/// The governance an act is decided on: the chain of the network it came
/// in (`ground::within`), else the one network this machine is in. In no
/// frame, with several networks, an act is decided on no network's chain.
impl Governance for Nodes {
    fn facts(&self) -> Facts {
        match self.current() {
            Some(s) => s.facts(),
            None => {
                // In no frame, with several networks, no chain decides: the
                // narrowest settings of the networks this machine is in
                // do, so a call that names none is never freer than the
                // strictest of them. (Not those it was removed from.)
                let mut facts = self.empty.shared().facts();
                let mut all = self.common.shareds();
                if all.iter().any(|s| !s.is_removed()) {
                    all.retain(|s| !s.is_removed());
                }
                if !all.is_empty() {
                    let settings: Vec<_> = all.iter().map(|s| xenonet_authz::Ground::settings(&s.facts(), None)).collect();
                    facts.narrowed = Some(ground::narrowest(&settings));
                }
                facts
            }
        }
    }
    fn identity(&self) -> Arc<Identity> {
        self.common.identity.clone()
    }
    /// A network this machine isn't in is shown nothing.
    fn sharing(&self, network: &str) -> crate::share::Sharing {
        self.common.shared_of(network).map_or_else(|| crate::share::Sharing::default_for(false), |s| s.sharing(network))
    }
    fn host_of_machine(&self, machine: &str) -> Option<String> {
        let mut nets = self.common.shareds();
        if let Some(now) = ground::current() {
            nets.sort_by_key(|s| s.network().is_none_or(|n| n.id != now));
        }
        nets.iter().find_map(|s| s.roster().view_ref()?.members.values().find(|m| m.machine.id() == machine).map(|m| m.id.clone()))
    }
    fn want_person(&self, host: &str, person: &str) {
        let s = self.current().filter(|s| s.roster().view_ref().is_some_and(|v| v.member(host).is_some()));
        let s = s.or_else(|| self.common.shareds().into_iter().find(|s| s.roster().view_ref().is_some_and(|v| v.member(host).is_some())));
        if let Some(s) = s {
            s.want_person(host, person);
        }
    }
}

impl Drop for Nodes {
    fn drop(&mut self) {
        if let Some(t) = self.link2.locked().take() {
            t.abort();
        }
    }
}

#[cfg(test)]
#[path = "node_sim_tests.rs"]
mod sim_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn net(id: &str) -> crate::files::NetFile {
        crate::files::NetFile { id: id.into(), name: id.into(), host: "me".into(), founder: "me".into(), titles_only: false, share_load: true, joined: 0 }
    }

    #[test]
    fn opening_a_store_with_no_rows_shows_the_first_network_everything_and_no_other_anything() {
        use crate::persist::{Memory, Persist};
        use crate::share::Sharing;
        let kept = Memory::default();
        let (a, b) = (net("net_a"), net("net_b"));
        kept.put_network(&a).unwrap();
        kept.put_network(&b).unwrap();
        for _ in 0..2 {
            write_missing_first_row(&kept, &[a.clone(), b.clone()]);
            assert_eq!(kept.sharing("net_a").unwrap(), Some(Sharing::All));
            assert_eq!(kept.sharing("net_b").unwrap(), None, "a later network with no row is shown nothing, however often it opens");
        }
        // The second's explicit row is left alone, and a row the person
        // narrowed on the first stays narrowed.
        kept.put_sharing("net_b", &Sharing::Projects(["prj_x".to_string()].into())).unwrap();
        kept.put_sharing("net_a", &Sharing::default_for(false)).unwrap();
        write_missing_first_row(&kept, &[a, b]);
        assert_eq!(kept.sharing("net_a").unwrap(), Some(Sharing::default_for(false)));
        assert_eq!(kept.sharing("net_b").unwrap(), Some(Sharing::Projects(["prj_x".to_string()].into())));
    }

    #[test]
    fn a_second_networks_lost_row_stays_lost_when_the_store_is_opened() {
        use crate::persist::{Memory, Persist};
        use crate::share::Sharing;
        let kept = Memory::default();
        let (a, b) = (net("net_a"), net("net_b"));
        kept.put_network(&a).unwrap();
        kept.put_network(&b).unwrap();
        kept.put_sharing("net_a", &Sharing::All).unwrap();
        kept.put_sharing("net_b", &Sharing::default_for(false)).unwrap();
        // net_b's row goes (Memory forgets whole networks only, so put it back).
        let networks = kept.networks().unwrap();
        kept.forget("net_b").unwrap();
        kept.put_network(&b).unwrap();
        write_missing_first_row(&kept, &networks);
        assert_eq!(kept.sharing("net_b").unwrap(), None, "still shown nothing");
        assert_eq!(kept.sharing("net_a").unwrap(), Some(Sharing::All));
    }

    #[test]
    fn the_home_relay_is_one_every_network_lists() {
        let a = "https://relay.a.example".to_string();
        let b = "https://relay.b.example".to_string();
        assert_eq!(home(&[vec![a.clone(), b.clone()], vec![b.clone()]]), vec![b.clone()]);
        assert_eq!(home(&[vec![a.clone()], vec![b.clone()]]), Vec::<String>::new(), "no relay both list: none, never one network's");
        assert_eq!(home(&[vec![a.clone()], vec![]]), Vec::<String>::new(), "a network with no relay keeps the machine off every relay");
        assert_eq!(home(&[vec![a.clone(), b.clone()]]), vec![a, b]);
        assert_eq!(home(&[]), Vec::<String>::new());
    }

    #[test]
    fn mdns_runs_only_when_the_person_turned_it_on() {
        use crate::endpoint::{lookups, LanLookup};
        assert_eq!(lan_of(None, LanLookup::Unasked), LanLookup::Unasked);
        assert_eq!(lookups(lan_of(None, LanLookup::Unasked)).len(), 1, "unasked is off");
        assert_eq!(lan_of(Some(false), LanLookup::Unasked), LanLookup::Off);
        assert_eq!(lan_of(Some(true), LanLookup::Unasked), LanLookup::On);
        assert_eq!(lan_of(Some(true), LanLookup::Off), LanLookup::On, "the answer wins over the default");
        assert_eq!(lookups(lan_of(Some(true), LanLookup::Unasked)), [iroh::address_lookup::MemoryLookup::PROVENANCE, iroh_mdns_address_lookup::NAME]);
    }

    #[test]
    fn a_relay_is_the_persons_own_url_or_n0s_named_as_such() {
        assert_eq!(relay_urls("https://relay.example.net/").unwrap(), vec!["https://relay.example.net".to_string()]);
        assert_eq!(relay_urls("N0").unwrap(), n0_relays());
        assert!(n0_relays().iter().all(|u| u.starts_with("https://") && u.ends_with(".relay.n0.iroh.link")), "{:?}", n0_relays());
        assert!(relay_urls("relay.example.net").is_err(), "a URL with its scheme");
        assert!(relay_urls("https://user@relay.example.net").is_err());
    }
}
