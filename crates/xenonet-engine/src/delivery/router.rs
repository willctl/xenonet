//! The delivery router: for each message and each session it's for, the
//! fastest way in that's allowed, then whether it arrived:
//! core/delivery/router.js.
//!
//!   live       into the session now: its Stop hook listening after a turn,
//!              the next turn of a session XenoNet holds open over ACP,
//!              a Claude Code channel, an OpenCode server's prompt_async,
//!              typed into its tmux pane, or a headless resume of a session
//!              whose process has gone
//!   next turn  waits for the session's hooks
//!   notified   nothing picked it up within ackMs, so XenoNet told you
//!
//! Waking a session spends its plan, so every wake is checked first:
//! against the policy (pause switch, wake budget), and against this
//! machine's wake setting and your consent for the session (`may_wake`); a
//! message that may not wake anything still waits for the next turn. Who
//! may send the message at all was decided where it came in (a message
//! from another machine by xenonet-authz, at the receiver).
//!
//! The records are the router's; what it asks of the machine and the other
//! cores (the clock, the engine's views and store, the policy, the
//! channels, the ways in, the ack timers and the events) is `Host`'s.

use super::policy::{actor_of, framed, hash_text, is_you, WakeAllowed};
use super::{template, text_of, truthy, Delivered, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use xenonet_os::sync::Locked;

pub const ACK_MS: f64 = 60e3;

/// Who may wake this machine's sessions for a message, as the network's
/// chain records its settings: your consent per session, or the network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wake {
    #[default]
    Consent,
    Network,
}

impl Wake {
    /// consent or network; anything else is consent.
    pub fn parse(s: &str) -> Wake {
        if s == "network" {
            Wake::Network
        } else {
            Wake::Consent
        }
    }
}

/// Whether a wake may go ahead, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Refuse(String),
}

impl Decision {
    pub fn allowed(&self) -> bool {
        *self == Decision::Allow
    }
}
const KEEP: usize = 500;

/// The router's collaborators.
pub trait Host {
    /// The time, in epoch ms.
    fn now(&mut self) -> f64;
    /// How much of its plan an app's provider has used, 0 to 1 (`usage`);
    /// None without a fresh reading.
    fn usage(&mut self, app: &str) -> Option<f64>;
    /// The same for the plan the session `agent` runs under: a session in a
    /// folder she named spends that folder's own. The app's, by default.
    fn usage_of(&mut self, agent: &str) -> Option<f64> {
        self.usage(agent.split(':').next().unwrap_or(""))
    }
    /// This machine's wake setting (Settings → Network) for waking `agent`:
    /// for a message from another machine, the setting of the network it
    /// came in, and `Consent` when that network isn't shown the session.
    fn wake_setting(&mut self, agent: &str) -> Wake;
    /// Whether the message being routed may reach `agent` at all: one from
    /// another machine only if the network it came in is shown the session
    /// (a network reaches only what it sees), whatever the setting or your
    /// consent say. A message made here always may.
    fn shown(&mut self, agent: &str) -> bool;
    /// You're told a push nothing acknowledged: { message, agent, title,
    /// from }.
    fn notify(&mut self, notice: Value);
    /// A record changed: the delivery event, with the record.
    fn emit(&mut self, record: Value);
    /// The record's ack timer, set for `ms` from now: `expire` is called
    /// for the key when it fires.
    fn arm(&mut self, key: &str, ms: f64);
    fn clear(&mut self, key: &str);

    // The engine.

    /// A session's or actor's view, None when there's none.
    fn view(&mut self, id: &str) -> Option<Value>;
    /// Whether the session's Stop hook is listening for messages now.
    fn listening(&mut self, id: &str) -> bool;
    /// The process the session last made contact from, when known.
    fn contact_pid(&mut self, agent: &str) -> Option<f64>;
    /// Marks a message seen by the session, for a push to carry it: false
    /// when one of the session's own reads took it first.
    fn take(&mut self, agent: &str, id: &Value, now: f64) -> Result<bool>;
    /// Puts a message taken for a push that didn't arrive back for the
    /// session's own reads.
    fn put_back(&mut self, agent: &str, id: &Value) -> Result<()>;

    // The policy.

    /// Whether you allowed the session to be woken, from here or (`remote`)
    /// by actors too.
    fn consented(&mut self, session: &str, remote: bool) -> bool;
    /// The sessions with an allowance, live or not.
    fn consent_sessions(&mut self) -> Vec<String>;
    fn wake_allowed(&mut self, sender: &str, target: &str, usage: Option<f64>) -> WakeAllowed;
    fn spend_wake(&mut self, sender: &str, target: &str);
    fn audit(&mut self, entry: Value) -> Result<()>;

    // The ways in.

