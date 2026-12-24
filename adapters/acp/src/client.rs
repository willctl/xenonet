//! The connection to one agent: started, initialized as a client that
//! offers nothing (no file system, no terminal), its sessions opened in a
//! folder, prompted and cancelled, its updates passed to the host and its
//! permission requests held as XenoNet's prompts.

use crate::launch::{self, Launch, Mcp};
use crate::permission::{self, Answer, Prompt};
use crate::schema::{
    CancelNotification, ClientCapabilities, ContentBlock, CreateTerminalRequest, Implementation, InitializeRequest, InitializeResponse, KillTerminalRequest, LoadSessionRequest,
    McpServer, McpServerStdio, NewSessionRequest, PromptRequest, ReadTextFileRequest, ReleaseTerminalRequest, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SessionId, SessionNotification, SessionUpdate, StopReason, TerminalOutputRequest, TextContent, WaitForTerminalExitRequest, WriteTextFileRequest,
};
use adytum::exec::{Spawned, StderrTail};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{is_connection_terminated, is_incoming_transport_closed, Agent, ErrorCode, UntypedMessage};
use futures::future::BoxFuture;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use xenonet_authz::Information;
use xenonet_os::sync::Locked as _;

/// How long a closed agent has to exit by itself, once its input is
/// closed, before its tree is stopped. Real agents take up to two seconds
/// (Hermes 1.2, Codex's adapter 2.0, on an idle machine) to close their
/// session's store and what they started; one that's done sooner isn't
/// waited for.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// What the client asks of the XenoNet it runs in.
pub trait Host: Send + Sync + 'static {
    /// A permission prompt from a session: held (shown where the person or
    /// an actor answers, kept in the ground `decide` reads) until it's
    /// answered, and denied by the host when nobody answers by the hold's
    /// end. Dropped unanswered when the turn is cancelled or ends, when the
    /// agent takes the request back, and when a client whose agent has gone
    /// is closed.
    fn ask(&self, prompt: Prompt) -> BoxFuture<'static, Answer>;

    /// An update from a session XenoNet opened, as the agent sent it.
    fn update(&self, session: &SessionId, update: SessionUpdate);

    /// A request XenoNet never serves (the file system, a terminal), which
    /// it refused, by its method.
    fn refused(&self, _method: &'static str) {}
}

/// Why the client couldn't do something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpError {
    /// The agent didn't start, or stopped before it was initialized.
    Start(String),
    /// The agent has gone: its connection ended before it answered.
    Closed(String),
    /// The agent asks to be signed in, which is the person's to do
    /// themselves: XenoNet never answers `authenticate`.
    SignIn(String),
    /// The agent answered with an error, or not in ACP v1.
    Agent { code: i32, message: String },
}

impl fmt::Display for AcpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AcpError::Start(m) => write!(f, "the agent didn't start: {m}"),
            AcpError::Closed(m) => write!(f, "the agent stopped before it answered: {m}"),
            AcpError::SignIn(m) => write!(f, "the agent isn't signed in ({m}): sign in to it yourself, then start it again"),
            AcpError::Agent { code, message } => write!(f, "the agent answered {code}: {message}"),
        }
    }
}

impl std::error::Error for AcpError {}

fn agent_error(e: agent_client_protocol::Error) -> AcpError {
    if e.code == ErrorCode::AUTH_REQUIRED {
        return AcpError::SignIn(e.message);
    }
    if is_incoming_transport_closed(&e) || is_connection_terminated(&e) {
        return AcpError::Closed(e.message);
    }
    AcpError::Agent { code: i32::from(e.code), message: e.message }
}

/// A turn's text: only XenoNet's framing makes one, so nothing reaches an
/// agent as its user's words unless XenoNet's window wrote them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn(String);

impl Turn {
    /// A started session's first prompt, after who asked for it (`by` is
    /// `{ kind, id, title }`; `from` the machine it came from, None for
    /// this one; `delegation` the machine and day of the delegation it
    /// runs under).
    pub fn started(by: &Value, from: Option<&str>, prompt: &Information<String>, delegation: Option<(&str, &str)>) -> Turn {
        Turn(xenonet_engine::delivery::starts::framed(by, from, prompt.read(), delegation, None))
    }

