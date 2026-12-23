//! The apps XenoNet starts over ACP (the registry's `acp`): the runtime's
//! ACP side (`crate::compose::runtime::acp::Acp`), on the generic ACP client
//! (xenonet-acp). Each session XenoNet starts is one agent process, one
//! `Client`, held open between turns and closed when it's been idle for
//! `IDLE`, or as soon as its agent has gone. When the service stops, the
//! agent's input closes with it, which ends the agent. A closed session
//! of an app XenoNet has no resume for (Hermes) is opened again, in a new
//! agent process, by the next message to it (`session/load`); XenoNet
//! remembers `RESTED` of them, until it stops.
//!
//! - A start: the agent's command as its adapter found it, run with the
//!   service's environment as a resumed turn's is (no other app's marks),
//!   which the client strips of XenoNet's credentials and every token; a
//!   session opened in the folder; and the first prompt as a `Turn`, framed
//!   with who asked.
//! - Its id on the map is `<app>:<the agent's session id>`: the agent picks
//!   it, and Grok Build's transcript folder is named by it. XenoNet's own
//!   agent ids stay behind this edge: the router and the asks name the
//!   session as the map does, and this side alone knows the ACP session.
//! - A message the router routes to it, after its consent and wake checks,
//!   is its next turn, framed as hook delivery frames it.
//! - A permission request is an ask held in the runtime's asks, shown in
//!   Needs you, and answered there by the person, an actor's allow scope,
//!   or its hold running out (a Deny); it's withdrawn if the agent goes. An Allow carries what decide made
//!   for that ask, which the client checks before it picks allow-once.
//! - What the session does goes to the activity feed, for an app whose
//!   transcripts XenoNet doesn't read (Grok Build's it reads).

use crate::compose::runtime::acp::{Acp, Failed, Message, Start, Started};
use crate::compose::runtime::starts::Answer as Told;
use crate::compose::runtime::Runtime;
use futures::future::BoxFuture;
use futures::FutureExt as _;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use xenonet_acp::schema::{ContentBlock, SessionId, SessionUpdate, StopReason, ToolKind};
use xenonet_acp::{AcpError, Answer, Client, Host, Launch, Prompt, Session, Turn};
use xenonet_api::From;
use xenonet_authz::Information;
use xenonet_engine::delivery::starts::Finish;
use xenonet_os::sync::Locked as _;

/// How long a session is held open after its last turn, for a reply,
/// before its agent is closed.
const IDLE: Duration = Duration::from_mins(30);
/// How long an agent has to start and open its session.
const OPENS: Duration = Duration::from_secs(90);
/// How long it has to open one again, while the message that asks for it
/// waits: the router tries no other way until then.
const REOPENS: Duration = Duration::from_secs(30);
/// Closed sessions remembered at most, the last ones.
const RESTED: usize = 20;

/// Puts the ACP side in place on the runtime.
pub fn plug(w: &Arc<Runtime>) {
    let _ = w.acp.set(Arc::new(AcpSide::new(IDLE)));
}

pub struct AcpSide {
    /// How long a session is held open after its last turn.
    idle: Duration,
    sessions: Arc<Sessions>,
}

#[derive(Default)]
struct Sessions {
    /// The sessions held open, by their id on the map.
    open: Mutex<HashMap<String, Arc<Held>>>,
    /// The closed ones a message opens again, oldest first.
    rested: Mutex<VecDeque<Rested>>,
}

/// A session, open or closed: whose it is, how its agent is started, in
/// its folder, and who hears its turns end.
#[derive(Clone)]
struct Known {
    app: String,
    /// Its id on the map.
    agent: String,
    launch: Launch,
    told: Told,
    w: Weak<Runtime>,
}

/// A session whose agent was closed, and its id there.
struct Rested {
    known: Known,
    id: SessionId,
}

