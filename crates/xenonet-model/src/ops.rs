//! The coordination operations: what one XenoNet tells another, and what
//! an agent or actor asks of the engine (docs/design/direction.md, "Domain
//! model"). An operation's body is one of the network documents
//! (`crate::network`); its kind says which, and whether it's kept for a
//! host that's away.
//!
//! It's also the seam between the engine and the network
//! (docs/design/network.md, section 6): the bodies the engine sends and
//! receives (`Outgoing`, `Incoming`), this machine and the other hosts as
//! the link sees them (`Me`, `Host`, `Reach`), and the traits each side
//! implements (`Net`, the network as the engine sees it, which xenonet-net
//! puts its link behind; and `Sink`, what the network calls in the
//! engine). Frames, keys, sealing,
//! the roster and link/2 live behind it, in xenonet-net. With no
//! network, `NoNet` is behind it and every local path is unchanged.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a body is, and so which frame kind carries it: a message, a
/// receipt and a handoff are entries in this machine's feed
/// (xenonet-log's `feed`), which `message` frames carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Which agents are on a host and what each is doing.
    Presence,
    /// The files a host's agents have claimed.
    Claims,
    /// A message from an agent to one on another host.
    Message,
    /// What became of a message on the host it went to.
    Receipt,
    /// Work handed from one agent to another.
    Handoff,
    /// The person's action on another host: an answer, a start, a setting.
    Operator,
    /// An intent the person made here, or their cancel of one.
    Intent,
    /// The maker's machine giving an intent to the machine it names.
    Assign,
    /// How an intent worked here stands: started, a note, done.
    Report,
}

impl Kind {
    pub const ALL: [Self; 9] = [Self::Presence, Self::Claims, Self::Message, Self::Receipt, Self::Handoff, Self::Operator, Self::Intent, Self::Assign, Self::Report];

    /// Its name, and the schema's folder; the frame kind on the wire for
    /// what isn't a feed entry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Presence => "presence",
            Self::Claims => "claims",
            Self::Message => "message",
            Self::Receipt => "receipt",
            Self::Handoff => "handoff",
            Self::Operator => "operator",
            Self::Intent => "intent",
            Self::Assign => "assign",
            Self::Report => "report",
        }
    }

    pub fn parse(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == kind)
    }

    /// Whether it's kept for a host that's away. Presence isn't
    /// kept: a full set goes when the host is back.
    pub fn queued(self) -> bool {
        !matches!(self, Self::Presence)
    }

    /// Whether it travels as an entry of this machine's feed: a message
    /// and a receipt loose, each taken once by its id, and a claim, a
    /// handoff and an intent's entries kept, in the feed's gapless
    /// sequence to every member.
    pub fn fed(self) -> bool {
        matches!(self, Self::Message | Self::Receipt | Self::Claims | Self::Handoff | Self::Intent | Self::Assign | Self::Report)
    }

    /// The schema of a body of this kind: a message's is the body of its
    /// feed entry, and the person's answer is at v2, which carries the
    /// act's authority. An intent's entries are all `network/intent/v1`,
    /// told apart by their op.
    pub fn schema(self) -> String {
        match self {
            Self::Message => "network/send/v1".into(),
            Self::Operator => "network/operator/v2".into(),
            Self::Intent | Self::Assign | Self::Report => "network/intent/v1".into(),
            _ => format!("network/{}/v1", self.as_str()),
        }
    }
}

/// Who a body is for. A host is the text the sender gave: the network
/// checks it against the roster, which is what says which hosts there are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum To {
    /// One host, by its id.
    Host(String),
    /// Every other host in the network.
    All,
}

/// A body the engine asks the network to carry.
#[derive(Debug, Clone)]
pub struct Outgoing {
    /// The network it goes in, by id: one of `Net::networks`. None is the
    /// network the body in hand arrived in, else the only one this machine
    /// is in; a body for everyone, from a machine in several networks and
    /// outside any frame, is refused, never put in the first. A network
    /// this machine isn't in is refused, never another taken in its place.
    pub network: Option<String>,
    pub to: To,
    pub kind: Kind,
    pub body: Value,
    /// For a message: what the act rests on (`network/message/v3`'s
    /// `authority`), which goes beside its feed entry, for its one
    /// recipient.
    pub authority: Option<Value>,
}

impl Outgoing {
    /// A body that rests on nothing but this machine's word, in no network
    /// named yet.
    pub fn new(to: To, kind: Kind, body: Value) -> Outgoing {
        Outgoing { network: None, to, kind, body, authority: None }
    }