    /// Whether a Claude Code channel is live for the session.
    fn channel_live(&mut self, agent: &str) -> bool;
    /// An item handed to the session's channel; false when none is live.
    fn channel_push(&mut self, agent: &str, item: Value) -> bool;
    /// What the session's app's own server says of it, None when none knows it.
    fn server_info(&mut self, id: &str) -> Option<Value>;
    fn server_deliver(&mut self, id: &str, text: &str) -> Delivered;
    fn tmux_deliver(&mut self, pid: f64, text: &str) -> Delivered;
    /// Whether a headless resume is set up here (never in the demo).
    fn resumes(&mut self) -> bool;
    /// Why the session is resumed or copied for nobody but the person: its
    /// last run reached a limit or was stopped (`limits`).
    fn ended_for_good(&mut self, _agent: &str) -> Option<String> {
        None
    }
    /// A turn resumed for the session (or, `fork`, a copy of it) with the
    /// message as its prompt.
    fn resume_deliver(&mut self, agent: &str, cwd: Option<&str>, text: &str, fork: bool) -> Delivered;
    /// Whether XenoNet holds the session open over ACP, between its turns.
    fn acp_holds(&mut self, _agent: &str) -> bool {
        false
    }
    /// The message as the next turn of a session XenoNet holds open over
    /// ACP: its id, who it's from (`from`, by name), how XenoNet knows
    /// (`verified`), its text, and whether it's yours. The ACP side frames
    /// it as hook delivery does.
    fn acp_deliver(&mut self, _agent: &str, _id: &str, _from: &str, _verified: Option<&str>, _text: &str, _user: bool) -> Delivered {
        Err("XenoNet holds no session open over ACP here".into())
    }
}

/// What the engine asks of live delivery.
pub trait Delivery {
    /// The OpenCode sessions you allowed XenoNet to wake.
    fn known(&self) -> Vec<String>;
    /// Whether a session can be reached without hooks.
    fn reaches(&self, id: &str) -> bool;
    /// Whether a session that ended can still be messaged.
    fn resumable(&self, view: &Value) -> bool;
    /// A wake for a session's listening Stop hook, spent when allowed.
    fn wake(&self, from: &str, agent: &str) -> WakeAllowed;
    /// How a message from `me` would reach `recipient` if sent now: None
    /// when it waits for the hooks.
    fn way(&self, me: &str, recipient: &Value) -> Option<&'static str>;
    /// What its app's own server says of a session, for an app with one.
    fn describe(&self, id: &str) -> Option<Value>;
}

/// A delivery: one message to one session, and how it went.
#[derive(Clone, Debug)]
struct Rec {
    /// The message's id.
    message: Value,
    agent: String,
    from: String,
    /// queued, live, next-turn or notified.
    state: &'static str,
    /// listen, acp, channel, opencode, tmux, resume, fork or hooks.
    how: Option<&'static str>,
    at: f64,
    acked_at: Option<f64>,
    why: Option<String>,
    from_name: Option<String>,
    /// Where a live delivery went: a pane, a server, a pid.
    location: Option<String>,
    /// An attempt under way, and a timer set.
    attempting: bool,
    timer: bool,
    /// A push under way, and when a hook of the session's came during it:
    /// text typed into its pane fires its prompt hook before the push
    /// returns.
    pushing: bool,
    heard: Option<f64>,
}

impl Rec {
    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("message".into(), self.message.clone());
        m.insert("agent".into(), Value::String(self.agent.clone()));
        m.insert("from".into(), Value::String(self.from.clone()));
        m.insert("state".into(), Value::String(self.state.into()));
        m.insert("how".into(), self.how.map_or(Value::Null, |h| Value::String(h.into())));
        m.insert("at".into(), xenonet_text::json::number(self.at));
        m.insert("ackedAt".into(), self.acked_at.map_or(Value::Null, xenonet_text::json::number));
        m.insert("why".into(), self.why.clone().map_or(Value::Null, Value::String));
        if let Some(n) = &self.from_name {
            m.insert("fromName".into(), Value::String(n.clone()));
        }
        if let Some(w) = &self.location {
            m.insert("where".into(), Value::String(w.clone()));
        }
        Value::Object(m)
    }
}

#[derive(Default)]
struct Inner {
    /// The records listed, oldest first, by `${message}|${agent}`.
    order: Vec<String>,
    recs: HashMap<String, Rec>,
}

#[derive(Default)]
pub struct Router {
    inner: Mutex<Inner>,
}