/// A session XenoNet holds open: its client (taken when it's closed), the
/// session, and its turns.
struct Held {
    known: Known,
    client: tokio::sync::Mutex<Option<Client>>,
    session: Session,
    host: Arc<Hears>,
    /// A turn is under way.
    busy: AtomicBool,
    /// Counts the turns, so an idle close knows no turn came since.
    turns: AtomicU64,
}

impl Held {
    fn new(known: Known, client: Client, session: Session, host: Arc<Hears>) -> Arc<Held> {
        let _ = host.agent.set(known.agent.clone());
        Arc::new(Held { known, client: tokio::sync::Mutex::new(Some(client)), session, host, busy: AtomicBool::new(false), turns: AtomicU64::new(0) })
    }

    /// Takes the session for one turn: false when it's in one.
    fn take_turn(&self) -> bool {
        self.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

/// What the client tells XenoNet of one agent: its permission requests,
/// held as asks, and its sessions' updates.
struct Hears {
    w: Weak<Runtime>,
    app: String,
    /// The session's id on the map, once it's open.
    agent: OnceLock<String>,
    /// Whether the activity feed hears of it here (the map doesn't read
    /// its transcripts).
    feed: bool,
    /// The turn's words so far, and the tools denied in it.
    said: Mutex<String>,
    denied: Arc<Mutex<Vec<String>>>,
}

impl Hears {
    fn new(w: &Arc<Runtime>, app: &str) -> Arc<Hears> {
        let feed = xenonet_adapter::platforms().get(app).is_none_or(|p| !p.app().has("lines"));
        Arc::new(Hears { w: Arc::downgrade(w), app: app.to_string(), agent: OnceLock::new(), feed, said: Mutex::default(), denied: Arc::default() })
    }

    fn agent(&self, session: &SessionId) -> String {
        self.agent.get().cloned().unwrap_or_else(|| format!("{}:{}", self.app, session.0))
    }

    fn turn_begins(&self) {
        self.said.locked().clear();
        self.denied.locked().clear();
    }
}

impl Host for Hears {
    fn ask(&self, prompt: Prompt) -> BoxFuture<'static, Answer> {
        let Some(w) = self.w.upgrade() else { return async { Answer::Deny }.boxed() };
        let me = self.agent(&prompt.session);
        let tool = Some(prompt.title.read().trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| "a tool".into());
        let denied = self.denied.clone();
        // Dropped with the answer's future, which the client drops when
        // the agent has gone or its turn was cancelled.
        let withdraw = crate::compose::runtime::asks::Withdraw::new(w.clone());
        let gone = withdraw.gone();
        // Held on a blocking thread, as a run's ask is: the hold can last
        // ten minutes.
        let asked = tokio::task::spawn_blocking(move || {
            let ok = crate::compose::runtime::asks::hold_acp(&w, &me, None, &prompt.ask, &tool, prompt.kind, prompt.input.read(), &gone);
            (ok, tool)
        });
        async move {
            let _withdraw = withdraw;
            match asked.await {
                Ok((Some(ok), _)) => Answer::Allow(ok),
                Ok((None, tool)) => {
                    denied.locked().push(tool);
                    Answer::Deny
                }
                Err(_) => Answer::Deny,
            }
        }
        .boxed()
    }

    fn update(&self, session: &SessionId, update: SessionUpdate) {
        if let SessionUpdate::AgentMessageChunk(c) = &update {
            if let ContentBlock::Text(t) = &c.content {
                self.said.locked().push_str(&t.text);
            }
        }
        if !self.feed {
            return;
        }
        let Some(w) = self.w.upgrade() else { return };
        if let Some(ev) = activity(&self.app, &self.agent(session), &update, xenonet_text::time::now_ms()) {
            w.emit(From::State, "activity", ev);
        }
    }

    fn refused(&self, method: &'static str) {
        if let Some(w) = self.w.upgrade() {
            w.log("warn", "acp.refused", &format!("{} asked for {method}, which XenoNet never offers", self.app));
        }
    }
}

/// What a session update shows in the activity feed, as the map's readers
/// write a tool call or a turn's end: None for what it doesn't show.
pub fn activity(app: &str, session: &str, update: &SessionUpdate, now: f64) -> Option<Value> {
    let SessionUpdate::ToolCall(call) = update else { return None };
    let category = match call.kind {
        ToolKind::Read | ToolKind::Search => "read",
        ToolKind::Edit | ToolKind::Delete | ToolKind::Move => "edit",
        ToolKind::Execute => "shell",
        ToolKind::Fetch => "web",
        _ => "tool",
    };
    let files: Vec<String> = call.locations.iter().map(|l| l.path.to_string_lossy().into_owned()).collect();
    let mut ev = json!({ "sessionId": session, "app": app, "kind": "tool", "category": category, "detail": clip(&call.title, 200), "ts": now });
    if !files.is_empty() {
        ev["files"] = json!(files);
    }
    Some(ev)
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// How a turn ended, as a start's answer reads a run's: its last words,
/// whether it failed, and the tools denied in it.
pub fn finish(ended: &Result<StopReason, AcpError>, said: &str, denied: Vec<String>) -> Finish {
    match ended {
        Ok(StopReason::EndTurn | StopReason::Cancelled) => Finish { text: said.trim().to_string(), error: false, denied },
        Ok(other) => Finish { text: format!("the turn ended: {}", stop_words(*other)), error: true, denied },
        Err(e) => Finish { text: e.to_string(), error: true, denied },
    }
}

fn stop_words(s: StopReason) -> &'static str {
    match s {
        StopReason::MaxTokens => "it reached its most tokens",
        StopReason::MaxTurnRequests => "it reached its most requests in a turn",
        StopReason::Refusal => "the agent refused it",
        _ => "it stopped",
    }
}

/// The variables that mark a process as another app's session, as the
/// registry's adapters give them: the agent leaves them out.
fn marks(app: &str) -> Vec<&'static str> {
    xenonet_engine::delivery::apps::apps().into_iter().filter(|(a, _)| a.id != app).filter_map(|(_, w)| w.marks).collect()
}