    /// The same body in `network`.
    #[must_use]
    pub fn within(mut self, network: impl Into<String>) -> Outgoing {
        self.network = Some(network.into());
        self
    }
}

/// A body another host sent, after the network checked its signature
/// against the roster and opened it.
#[derive(Debug, Clone)]
pub struct Incoming {
    /// The network it came in, by id: presence and the rest are each
    /// network's own, even from a machine in several with this one.
    pub network: String,
    /// The host that sent it, which is in the roster.
    pub from: String,
    pub kind: Kind,
    pub body: Value,
    /// When the sender made it, by the sender's clock shifted to ours.
    pub at: f64,
    /// Whether the sender is a window host, as this machine's roster has
    /// it. The engine decides every act itself, on its own copy of the
    /// chains.
    pub from_window_host: bool,
}

/// This machine in one of its networks: the network, and the host id it
/// has there, which may differ from one network to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub network: String,
    pub name: String,
    pub host: String,
}

/// Another host in the roster, as the link last saw it.
#[derive(Debug, Clone, PartialEq)]
pub struct Host {
    pub id: String,
    pub window: bool,
    pub online: bool,
    /// When it was last heard from, in epoch ms.
    pub seen: Option<f64>,
}

/// Who may start sessions on a machine (`start`) and wake its sessions
/// for a message (`wake`), as the network's chain records them (each
/// member's settings entry). `pending` lists the settings entries for it
/// another admin signed, which wait for the founder or a second admin
/// (`network/presence/v1`'s reach.pending).
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    pub start: String,
    pub wake: String,
    pub pending: Vec<Value>,
    /// While `start` is delegate: the admins whose entry set it, and when
    /// (epoch ms).
    pub delegated: Option<(String, i64)>,
}

/// `start`: nobody, you, the network (you, and the network's sessions and
/// actors), or delegate: the network, and what a session or actor starts
/// here runs on your standing grant, within its limits
/// (`delivery::delegation`).
pub const STARTS: [&str; 4] = ["off", "you", "network", "delegate"];
/// `wake`: your consent per session (`xenonet live allow`), or any sender
/// in the network, within the budgets.
pub const WAKES: [&str; 2] = ["consent", "network"];

impl Reach {
    /// What several networks together allow: the narrowest start and the
    /// narrowest wake of them, a delegation only where the start is one,
    /// and every setting still waiting. A call in no network, from a
    /// machine in several, reads this and never one network's own.
    pub fn narrowest(all: &[Reach]) -> Reach {
        let rank = |list: &[&str], v: &str| list.iter().position(|x| *x == v).unwrap_or(0);
        let least = |list: &[&str], pick: fn(&Reach) -> &str| all.iter().map(pick).min_by_key(|v| rank(list, v)).map_or_else(String::new, str::to_string);
        if all.is_empty() {
            return Reach::default();
        }
        let start = least(&STARTS, |r| &r.start);
        // Several networks that delegate agree on who delegated, or the run
        // is under no delegation: the person answers its prompts.
        let delegated = if start == "delegate" && all.iter().all(|r| r.delegated == all[0].delegated) { all[0].delegated.clone() } else { None };
        Reach { start, wake: least(&WAKES, |r| &r.wake), pending: all.iter().flat_map(|r| r.pending.clone()).collect(), delegated }
    }
}

impl Default for Reach {
    fn default() -> Self {
        Reach { start: "you".into(), wake: "consent".into(), pending: Vec::new(), delegated: None }
    }
}

impl Reach {
    /// As presence carries it.
    pub fn to_json(&self) -> Value {
        let mut out = serde_json::json!({ "start": self.start, "wake": self.wake, "pending": self.pending });
        if let Some((by, at)) = &self.delegated {
            out["delegated"] = serde_json::json!({ "by": by, "at": at });
        }
        out
    }
}

/// What this build's XenoNet takes from other machines beyond messages,
/// which presence lists (`can`), so a sender knows before it asks:
/// `start` (a start request), `answer` (an answer to a run's permission
/// prompt) and `sandbox` (a start that says whether it is sandboxed, which
/// an older XenoNet would take for one that isn't).
pub const CAN: [&str; 3] = ["start", "answer", "sandbox"];