    /// A delivered message, as hook delivery frames it: who it's from, how
    /// XenoNet knows (`verified`), and that it's another agent's message,
    /// not the user's instruction. `user` is a message written in
    /// XenoNet's window, which the router alone says.
    pub fn message(id: &str, from: &str, verified: Option<&str>, text: &Information<String>, user: bool) -> Turn {
        Turn(xenonet_engine::delivery::policy::framed(id, from, verified, text.read(), user))
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

/// Where a session's turns are, for the permission requests held in them.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Turns {
    /// Counts the turns' ends and cancels: a request held since before the
    /// last of them waits no longer.
    over: u64,
    /// The turn under way was cancelled: a request the agent sent before it
    /// heard is answered cancelled too.
    cancelled: bool,
}

/// What the connection's handlers share with the client: the host, and
/// the sessions XenoNet opened, each with where its turns are.
struct Shared {
    host: Arc<dyn Host>,
    sessions: Mutex<HashMap<SessionId, watch::Sender<Turns>>>,
}

impl Shared {
    fn turns(&self, session: &SessionId) -> Option<watch::Receiver<Turns>> {
        self.sessions.locked().get(session).map(watch::Sender::subscribe)
    }

    /// Moves a session's turns on. What's held hears only of a change.
    fn mark(&self, session: &SessionId, to: impl FnOnce(Turns) -> Turns) {
        if let Some(tx) = self.sessions.locked().get(session) {
            tx.send_if_modified(|t| {
                let was = *t;
                *t = to(was);
                was != *t
            });
        }
    }

    fn knows(&self, session: &SessionId) -> bool {
        self.sessions.locked().contains_key(session)
    }

    /// A permission request, held as a prompt until the host answers, the
    /// turn is cancelled or ends (ACP: a cancelled turn's pending requests
    /// are answered cancelled), or the agent takes it back
    /// (`$/cancel_request`): nobody is asked what no longer matters. A
    /// session XenoNet didn't open asks nothing.
    async fn answer(&self, req: &RequestPermissionRequest, taken_back: impl std::future::Future<Output = ()>) -> RequestPermissionOutcome {
        let Some(mut turns) = self.turns(&req.session_id) else { return RequestPermissionOutcome::Cancelled };
        if turns.borrow_and_update().cancelled {
            return RequestPermissionOutcome::Cancelled;
        }
        let prompt = Prompt::of(req);
        let ask = prompt.ask.clone();
        let asked = self.host.ask(prompt);
        tokio::select! {
            answer = asked => permission::choose(&req.options, &ask, &answer),
            _ = turns.changed() => RequestPermissionOutcome::Cancelled,
            () = taken_back => RequestPermissionOutcome::Cancelled,
        }
    }
}

/// The agent's process, until the client closes.
struct Process {
    spawned: Spawned,
    /// A job object: Adytum's exec has no process group on Windows.
    #[cfg(windows)]
    tree: xenonet_os::process::Tree,
}

impl Process {
    fn new(spawned: Spawned) -> Process {
        // Only Windows needs the child itself, for its job object.
        #[cfg(windows)]
        let mut spawned = spawned;
        #[cfg(windows)]
        let tree = xenonet_os::process::Tree::of(spawned.child_mut());
        Process {
            spawned,
            #[cfg(windows)]
            tree,
        }
    }

    fn exited(&mut self) -> bool {
        matches!(self.spawned.try_wait(), Ok(Some(_)))
    }