/// Waits on async work from whichever thread a start runs on: a blocking
/// thread, or a worker of the service's runtime.
fn wait<T: Send + 'static>(w: &Runtime, f: impl std::future::Future<Output = T> + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    w.rt.spawn(async move {
        let _ = tx.send(f.await);
    });
    if tokio::runtime::Handle::try_current().is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread) {
        tokio::task::block_in_place(|| rx.recv().ok())
    } else {
        rx.recv().ok()
    }
}

/// Starts an agent and opens a session in its folder: a new one, or
/// `earlier`, which it kept. With none in `within`, the client is dropped,
/// which stops the agent's tree. XenoNet's own MCP server isn't named in
/// the session: the app's own settings name it, as `xenonet connect` wrote
/// them.
fn open(w: &Runtime, launch: Launch, host: Arc<Hears>, earlier: Option<SessionId>, within: Duration) -> Result<(Client, Session), AcpError> {
    let opened = wait(w, async move {
        tokio::time::timeout(within, async move {
            let client = Client::start(&launch, host).await?;
            let session = match &earlier {
                Some(id) => client.load(id, launch.cwd(), None).await,
                None => client.open(launch.cwd(), None).await,
            };
            match session {
                Ok(session) => Ok((client, session)),
                Err(e) => {
                    client.close().await;
                    Err(e)
                }
            }
        })
        .await
        .ok()
    });
    opened.flatten().unwrap_or_else(|| Err(AcpError::Start(format!("it opened no session in {} s", within.as_secs()))))
}

/// Whether a message opens a closed session of `app` again here: not where
/// XenoNet resumes the app's sessions, which knows if one is open in the
/// app itself by then.
fn reopens(app: &str) -> bool {
    xenonet_engine::delivery::apps::of(app).is_none_or(|w| w.resume.is_none())
}