fn s(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

impl Router {
    fn with<T>(&self, key: &str, f: impl FnOnce(&mut Rec) -> T) -> Option<T> {
        self.inner.locked().recs.get_mut(key).map(f)
    }

    fn acked(&self, key: &str) -> bool {
        self.with(key, |r| r.acked_at.is_some()).unwrap_or(false)
    }

    /// The record as it is, for the delivery event.
    fn emit(&self, h: &mut dyn Host, key: &str) {
        if let Some(rec) = self.with(key, |r| r.to_json()) {
            h.emit(rec);
        }
    }

    /// A record let go once it's no longer listed and nothing waits on it.
    fn settle(&self, key: &str) {
        let mut i = self.inner.locked();
        let listed = i.order.iter().any(|k| k == key);
        if i.recs.get(key).is_some_and(|r| !r.attempting && !r.timer && !listed) {
            i.recs.remove(key);
        }
    }

    /// The latest `n` deliveries, oldest first.
    pub fn list(&self, n: usize) -> Vec<Value> {
        let i = self.inner.locked();
        let from = i.order.len().saturating_sub(n);
        i.order[from..].iter().filter_map(|k| i.recs.get(k).map(Rec::to_json)).collect()
    }

    /// Whether this machine lets `from` wake `agent` (`reach`): its wake
    /// setting, else your allowance for the session, here and for actors.
    /// `granted`: the message is a start's end, told to the session that
    /// asked for the start, whose ask is its consent to this wake.
    fn may_wake_for(h: &mut dyn Host, from: &str, agent: &str, granted: bool) -> Decision {
        if granted {
            return Decision::Allow;
        }
        Self::may_wake(h, from, agent)
    }

    /// `may_wake_for`, for a turn XenoNet would run itself: a session whose
    /// last run was ended for good gets none by itself, however it was asked,
    /// even with the answer it waited for. The person's own message does it.
    fn may_resume_for(h: &mut dyn Host, from: &str, agent: &str, granted: bool) -> Decision {
        match (is_you(from), h.ended_for_good(agent)) {
            (false, Some(why)) => Decision::Refuse(why),
            _ => Self::may_wake_for(h, from, agent, granted),
        }
    }

    /// The wake setting network lets any sender wake a session, within
    /// the budgets; else your allowance for it, which has to cover actors
    /// (`--remote`) when an actor sends.
    fn may_wake(h: &mut dyn Host, from: &str, agent: &str) -> Decision {
        if !h.shown(agent) {
            return Decision::Refuse("no consent".into());
        }
        if h.wake_setting(agent) == Wake::Network {
            return Decision::Allow;
        }
        let actor = !is_you(from) && actor_of(from).is_some();
        if h.consented(agent, actor) {
            Decision::Allow
        } else {
            Decision::Refuse("no consent".into())
        }
    }

    fn wake_network(h: &mut dyn Host, agent: &str) -> bool {
        h.shown(agent) && h.wake_setting(agent) == Wake::Network
    }

    /// Whether a message to a Claude Code session that a process holds (its
    /// app, its terminal, or a run XenoNet resumed) and that isn't at work
    /// goes to a copy of it, forked with its whole context: under wake
    /// network only, since the session itself can't take it now.
    pub fn forkable(&self, h: &mut dyn Host, view: Option<&Value>) -> bool {
        Self::forkable_for(h, view, false)
    }

    /// `forkable`, and also without wake network when `granted` (a start's
    /// end for the session that asked for the start).
    fn forkable_for(h: &mut dyn Host, view: Option<&Value>, granted: bool) -> bool {
        let Some(view) = view.filter(|v| truthy(Some(v))) else { return false };
        if truthy(view.get("ended")) || view.get("status").and_then(Value::as_str) == Some("working") {
            return false;
        }
        let id = text_of(view.get("id"));
        if !id.starts_with("claude:") || !h.resumes() || super::resume::resume_command(&id, None).is_none() {
            return false;
        }
        granted || Self::wake_network(h, &id)
    }

    /// Whether a session can be reached without hooks (an OpenCode run
    /// XenoNet has a way into).
    pub fn reaches(&self, h: &mut dyn Host, id: &str) -> bool {
        super::apps::served(id) && h.consented(id, false)
    }

    /// The OpenCode sessions you allowed XenoNet to wake.
    pub fn known(&self, h: &mut dyn Host) -> Vec<String> {
        h.consent_sessions().into_iter().filter(|id| super::apps::served(id) && h.consented(id, false)).collect()
    }

    /// Whether a session that ended can still be messaged: you allowed it
    /// (or wake is network), and a headless resume would start it for the
    /// message.
    pub fn resumable(&self, h: &mut dyn Host, view: &Value) -> bool {
        let id = text_of(view.get("id"));
        if !h.resumes() || !truthy(view.get("ended")) || super::resume::resume_command(&id, None).is_none() {
            return false;
        }
        Self::wake_network(h, &id) || h.consented(&id, false)
    }

    /// A wake for a session's listening Stop hook to hand a message over:
    /// the same budget as any other wake, spent when allowed.
    pub fn wake(&self, h: &mut dyn Host, from: &str, agent: &str) -> WakeAllowed {
        let usage = h.usage_of(agent);
        let w = h.wake_allowed(from, agent, usage);
        if w.ok() {
            h.spend_wake(from, agent);
        }
        w
    }

    /// How a message from `from` would reach `a` if sent now: None when it
    /// waits for the hooks.
    pub fn way(&self, h: &mut dyn Host, from: &str, a: &Value) -> Option<&'static str> {
        let status = a.get("status").and_then(Value::as_str);
        let idle = matches!(status, Some("idle" | "ended"));
        let id = text_of(a.get("id"));
        if idle {
            let usage = h.usage_of(&id);
            if !h.wake_allowed(from, &id, usage).ok() {
                return None;
            }
        }
        if h.listening(&id) {
            return Some("right away: it's listening for messages");
        }
        if h.acp_holds(&id) && Self::may_wake(h, from, &id).allowed() {
            return Some("right away, as the next turn of the session XenoNet holds open");
        }
        let ways = a.get("app").and_then(Value::as_str).and_then(super::apps::of);
        if ways.is_some_and(|w| w.channel) && status == Some("idle") && h.channel_live(&id) {
            return Some("right away, through its channel");
        }
        if status == Some("ended") && self.resumable(h, a) && Self::may_resume_for(h, from, &id, false).allowed() {
            return Some("right away, in a turn XenoNet resumes it for");
        }
        if self.forkable(h, Some(a)) && Self::may_resume_for(h, from, &id, false).allowed() {
            return Some("right away, in a copy XenoNet forks from it, since it's open elsewhere");
        }
        if ways.is_some_and(|w| w.server) && Self::may_wake(h, from, &id).allowed() {
            return Some("right away, through its OpenCode server");
        }
        None
    }

    /// What its own OpenCode says of an OpenCode session.
    pub fn describe(&self, h: &mut dyn Host, id: &str) -> Option<Value> {
        if !super::apps::served(id) {
            return None;
        }
        h.server_info(id)
    }

    /// A message routed: a record for each session it's for, its way in
    /// tried, and its ack time set. The records' keys. `m` is the message
    /// as the engine tells it: { id, from, to[], text, verified?, quiet?,
    /// startEnd?, fromName? }.
    pub fn route(&self, h: &mut dyn Host, m: &Value) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let to: Vec<String> = m.get("to").and_then(Value::as_array).map(|l| l.iter().map(template).collect()).unwrap_or_default();
        for agent in to {
            if agent.starts_with("actor:") || agent == "you" {
                continue;
            }
            let at = h.now();
            let message = m.get("id").cloned().unwrap_or(Value::Null);
            let key = format!("{}|{agent}", text_of(m.get("id")));
            let rec = Rec {
                message,
                agent: agent.clone(),
                from: text_of(m.get("from")),
                state: "queued",
                how: None,
                at,
                acked_at: None,
                why: None,
                from_name: None,
                location: None,
                attempting: true,
                timer: false,
                pushing: false,
                heard: None,
            };
            let trimmed = {
                let mut i = self.inner.locked();
                if !i.order.contains(&key) {
                    i.order.push(key.clone());
                }
                i.recs.insert(key.clone(), rec);
                let mut gone = Vec::new();
                while i.order.len() > KEEP {
                    gone.push(i.order.remove(0));
                }
                gone
            };
            for k in trimmed {
                self.settle(&k);
            }
            let tried = self.attempt(h, &key, m);
            // A quiet note isn't one you're told about if no turn takes it.
            if tried.is_ok() && !truthy(m.get("quiet")) {
                self.arm(h, &key);
            }
            self.with(&key, |r| r.attempting = false);
            self.settle(&key);
            tried?;
            out.push(key);
        }
        Ok(out)
    }

    fn set_state(&self, h: &mut dyn Host, key: &str, state: &'static str, how: Option<&'static str>, why: Option<String>) {
        self.with(key, |r| {
            r.state = state;
            r.how = how;
            r.why = why;
        });
        self.emit(h, key);
    }

    /// One way in tried, with the message taken first, so a hook that comes
    /// meanwhile doesn't hand it over too. A push that fails puts it back
    /// before the next way, or the hooks, have their turn. None when the
    /// session's own reads took the message first.
    fn push(&self, h: &mut dyn Host, key: &str, way: impl FnOnce(&mut dyn Host) -> Delivered) -> Result<Option<Delivered>> {
        let Some((agent, message)) = self.with(key, |r| (r.agent.clone(), r.message.clone())) else { return Ok(None) };
        let now = h.now();
        if !h.take(&agent, &message, now)? {
            self.set_state(h, key, "next-turn", Some("hooks"), Some("its own hooks or inbox took it first".into()));
            return Ok(None);
        }
        self.with(key, |r| (r.pushing, r.heard) = (true, None));
        let went = way(h);
        if went.is_err() {
            self.with(key, |r| r.pushing = false);
            h.put_back(&agent, &message)?;
        }
        Ok(Some(went))
    }

    fn attempt(&self, h: &mut dyn Host, key: &str, m: &Value) -> Result<bool> {
        // XenoNet's own word to whoever asked it something (a start's
        // answer): it waits for the next turn, and never wakes a session.
        if truthy(m.get("quiet")) {
            self.set_state(h, key, "next-turn", Some("hooks"), Some("a note from XenoNet: it waits for the next turn".into()));
            return Ok(false);
        }
        let agent = self.with(key, |r| r.agent.clone()).unwrap_or_default();
        let view = h.view(&agent).filter(|v| truthy(Some(v)));
        let app = agent.split(':').next().unwrap_or("").to_string();
        let status = view.as_ref().and_then(|v| v.get("status")).and_then(Value::as_str);
        let idle = view.is_none() || matches!(status, Some("idle" | "ended"));
        let from = text_of(m.get("from"));
        // A start's end, told to the session that asked for the start.
        let granted = truthy(m.get("startEnd"));
        let from_name = match m.get("fromName").filter(|n| !n.is_null()) {
            Some(n) => template(n),
            None => {
                let title = if is_you(&from) { Some("your user".to_string()) } else { h.view(&from).and_then(|v| v.get("title").filter(|t| !t.is_null()).map(template)) };
                title.unwrap_or_else(|| from.clone())
            }
        };
        let verified = m.get("verified").filter(|v| truthy(Some(v))).map(template);
        let text = framed(&text_of(m.get("id")), &from_name, verified.as_deref(), &text_of(m.get("text")), is_you(&from));
        self.with(key, |r| r.from_name = Some(from_name.clone()));
        let mut tried: Vec<String> = Vec::new();
        let wake = if idle {
            let usage = h.usage_of(&agent);
            h.wake_allowed(&from, &agent, usage)
        } else {
            WakeAllowed::Yes
        };
        let hash = hash_text(&text_of(m.get("text")));
        let message = m.get("id").cloned().unwrap_or(Value::Null);
        let success = |me: &Self, h: &mut dyn Host, how: &'static str, acked_at: Option<f64>, location: Option<String>| -> Result<bool> {
            me.with(key, |r| {
                r.state = "live";
                r.pushing = false;
                r.how = Some(how);
                r.acked_at = r.acked_at.or(acked_at).or(r.heard);
                if location.is_some() {
                    r.location = location;
                }
            });
            if idle {
                h.spend_wake(&from, &agent);
            }
            h.audit(json!({ "kind": "delivered", "message": message, "from": from, "to": agent, "how": how, "text": hash }))?;
            me.emit(h, key);
            Ok(true)
        };
        // What a network not shown everything sent goes into no session's
        // own process, which may read the whole disk: not its Stop hook, a
        // channel, a server, its terminal or a read of its inbox. It is
        // delivered only as a resume XenoNet runs itself, in the sandbox the
        // session was started in (never a copy of it), and otherwise
        // stays stored, withheld from every read.
        let guest = truthy(m.get("guest"));
        // 0. Its Stop hook, listening after a turn: the hook hands the
        // message over itself, and checks the wake then.
        if !guest && h.listening(&agent) {
            self.set_state(h, key, "live", Some("listen"), None);
            return Ok(true);
        }
        match wake {
            WakeAllowed::No(why) => tried.push(format!("no wake: {why}")),
            WakeAllowed::Yes => {
                let ways = super::apps::of(&app);
                let ended = view.as_ref().is_some_and(|v| truthy(v.get("ended")));
                let cwd = view.as_ref().and_then(|v| s(v.get("cwd")));
                // First, a session XenoNet holds open over ACP, between its
                // turns: the message is its next turn, with your consent
                // for that session.
                if !guest && h.acp_holds(&agent) {
                    if let Decision::Refuse(why) = Self::may_wake_for(h, &from, &agent, granted) {
                        tried.push(format!("acp: {why}"));
                    } else {
                        let deliver = |h: &mut dyn Host| h.acp_deliver(&agent, &text_of(m.get("id")), &from_name, verified.as_deref(), &text_of(m.get("text")), is_you(&from));
                        let Some(r) = self.push(h, key, deliver)? else { return Ok(false) };
                        match r {
                            Ok(location) => {
                                let t = h.now();
                                return success(self, h, "acp", Some(t), Some(location));
                            }
                            Err(why) => tried.push(format!("acp: {why}")),
                        }
                    }
                }
                // 1. A Claude Code channel, only to wake an idle session.
                if !guest && ways.is_some_and(|w| w.channel) && idle && h.channel_live(&agent) {
                    let item = json!({ "id": message, "from": from_name, "text": text });
                    let deliver = |h: &mut dyn Host| if h.channel_push(&agent, item) { Ok(String::new()) } else { Err("channel closed".to_string()) };
                    let Some(r) = self.push(h, key, deliver)? else { return Ok(false) };
                    match r {
                        Ok(_) => return success(self, h, "channel", None, None),
                        Err(why) => tried.push(why),
                    }
                }
                // 2. OpenCode's own server, with your consent for that session.
                // The way is called by the app's id.
                let served = super::apps::apps().into_iter().find(|(a, w)| w.server && a.id == app).map(|(a, _)| a.id.as_str());
                if let (Some(served), false) = (served, guest) {
                    if let Decision::Refuse(why) = Self::may_wake_for(h, &from, &agent, granted) {
                        tried.push(format!("{served}: {why}"));
                    } else {
                        let Some(r) = self.push(h, key, |h| h.server_deliver(&agent, &text))? else { return Ok(false) };
                        match r {
                            Ok(location) => {
                                let t = h.now();
                                return success(self, h, served, Some(t), Some(location));
                            }
                            Err(why) => tried.push(format!("{served}: {why}")),
                        }
                    }
                }
                // 3. Typing into its tmux pane: consent, a sender XenoNet
                // verified with a token or you, and an idle session that isn't
                // waiting on its user.
                if !guest && idle && !ended && !view.as_ref().is_some_and(|v| truthy(v.get("needsYou"))) {
                    // Only you, or an actor this machine checked by its token.
                    let sender = is_you(&from) || actor_of(&from).is_some();
                    let pid = h.contact_pid(&agent).filter(|p| *p != 0.0 && !p.is_nan());
                    if let Decision::Refuse(why) = Self::may_wake_for(h, &from, &agent, granted) {
                        tried.push(format!("tmux: {why}"));
                    } else if !sender {
                        tried.push("tmux: only you or an actor with a token may type".into());
                    } else if let Some(pid) = pid {
                        let Some(r) = self.push(h, key, |h| h.tmux_deliver(pid, &text))? else { return Ok(false) };
                        h.audit(json!({
                            "kind": "typed",
                            "message": message,
                            "from": from,
                            "to": agent,
                            "pane": r.as_ref().ok(),
                            "ok": r.is_ok(),
                            "why": r.as_ref().err(),
                            "text": hash,
                        }))?;
                        match r {
                            Ok(location) => return success(self, h, "tmux", None, Some(location)),
                            Err(why) => tried.push(format!("tmux: {why}")),
                        }
                    } else {
                        tried.push("tmux: no process known".into());
                    }
                }
                // 4. A headless resume, for a Claude Code or Codex session whose
                // process has gone, with your consent: never while it runs.
                if h.resumes() && ended && super::resume::resume_command(&agent, None).is_some() {
                    if let Decision::Refuse(why) = Self::may_resume_for(h, &from, &agent, granted) {
                        tried.push(format!("resume: {why}"));
                    } else {
                        let Some(r) = self.push(h, key, |h| h.resume_deliver(&agent, cwd.as_deref(), &text, false))? else { return Ok(false) };
                        h.audit(json!({ "kind": "resumed", "message": message, "from": from, "to": agent, "ok": r.is_ok(), "why": r.as_ref().err(), "text": hash }))?;
                        match r {
                            Ok(location) => return success(self, h, "resume", None, Some(location)),
                            Err(why) => tried.push(format!("resume: {why}")),
                        }
                    }
                } else if !guest && Self::forkable_for(h, view.as_ref(), granted) {
                    // 5. A copy of a Claude Code session a process holds, under
                    // wake network: it answers with the whole context, now.
                    if let Decision::Refuse(why) = Self::may_resume_for(h, &from, &agent, granted) {
                        tried.push(format!("fork: {why}"));
                    } else {
                        let Some(r) = self.push(h, key, |h| h.resume_deliver(&agent, cwd.as_deref(), &text, true))? else { return Ok(false) };
                        h.audit(json!({ "kind": "forked", "message": message, "from": from, "to": agent, "ok": r.is_ok(), "why": r.as_ref().err(), "text": hash }))?;
                        match r {
                            Ok(location) => return success(self, h, "fork", None, Some(location)),
                            Err(why) => tried.push(format!("fork: {why}")),
                        }
                    }
                }
            }
        }
        let why = if tried.is_empty() { None } else { Some(tried.join("; ")) };
        self.set_state(h, key, "next-turn", Some("hooks"), why);
        Ok(false)
    }

    /// The ack time set, unless it's acked already.
    fn arm(&self, h: &mut dyn Host, key: &str) {
        if self.acked(key) {
            return;
        }
        self.with(key, |r| r.timer = true);
        h.arm(key, ACK_MS);
    }

    /// Its ack time came: a push nothing acked goes back to the hooks, and
    /// you're told.
    pub fn expire(&self, h: &mut dyn Host, key: &str) -> Result<()> {
        self.with(key, |r| r.timer = false);
        let r = self.expire_inner(h, key);
        self.settle(key);
        r
    }

    fn expire_inner(&self, h: &mut dyn Host, key: &str) -> Result<()> {
        let Some((acked, how, agent, message, from, from_name)) =
            self.with(key, |r| (r.acked_at.is_some(), r.how, r.agent.clone(), r.message.clone(), r.from.clone(), r.from_name.clone()))
        else {
            return Ok(());
        };
        if acked {
            return Ok(());
        }
        // Claude Code drops a push on a channel it didn't register without a
        // word, a typed line can be lost, and a resumed turn can fail to
        // start: with no hook since, the message waits for the hooks again.
        if matches!(how, Some("channel" | "tmux" | "resume")) {
            h.put_back(&agent, &message)?;
        }
        self.with(key, |r| r.state = "notified");
        h.audit(json!({ "kind": "notified", "message": message, "to": agent }))?;
        self.emit(h, key);
        let title = h.view(&agent).and_then(|v| v.get("title").filter(|t| !t.is_null()).map(template)).unwrap_or_else(|| agent.clone());
        h.notify(json!({ "message": message, "agent": agent, "title": title, "from": from_name.unwrap_or(from) }));
        Ok(())
    }

    fn ack(&self, h: &mut dyn Host, key: &str) {
        if self.acked(key) {
            return;
        }
        let t = h.now();
        self.with(key, |r| r.acked_at = Some(t));
        h.clear(key);
        self.with(key, |r| r.timer = false);
        self.emit(h, key);
    }

    /// Messages the engine says a session has seen: their records acked.
    pub fn seen(&self, h: &mut dyn Host, agent: &str, ids: &[Value]) {
        for id in ids {
            let key = format!("{}|{agent}", template(id));
            let listed = self.inner.locked().order.contains(&key);
            if listed {
                self.ack(h, &key);
            }
        }
    }

    /// A hook from the session after a push, or while it's under way, acks
    /// it.
    pub fn contact(&self, h: &mut dyn Host, agent: &str) {
        let keys: Vec<String> = self.inner.locked().order.clone();
        let now = h.now();
        for key in keys {
            self.with(&key, |r| {
                if r.pushing && r.agent == agent {
                    r.heard = Some(now);
                }
            });
            let due = self.with(&key, |r| r.agent == agent && r.state == "live" && r.how != Some("listen") && r.acked_at.is_none()).unwrap_or(false);
            if due {
                self.ack(h, &key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::test_store::Tables;

    const S: &str = "codex:bbbbbbbb-0002";

    /// An idle session in a tmux pane, over the engine's real tables.
    struct Fake<'a> {
        router: &'a Router,
        store: Tables,
        /// What typing into the pane answers.
        typed: Delivered,
        /// The session's hook comes while a push is under way: it makes
        /// contact, then takes its mail.
        hooked: bool,
        /// What those hooks took.
        took: Vec<f64>,
        pushes: usize,
        armed: usize,
        /// The session has ended and can be resumed, and why it is resumed
        /// for nobody but the person, if its last run ended it for good.
        ended: bool,
        for_good: Option<String>,
        resumed: usize,
    }

    impl Fake<'_> {
        fn hook(&mut self) {
            self.router.contact(self, S);
            self.took.extend(self.read());
        }
        fn read(&self) -> Vec<f64> {
            let ids: Vec<f64> = self.store.unseen(S).unwrap().iter().map(|m| m["id"].as_f64().unwrap()).collect();
            self.store.mark_seen(S, &ids, 2.0).unwrap()
        }
    }

    impl Host for Fake<'_> {
        fn now(&mut self) -> f64 {
            1.0
        }
        fn usage(&mut self, _app: &str) -> Option<f64> {
            None
        }
        fn wake_setting(&mut self, _agent: &str) -> Wake {
            Wake::Network
        }
        fn shown(&mut self, _agent: &str) -> bool {
            true
        }
        fn notify(&mut self, _notice: Value) {}
        fn emit(&mut self, _record: Value) {}
        fn arm(&mut self, _key: &str, _ms: f64) {
            self.armed += 1;
        }
        fn clear(&mut self, _key: &str) {}
        fn view(&mut self, id: &str) -> Option<Value> {
            Some(json!({ "id": id, "app": "codex", "status": if self.ended { "ended" } else { "idle" }, "ended": self.ended, "title": "the session" }))
        }
        fn listening(&mut self, _id: &str) -> bool {
            false
        }
        fn contact_pid(&mut self, _agent: &str) -> Option<f64> {
            (!self.ended).then_some(77.0)
        }
        fn take(&mut self, agent: &str, id: &Value, now: f64) -> Result<bool> {
            Ok(!self.store.mark_seen(agent, &[id.as_f64().unwrap()], now).unwrap().is_empty())
        }
        fn put_back(&mut self, agent: &str, id: &Value) -> Result<()> {
            self.store.0.with(|s| s.mark_unseen(agent, &[id.as_f64().unwrap()])).unwrap();
            Ok(())
        }
        fn consented(&mut self, _session: &str, _remote: bool) -> bool {
            true
        }
        fn consent_sessions(&mut self) -> Vec<String> {
            vec![]
        }
        fn wake_allowed(&mut self, _sender: &str, _target: &str, _usage: Option<f64>) -> WakeAllowed {
            WakeAllowed::Yes
        }
        fn spend_wake(&mut self, _sender: &str, _target: &str) {}
        fn audit(&mut self, _entry: Value) -> Result<()> {
            Ok(())
        }
        fn channel_live(&mut self, _agent: &str) -> bool {
            false
        }
        fn channel_push(&mut self, _agent: &str, _item: Value) -> bool {
            false
        }
        fn server_info(&mut self, _id: &str) -> Option<Value> {
            None
        }
        fn server_deliver(&mut self, _id: &str, _text: &str) -> Delivered {
            Err("none".into())
        }
        fn tmux_deliver(&mut self, _pid: f64, _text: &str) -> Delivered {
            self.pushes += 1;
            if self.hooked {
                self.hook();
            }
            self.typed.clone()
        }
        fn resumes(&mut self) -> bool {
            self.ended
        }
        fn ended_for_good(&mut self, _agent: &str) -> Option<String> {
            self.for_good.clone()
        }
        fn resume_deliver(&mut self, _agent: &str, _cwd: Option<&str>, _text: &str, _fork: bool) -> Delivered {
            self.resumed += 1;
            Ok("pid 9".into())
        }
    }

    fn sent(router: &Router, typed: Delivered, hooked: bool) -> (Fake<'_>, Value) {
        xenonet_platforms::install();
        let store = Tables::memory();
        let id = store.send(&json!({ "sender": "you", "target": S, "body": "hi", "recipients": [S] }), 1.0).unwrap();
        (
            Fake { router, store, typed, hooked, took: vec![], pushes: 0, armed: 0, ended: false, for_good: None, resumed: 0 },
            json!({ "id": id, "from": xenonet_model::ids::YOU, "to": [S], "text": "hi" }),
        )
    }

    #[test]
    fn a_push_carries_the_message_alone_though_its_own_prompt_hook_fires_first() {
        let router = Router::default();
        let (mut h, m) = sent(&router, Ok("%1".into()), true);
        router.route(&mut h, &m).unwrap();
        assert_eq!((h.pushes, h.took.clone()), (1, vec![]), "typed, and not handed to the prompt's hook too");
        let rec = &router.list(1)[0];
        assert_eq!((rec["state"].clone(), rec["how"].clone()), (json!("live"), json!("tmux")));
        assert_eq!((rec["ackedAt"].clone(), h.armed), (json!(1), 0), "that hook is its ack, so it isn't told again a minute later");
    }

    #[test]
    fn a_session_ended_for_good_is_resumed_by_the_persons_message_and_by_no_other() {
        const ENDED: &str = "codex:0190d3e0-0000-7000-8000-00000000ab01";
        xenonet_platforms::install();
        let went = |from: &str, for_good: bool, start_end: bool| {
            let router = Router::default();
            let store = Tables::memory();
            let id = store.send(&json!({ "sender": from, "target": ENDED, "body": "go on", "recipients": [ENDED] }), 1.0).unwrap();
            let for_good = for_good.then(|| "its last run reached its time limit".to_string());
            let mut h = Fake { router: &router, store, typed: Err("no pane".into()), hooked: false, took: vec![], pushes: 0, armed: 0, ended: true, for_good, resumed: 0 };
            let way = router.way(&mut h, from, &json!({ "id": ENDED, "app": "codex", "status": "ended", "ended": true }));
            router.route(&mut h, &json!({ "id": id, "from": from, "to": [ENDED], "text": "go on", "startEnd": start_end })).unwrap();
            (h.resumed, way.is_some(), router.list(1)[0].to_string())
        };
        let other = "claude:0190d3e0-0000-7000-8000-00000000ab02";
        assert_eq!(went(other, false, false).0, 1, "the control: any sender may, with your allowance");
        let (resumed, way, rec) = went(other, true, false);
        assert_eq!((resumed, way), (0, false), "{rec}");
        // Not even with the end of a start it asked for, which wakes without your allowance.
        assert_eq!(went(other, true, true).0, 0);
        assert_eq!((went("you", true, false).0, went(xenonet_model::ids::YOU, true, false).0), (1, 1), "your message is your word");
    }

    #[test]
    fn a_push_that_fails_leaves_the_message_for_the_hooks() {
        let router = Router::default();
        let (mut h, m) = sent(&router, Err("no pane".into()), false);
        router.route(&mut h, &m).unwrap();
        assert_eq!(router.list(1)[0]["state"], json!("next-turn"));
        assert_eq!(h.read(), vec![1.0], "unread, once");
    }

    #[test]
    fn a_message_a_hook_took_already_is_not_pushed_too() {
        let router = Router::default();
        let (mut h, m) = sent(&router, Ok("%1".into()), false);
        assert_eq!(h.read(), vec![1.0]);
        router.route(&mut h, &m).unwrap();
        assert_eq!((h.pushes, router.list(1)[0]["state"].clone()), (0, json!("next-turn")));
    }
}