/// The network as the engine sees it. The service puts xenonet-net's link
/// behind it; with no network, `networks` is empty and `send` refuses.
pub trait Net: Send + Sync {
    /// Every network this machine is in, with its host id in each: the one
    /// it founded or joined first, first.
    fn networks(&self) -> Vec<Me>;
    /// `networks`, without those this machine was removed from: the ones it
    /// is in now, which a choice between networks is made among.
    fn live_networks(&self) -> Vec<Me>;
    /// This machine in the network a call is in (the one the body in hand
    /// arrived in, or the only one it is in), else in the first of
    /// `networks`: for naming this machine (its host id, its network's
    /// name) and for asking whether it is in a network at all. Nothing is
    /// decided on it, and a body is never sent into the network it names
    /// unless the caller says so (`Outgoing::network`). None when this
    /// machine is in none.
    fn me(&self) -> Option<Me> {
        self.networks().into_iter().next()
    }
    /// The networks whose roster has `host`, by id. A send to a host that
    /// is in several of them has to name one (`Outgoing::network`).
    fn networks_with(&self, host: &str) -> Vec<String>;
    /// The networks the machine behind `host` is in, whatever its host id
    /// in each (a machine is the same by its signing key).
    fn networks_of_machine(&self, host: &str) -> Vec<String> {
        self.networks_with(host)
    }
    /// The networks shown `project` (None: a body about no project, which
    /// only a network shown everything is): where a body about it may go.
    /// Required, not defaulted, since an answer that doesn't say what is
    /// shown would send a body everywhere.
    fn networks_for(&self, project: Option<&str>) -> Vec<String>;
    /// The networks shown the actor `slug`, by name: where a body about it
    /// may go. None when it can't say, so a body goes nowhere.
    fn networks_for_actor(&self, _slug: &str) -> Vec<String> {
        Vec::new()
    }
    /// An actor is going: no network is shown it by name any more (every
    /// network this machine has a record of, loaded or not), so one made later
    /// under its slug doesn't inherit the share. Required, with no default:
    /// an Err keeps the actor from being removed.
    fn unshare_actor(&self, slug: &str) -> Result<(), String>;
    /// `unshare_actor`, then `then`, with no share able to run between them
    /// (the default has nothing to lock): a share that came between would
    /// show an actor whose record is about to go.
    fn unshare_actor_then(&self, slug: &str, then: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        self.unshare_actor(slug)?;
        then()
    }
    /// The other hosts in the roster.
    fn hosts(&self) -> Vec<Host>;
    /// The other hosts of one network's roster, as that network lists them
    /// (a machine can be a window host in one network and not in another).
    fn hosts_in(&self, network: &str) -> Vec<Host>;
    /// Queues a body. It refuses only when this machine isn't in a network
    /// or the host isn't in the roster; delivery is the link's to retry.
    fn send(&self, out: Outgoing) -> Result<(), String>;
    /// The hash of this machine's roster head, which presence carries so
    /// two hosts that see different rosters notice (section 3).
    fn roster_head(&self) -> Option<String> {
        None
    }
    /// Whether this host shares titles only (Settings → Network): its
    /// presence then carries no question's text, last message or stuck
    /// reason (section 7).
    fn titles_only(&self) -> bool {
        false
    }
    /// Whether this host sends its load (CPU, GPU, memory and what the
    /// parts are) to the window hosts' consoles that watch its map
    /// (Settings → Network; section 7). Read at each send.
    fn share_load(&self) -> bool {
        true
    }
    /// Whether this host is a window host in the roster: only one is shown
    /// other hosts' maps (section 7).
    fn is_window_host(&self) -> bool {
        false
    }
    /// Who may start and wake sessions here (Settings → Network).
    fn reach(&self) -> Reach {
        Reach::default()
    }
    /// Whether another host's presence said it takes `what` (`CAN`): a
    /// host that runs an older XenoNet says nothing.
    fn host_can(&self, _host: &str, _what: &str) -> bool {
        false
    }
    /// Tells `host` that this machine has applied every kept entry of its
    /// feed in `network` up to `high` of incarnation `inc`, so it resends
    /// only what's after. An author has a feed of its own in each network.
    fn ack(&self, _network: &str, _host: &str, _inc: u64, _high: u64) {}
    /// Asks `host` for the kept entries of its feed in `network` from
    /// `from` of incarnation `inc` on: one arrived past a gap, and is held
    /// at `held` (its incarnation and place), so they're wanted up to there.
    fn want(&self, _network: &str, _host: &str, _inc: u64, _from: u64, _held: (u64, u64)) {}
}