/// Whether a session may take a turn now, looked at once it can be seen
/// among the open ones: stopping everything pauses XenoNet and then ends what
/// is open, so it saw this session, or this sees the pause. And no turn runs
/// with limits that can't be read.
fn may_run(w: &Runtime) -> Result<(), String> {
    crate::compose::runtime::bounds::limits(w)?;
    if w.policy.with(|p, _| p.paused()) {
        return Err("XenoNet is paused here, so it starts nothing until it's resumed".into());
    }
    Ok(())
}

impl AcpSide {
    /// `idle` is how long a session is held open after its last turn.
    pub fn new(idle: Duration) -> AcpSide {
        AcpSide { idle, sessions: Arc::default() }
    }

    /// Opens a closed session again, for a message: held, its turn taken.
    /// One its agent says it can't open is forgotten; one whose agent
    /// didn't start or isn't signed in is kept for the next message.
    fn reopen(&self, agent: &str) -> Result<Arc<Held>, String> {
        let rested = {
            let mut all = self.sessions.rested.locked();
            all.iter().position(|r| r.known.agent == agent).and_then(|i| all.remove(i))
        };
        let Rested { known, id } = rested.ok_or("XenoNet holds no such session open")?;
        let w = known.w.upgrade().ok_or("XenoNet is stopping")?;
        if let Err(why) = may_run(&w) {
            self.sessions.rest(Rested { known, id });
            return Err(why);
        }
        let host = Hears::new(&w, &known.app);
        match open(&w, known.launch.clone(), host.clone(), Some(id.clone()), REOPENS) {
            Ok((client, session)) => {
                let held = Held::new(known, client, session, host);
                held.take_turn();
                self.sessions.open.locked().insert(agent.to_string(), held.clone());
                Ok(held)
            }
            Err(e) => {
                if !matches!(e, AcpError::Agent { .. }) {
                    self.sessions.rest(Rested { known, id });
                }
                Err(format!("it couldn't be opened again: {e}"))
            }
        }
    }

    /// A turn of a held session: its updates heard, its end told to
    /// whoever asked for the start, and the session closed once it's been
    /// idle for `idle`, or its agent has gone.
    fn run(&self, held: Arc<Held>, turn: Turn) {
        let Some(w) = held.known.w.upgrade() else { return };
        let (sessions, idle) = (self.sessions.clone(), self.idle);
        held.busy.store(true, Ordering::SeqCst);
        let n = held.turns.fetch_add(1, Ordering::SeqCst) + 1;
        held.host.turn_begins();
        // Whoever started or messaged it saw that these could be read.
        let limits = crate::compose::runtime::bounds::limits(&w).unwrap_or_default();
        w.rt.clone().spawn(async move {
            let at = Instant::now();
            let time = Duration::from_secs_f64(limits.ms() / 1000.0);
            let Ok(ended) = tokio::time::timeout(time, held.session.prompt(turn)).await else {
                // Its time is up: the session ends with its agent, and isn't
                // among the ones a message opens again.
                let Known { app, agent, told, w, .. } = &held.known;
                // Kept as ended before it is let go, so no message finds it
                // closed and free to resume.
                if let Some(w) = w.upgrade() {
                    crate::compose::runtime::bounds::for_good(&w, agent, xenonet_engine::delivery::limits::Ended::Time);
                }
                sessions.open.locked().remove(agent);
                if let Some(client) = held.client.lock().await.take() {
                    client.end().await;
                }
                if let Some(w) = w.upgrade() {
                    let why = xenonet_engine::delivery::limits::Ended::Time;
                    let mut body = json!({ "session": agent, "minutes": limits.minutes, "app": app, "live": false });
                    crate::compose::runtime::bounds::tell(&mut body, why, limits);
                    w.log("warn", "acp", &format!("{agent}: {}", why.words(limits)));
                    told(&w, "ended", body);
                }
                return;
            };
            let said = held.host.said.locked().clone();
            let denied = std::mem::take(&mut *held.host.denied.locked());
            let f = finish(&ended, &said, denied);
            held.busy.store(false, Ordering::SeqCst);
            let minutes = (at.elapsed().as_secs_f64() / 60.0).round();
            let Known { app, agent, told, w, .. } = &held.known;
            if let Some(w) = w.upgrade() {
                if held.host.feed {
                    let interrupted = matches!(ended, Ok(StopReason::Cancelled));
                    w.emit(From::State, "activity", json!({ "sessionId": agent, "app": app, "kind": "turn-end", "interrupted": interrupted, "ts": xenonet_text::time::now_ms() }));
                }
                let body = crate::compose::runtime::starts::acp_turn_end(&w, app, agent, &f, minutes, !held.session.closed());
                told(&w, "ended", body);
            }
            // It waits `idle` for a reply, or until its agent goes; the last
            // turn's wait is the one that closes it.
            tokio::select! {
                () = tokio::time::sleep(idle) => {
                    // Taking the turn keeps a message from starting one now.
                    if held.turns.load(Ordering::SeqCst) != n || !held.take_turn() {
                        return;
                    }
                }
                () = held.session.ended() => {
                    if held.turns.load(Ordering::SeqCst) != n {
                        return;
                    }
                }
            }
            let Some(client) = held.client.lock().await.take() else { return };
            sessions.open.locked().remove(agent);
            let loads = client.loads();
            client.close().await;
            // Only now, so no message starts a second agent on it before.
            if loads && reopens(app) {
                sessions.rest(Rested { known: held.known.clone(), id: held.session.id().clone() });
            }
            if let Some(w) = w.upgrade() {
                w.log("info", "acp", &format!("{agent}'s agent was closed"));
                told(&w, "ended", json!({ "session": agent, "minutes": 0, "app": app, "live": false, "closed": true }));
            }
        });
    }
}