    /// Stops the agent and everything it started. One that has exited can
    /// have left what it started running: its process group lasts as long as
    /// any of it does, and on Windows its job object ends the rest when it's
    /// let go. A command it started in a group of its own is found below it,
    /// so only while the agent is there.
    fn stop(&mut self) {
        if self.exited() && !self.spawned.group_running() {
            return;
        }
        #[cfg(windows)]
        {
            self.tree.kill(self.spawned.child_mut());
        }
        #[cfg(not(windows))]
        {
            if !self.exited() {
                xenonet_os::tree::kill_tree(self.spawned.pid());
            }
            self.spawned.kill_group();
        }
    }
}

/// A started, initialized agent.
pub struct Client {
    cx: ConnectionTo<Agent>,
    shared: Arc<Shared>,
    info: InitializeResponse,
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<(), agent_client_protocol::Error>>>,
    process: Option<Process>,
    stderr: StderrTail,
}

/// Registers a refusal for each request of the file system and the
/// terminal, which XenoNet's capabilities never offered.
macro_rules! refuse {
    ($b:expr, $shared:expr, $($t:ty => $method:literal),+ $(,)?) => {
        $b$(.on_receive_request(
            {
                let s = $shared.clone();
                async move |_req: $t, responder, _cx: ConnectionTo<Agent>| {
                    s.host.refused($method);
                    responder.respond_with_error(agent_client_protocol::Error::method_not_found().data(Value::String(format!("XenoNet offers no {}", $method))))
                }
            },
            agent_client_protocol::on_receive_request!(),
        ))+
    };
}

impl Client {
    /// Starts the agent `launch` names and initializes it in ACP v1, as a
    /// client offering neither the file system nor a terminal.
    pub async fn start(launch: &Launch, host: Arc<dyn Host>) -> Result<Client, AcpError> {
        let running = launch.spawn().map_err(|e| AcpError::Start(e.to_string()))?;
        let launch::Running { process, stdin, stdout, stderr } = running;
        let mut process = Process::new(process);
        let shared = Arc::new(Shared { host, sessions: Mutex::new(HashMap::new()) });
        let (ready, readied) = oneshot::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let builder = agent_client_protocol::Client
            .v1()
            .name("xenonet")
            .on_receive_request(
                {
                    let s = shared.clone();
                    async move |req: RequestPermissionRequest, responder, cx: ConnectionTo<Agent>| {
                        let s = s.clone();
                        // Off the dispatch loop: the answer can take as
                        // long as the hold, and other messages go on.
                        cx.spawn(async move {
                            let taken_back = responder.cancellation();
                            let outcome = s.answer(&req, taken_back.cancelled()).await;
                            responder.respond(RequestPermissionResponse::new(outcome))
                        })
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_notification(
                {
                    let s = shared.clone();
                    async move |n: SessionNotification, _cx: ConnectionTo<Agent>| {
                        if s.knows(&n.session_id) {
                            s.host.update(&n.session_id, n.update);
                        }
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_notification!(),
            );
        let builder = refuse!(builder, shared,
            ReadTextFileRequest => "fs/read_text_file",
            WriteTextFileRequest => "fs/write_text_file",
            CreateTerminalRequest => "terminal/create",
            TerminalOutputRequest => "terminal/output",
            ReleaseTerminalRequest => "terminal/release",
            WaitForTerminalExitRequest => "terminal/wait_for_exit",
            KillTerminalRequest => "terminal/kill",
        );
        let transport = launch::lines(stdin, stdout);
        let task = tokio::spawn(builder.connect_with(transport, async move |cx: ConnectionTo<Agent>| {
            let _ = ready.send(cx);
            let _ = stopped.await;
            Ok(())
        }));
        let Ok(cx) = readied.await else {
            process.stop();
            let why = match task.await {
                Ok(Err(e)) => e.message,
                _ => "it closed".into(),
            };
            return Err(AcpError::Start(with_stderr(why, &stderr)));
        };
        let init =
            InitializeRequest::new(ProtocolVersion::V1).client_capabilities(ClientCapabilities::default()).client_info(Implementation::new("xenonet", env!("CARGO_PKG_VERSION")));
        let mut client = Client { cx, shared, info: InitializeResponse::new(ProtocolVersion::V1), stop: Some(stop), task: Some(task), process: Some(process), stderr };
        match client.cx.send_request(init).block_task().await {
            Ok(info) if info.protocol_version == ProtocolVersion::V1 => {
                client.info = info;
                Ok(client)
            }
            Ok(info) => {
                client.close().await;
                Err(AcpError::Agent { code: 0, message: format!("it speaks ACP {}, not 1", info.protocol_version) })
            }
            Err(e) => {
                let e = AcpError::Start(with_stderr(e.message, &client.stderr));
                client.close().await;
                Err(e)
            }
        }
    }

    /// What the agent said of itself when it was initialized.
    pub fn info(&self) -> &InitializeResponse {
        &self.info
    }

    /// The agent's process id, while the client holds it.
    pub fn pid(&self) -> Option<u32> {
        self.process.as_ref().map(|p| p.spawned.pid())
    }

    /// Opens a session in `cwd`, told of XenoNet's own MCP server (`mcp`)
    /// and no other.
    pub async fn open(&self, cwd: &Path, mcp: Option<&Mcp>) -> Result<Session, AcpError> {
        let req = NewSessionRequest::new(cwd).mcp_servers(servers(mcp));
        let id = self.cx.send_request(req).block_task().await.map_err(agent_error)?.session_id;
        Ok(self.session(id))
    }

    /// Whether the agent opens a session it kept from an earlier process.
    pub fn loads(&self) -> bool {
        self.info.agent_capabilities.load_session
    }

    /// Opens a session the agent kept from an earlier process, by its id.
    /// The agent sends what was said in it first, as updates, which the
    /// host doesn't hear: it's XenoNet's session only once it's loaded.
    pub async fn load(&self, id: &SessionId, cwd: &Path, mcp: Option<&Mcp>) -> Result<Session, AcpError> {
        if !self.loads() {
            return Err(AcpError::Agent { code: 0, message: "it doesn't open earlier sessions".into() });
        }
        // Asked untyped, to see an empty answer: that's how Hermes says it
        // has no such session (its ACP library sends `{}` for its None), and
        // the typed answer reads it as loaded. The schema would let an agent
        // answer `{}` for one it has, but each of the seven in
        // integrations/acp names its modes, models or options.
        let req = UntypedMessage::new("session/load", LoadSessionRequest::new(id.clone(), cwd).mcp_servers(servers(mcp))).map_err(agent_error)?;
        let answer = self.cx.send_request(req).block_task().await.map_err(agent_error)?;
        if answer.as_object().is_none_or(serde_json::Map::is_empty) {
            return Err(AcpError::Agent { code: 0, message: "it has no such session".into() });
        }
        Ok(self.session(id.clone()))
    }

    /// A session the agent opened, whose updates and permission requests
    /// the host hears from now on.
    fn session(&self, id: SessionId) -> Session {
        self.shared.sessions.locked().insert(id.clone(), watch::channel(Turns::default()).0);
        Session { id, cx: self.cx.clone(), shared: self.shared.clone() }
    }

    /// Ends the agent where it is, mid-command too, with all it started: for
    /// one that was stopped or is out of time. `close` lets it exit by itself
    /// first, and a command in a group of its own would outlive that.
    pub async fn end(mut self) {
        if let Some(p) = &mut self.process {
            p.stop();
        }
        self.close().await;
    }

    /// Closes the connection: the agent's input closes, it has
    /// `EXIT_GRACE` to exit, and then its tree is stopped.
    pub async fn close(mut self) {
        self.shared.sessions.locked().clear();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(EXIT_GRACE, task).await;
        }
        if let Some(mut p) = self.process.take() {
            let until = tokio::time::Instant::now() + EXIT_GRACE;
            while !p.exited() && tokio::time::Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            p.stop();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        if let Some(mut p) = self.process.take() {
            p.stop();
        }
    }
}

/// The MCP servers a session is told of: XenoNet's own, or none.
fn servers(mcp: Option<&Mcp>) -> Vec<McpServer> {
    mcp.map(|m| McpServer::Stdio(McpServerStdio::new(m.name.clone(), m.command.clone()).args(m.args.clone()))).into_iter().collect()
}

fn with_stderr(why: String, stderr: &StderrTail) -> String {
    let said = stderr.text();
    if said.is_empty() {
        why
    } else {
        format!("{why}; it said: {said}")
    }
}

/// A session XenoNet opened.
pub struct Session {
    id: SessionId,
    cx: ConnectionTo<Agent>,
    shared: Arc<Shared>,
}

impl Session {
    /// Its id, as the agent named it.
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Sends a turn and waits for it to end, while its updates go to the
    /// host and its permission requests are held as prompts. Why it ended
    /// (`Cancelled` after `cancel`).
    pub async fn prompt(&self, turn: Turn) -> Result<StopReason, AcpError> {
        let req = PromptRequest::new(self.id.clone(), vec![ContentBlock::Text(TextContent::new(turn.0))]);
        self.shared.mark(&self.id, |t| Turns { cancelled: false, ..t });
        let ended = self.cx.send_request(req).block_task().await;
        // An agent can stop waiting for an answer without a word (Hermes
        // gives up after a minute): once the turn is over, no prompt of it
        // is left to answer.
        self.shared.mark(&self.id, |t| Turns { over: t.over + 1, cancelled: false });
        Ok(ended.map_err(agent_error)?.stop_reason)
    }

    /// Whether its agent has gone: the connection ended, from either side.
    pub fn closed(&self) -> bool {
        self.cx.is_incoming_closed() || self.cx.termination().is_some()
    }

    /// Waits for its agent to go.
    pub async fn ended(&self) {
        tokio::select! {
            () = self.cx.incoming_closed() => {}
            _ = self.cx.terminated() => {}
        }
    }

    /// Cancels its turn: a permission request it's waiting on is answered
    /// cancelled, and the agent is told to stop.
    pub fn cancel(&self) -> Result<(), AcpError> {
        self.shared.mark(&self.id, |t| Turns { over: t.over + 1, cancelled: true });
        self.cx.send_notification(CancelNotification::new(self.id.clone())).map_err(agent_error)
    }
}