/// What the network calls in the engine.
pub trait Sink: Send + Sync {
    /// A body from another host.
    fn receive(&self, incoming: Incoming);
    /// This machine reaches its networks' machines (`up`: its node runs and
    /// link/2 listens), or no longer does. On the way up the engine sends
    /// its full presence and claims.
    fn linked(&self, up: bool);
    /// `host` is connected in `network`: it said where it stands there, and
    /// what waited for it went, once a connection. The engine sends again
    /// what still has no receipt from it.
    fn peer_up(&self, host: &str, network: &str) {
        let _ = (host, network);
    }
    /// A host was removed from the roster: its agents, claims and waiting
    /// handoffs go.
    fn removed(&self, host: &str);
    /// Entries for this host were lost on the way (a `gap`): the engine
    /// sends its full presence again, and again what has no receipt.
    fn gap(&self);
}

/// No network: what the engine gets when the service isn't in one, and in
/// the tests.
pub struct NoNet;

impl Net for NoNet {
    fn unshare_actor(&self, _slug: &str) -> Result<(), String> {
        Ok(())
    }
    fn networks(&self) -> Vec<Me> {
        Vec::new()
    }
    fn live_networks(&self) -> Vec<Me> {
        Vec::new()
    }
    fn networks_with(&self, _host: &str) -> Vec<String> {
        Vec::new()
    }
    fn networks_for(&self, _project: Option<&str>) -> Vec<String> {
        Vec::new()
    }
    fn hosts(&self) -> Vec<Host> {
        Vec::new()
    }
    fn hosts_in(&self, _network: &str) -> Vec<Host> {
        Vec::new()
    }
    fn send(&self, _out: Outgoing) -> Result<(), String> {
        Err("this machine isn't in a XenoNet network".into())
    }
    fn roster_head(&self) -> Option<String> {
        None
    }
}

/// An operation between XenoNets, typed by its body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "lowercase")]
pub enum Op {
    Presence(crate::network::Presence),
    Claims(crate::network::Claim),
    Message(crate::network::SendBody),
    Receipt(crate::network::Receipt),
    Handoff(crate::network::Handoff),
    Operator(crate::network::Operator),
}

impl Op {
    pub fn kind(&self) -> Kind {
        match self {
            Op::Presence(_) => Kind::Presence,
            Op::Claims(_) => Kind::Claims,
            Op::Message(_) => Kind::Message,
            Op::Receipt(_) => Kind::Receipt,
            Op::Handoff(_) => Kind::Handoff,
            Op::Operator(_) => Kind::Operator,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_and_say_what_is_kept() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{}\"", k.as_str()));
        }
        assert!(Kind::Message.queued() && Kind::Handoff.queued() && Kind::Claims.queued() && Kind::Operator.queued() && Kind::Receipt.queued());
        assert!(!Kind::Presence.queued());
        assert!(Kind::Message.fed() && Kind::Receipt.fed() && Kind::Handoff.fed() && Kind::Claims.fed() && Kind::Intent.fed() && Kind::Assign.fed() && Kind::Report.fed());
        assert!(!Kind::Presence.fed() && !Kind::Operator.fed());
        assert_eq!(Kind::parse("frame"), None);
        assert_eq!(Kind::Presence.schema(), "network/presence/v1");
        assert_eq!(Kind::Message.schema(), "network/send/v1");
    }

    #[test]
    fn several_networks_that_delegate_agree_on_who_delegated_or_no_one_did() {
        let by = |who: &str| Reach { start: "delegate".into(), wake: "consent".into(), pending: Vec::new(), delegated: Some((who.into(), 7)) };
        assert_eq!(Reach::narrowest(&[by("desk"), by("desk")]).delegated, Some(("desk".into(), 7)));
        assert_eq!(Reach::narrowest(&[by("desk"), by("tower")]).delegated, None, "two networks that differ leave it to neither");
        let network = Reach { start: "network".into(), ..by("desk") };
        let narrowed = Reach::narrowest(&[by("desk"), network]);
        assert_eq!((narrowed.start.as_str(), narrowed.delegated), ("network", None), "a delegation only where the narrowest start is one");
    }

    #[test]
    fn no_net_refuses() {
        let net = NoNet;
        assert!(net.me().is_none() && net.networks().is_empty());
        assert_eq!(net.hosts().len(), 0);
        assert_eq!(net.roster_head(), None);
        let out = Outgoing::new(To::All, Kind::Presence, Value::Null);
        assert!(net.send(out).is_err());
    }
}