impl Sessions {
    fn rest(&self, r: Rested) {
        let mut all = self.rested.locked();
        all.push_back(r);
        if all.len() > RESTED {
            all.pop_front();
        }
    }
}

impl Acp for AcpSide {
    fn start(&self, w: &Arc<Runtime>, s: Start) -> Result<Started, Failed> {
        crate::compose::runtime::bounds::limits(w).map_err(Failed::Unproven)?;
        let env = xenonet_engine::delivery::resume::resume_env(std::env::vars().collect());
        let launch = Launch::new(&s.program, s.args.clone(), &s.cwd, env, &marks(&s.app));
        let host = Hears::new(w, &s.app);
        let opened = open(w, launch.clone(), host.clone(), None, OPENS);
        let name = xenonet_adapter::platforms().get(&s.app).map_or_else(|| s.app.clone(), |p| p.app().name.clone());
        let (client, session) = match opened {
            Ok(x) => x,
            Err(AcpError::SignIn(why)) => return Err(Failed::SignIn(format!("{name} isn't signed in here ({why}): sign in to it yourself, then start it again"))),
            Err(e) => return Err(Failed::Unproven(e.to_string())),
        };
        let agent = format!("{}:{}", s.app, session.id().0);
        let pid = client.pid();
        let held = Held::new(Known { app: s.app, agent: agent.clone(), launch, told: s.answer, w: Arc::downgrade(w) }, client, session, host);
        self.sessions.open.locked().insert(agent.clone(), held.clone());
        // Opening took a while, in which everything may have been stopped. Let
        // go, its client is dropped, which ends its agent.
        if let Err(why) = may_run(w) {
            self.sessions.open.locked().remove(&agent);
            return Err(Failed::Unproven(why));
        }
        let delegation = s.delegation.as_ref().map(|(by, on)| (by.as_str(), on.as_str()));
        let turn = Turn::started(&s.by, s.from.as_deref(), &s.prompt, delegation);
        self.run(held, turn);
        Ok(Started { session: agent, pid })
    }

    fn holds(&self, agent: &str) -> bool {
        match self.sessions.open.locked().get(agent) {
            Some(h) => !h.busy.load(Ordering::SeqCst) && !h.session.closed(),
            None => self.sessions.rested.locked().iter().any(|r| r.known.agent == agent),
        }
    }

    fn deliver(&self, agent: &str, m: Message<'_>) -> Result<String, String> {
        let held = self.sessions.open.locked().get(agent).cloned();
        let reopened = held.is_none();
        let held = if let Some(held) = held {
            // One turn at a time: a second message waits for the hooks.
            if !held.take_turn() {
                return Err("it's in a turn".into());
            }
            // Its agent went since its last turn: the message takes
            // another way.
            if held.session.closed() {
                held.busy.store(false, Ordering::SeqCst);
                return Err("its agent has gone".into());
            }
            held
        } else {
            self.reopen(agent)?
        };
        if let Err(why) = held.known.w.upgrade().ok_or_else(|| "XenoNet is stopping".to_string()).and_then(|w| may_run(&w)) {
            // One opened for this message alone is closed again, and kept for
            // the next as it was.
            if reopened {
                self.sessions.open.locked().remove(agent);
                self.sessions.rest(Rested { known: held.known.clone(), id: held.session.id().clone() });
            }
            held.busy.store(false, Ordering::SeqCst);
            return Err(why);
        }
        let turn = Turn::message(m.id, m.from, m.verified, &Information::new(m.text.to_string()), m.user);
        self.run(held, turn);
        Ok(format!("its next turn, over ACP ({agent})"))
    }

    fn open(&self) -> Vec<String> {
        self.sessions.open.locked().keys().cloned().collect()
    }

    fn stop(&self, agent: &str) -> bool {
        // Out of the open ones first, and not among the rested, so no message
        // reaches it or opens it again.
        let Some(held) = self.sessions.open.locked().remove(agent) else { return false };
        if let Some(w) = held.known.w.upgrade() {
            w.rt.clone().spawn(async move {
                if let Some(client) = held.client.lock().await.take() {
                    client.end().await;
                }
                let Known { app, agent, told, .. } = &held.known;
                let mut body = json!({ "session": agent, "minutes": 0, "app": app, "live": false, "closed": true });
                crate::compose::runtime::bounds::tell(&mut body, xenonet_engine::delivery::limits::Ended::Stopped, xenonet_engine::delivery::limits::Limits::default());
                told(&w, "ended", body);
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_acp::schema::{ToolCall, ToolCallLocation};

    #[test]
    fn a_tool_call_shows_in_the_feed_as_the_readers_write_one() {
        let call = ToolCall::new("t1", "Edit notes.md").kind(ToolKind::Edit).locations(vec![ToolCallLocation::new("/w/notes.md")]);
        let ev = activity("hermes-agent", "hermes-agent:s1", &SessionUpdate::ToolCall(call), 5.0).unwrap();
        assert_eq!(
            ev,
            json!({ "sessionId": "hermes-agent:s1", "app": "hermes-agent", "kind": "tool", "category": "edit", "detail": "Edit notes.md", "files": ["/w/notes.md"], "ts": 5.0 })
        );
        let call = ToolCall::new("t2", "Run tests").kind(ToolKind::Execute);
        assert_eq!(activity("x", "x:s", &SessionUpdate::ToolCall(call), 1.0).unwrap()["category"], "shell");
    }

    #[test]
    fn a_turn_ends_as_a_runs_does() {
        let ok = finish(&Ok(StopReason::EndTurn), " done \n", vec![]);
        assert_eq!((ok.text.as_str(), ok.error), ("done", false));
        let refused = finish(&Ok(StopReason::Refusal), "", vec!["rm".into()]);
        assert!(refused.error && refused.denied == ["rm"]);
        let gone = finish(&Err(AcpError::Start("it closed".into())), "", vec![]);
        assert!(gone.error && gone.text.contains("it closed"));
    }
}
