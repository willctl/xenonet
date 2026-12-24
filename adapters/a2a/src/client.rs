//! Calling an outside agent: a small JSON-RPC and SSE client on a2a-lf's
//! types. A delegation is one SendStreamingMessage; its events come as
//! they happen, and when the connection drops before the task stops,
//! SubscribeToTask picks it up again, until three in a row bring nothing.
//! An agent refuses that for a task that ended meanwhile, so a refusal is
//! followed by one GetTask, which reads how it ended. That's the only use
//! of GetTask: nothing polls it, and no push-notification config is ever
//! sent. A task whose streams keep saying it's working is followed until
//! the caller drops the future.
//!
//! Each call, and each picking up of a stream, fetches the card again and
//! checks it against its pin first, and goes only to the pinned interface,
//! under the guard's rules.

use crate::bearer::{self, Bearer};
use crate::card::{self, Pinned};
use crate::guard::{self, Private};
use crate::outcome::{self, Artifacts, Update};
use crate::{wire, A2aError};
use ::a2a::{
    error_code, methods, CancelTaskRequest, GetTaskRequest, JsonRpcId, JsonRpcRequest, JsonRpcResponse, Message, Part, Role, SendMessageConfiguration, SendMessageRequest,
    StreamResponse, SubscribeToTaskRequest, Task, TaskState,
};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;
use url::Url;

/// The most of one event, or of a plain JSON answer, XenoNet reads.
pub const EVENT_MAX: usize = 256 << 10;
/// How long a stream may go without a byte before XenoNet takes it as
/// dropped.
pub const QUIET: Duration = Duration::from_secs(120);
/// How long a plain call (CancelTask, GetTask) may take.
pub const CALL: Duration = Duration::from_secs(30);
/// How many times in a row a dropped stream is picked up again with
/// nothing to show for it. An agent may end its streams on a timer
/// (XenoNet's own server does), so one that brought an event starts the
/// count again.
pub const RESUBSCRIBE: u32 = 3;
/// How long XenoNet waits before it picks a dropped stream up again. The
/// wait doubles, up to `AGAIN_MAX`, for as long as the streams end sooner
/// than `HELD`, so an agent that closes each one at once isn't hammered.
const AGAIN: Duration = Duration::from_millis(500);
const AGAIN_MAX: Duration = Duration::from_secs(30);
const HELD: Duration = Duration::from_secs(10);

/// An outbound actor, ready to call: what was pinned at registration, the
/// bearer from its secret card (or none, when its card asks for none),
/// and, for the tests, the only certificates to trust.
pub struct Agent {
    pinned: Pinned,
    bearer: Option<Bearer>,
    roots: Option<Vec<reqwest::Certificate>>,
}

/// The pinned interface, checked just now, and how to call it.
struct Line {
    client: reqwest::Client,
    url: Url,
    tenant: Option<String>,
}

/// How a delegation ended: the task's id and context, when it had one,
/// and whether it stopped (done, ended or waiting on someone) or its
/// stream was lost, with why when XenoNet knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delegated {
    pub task: Option<String>,
    pub context: Option<String>,
    pub stopped: bool,
    pub why: Option<String>,
}

/// What's been heard of one task, over all its streams.
#[derive(Default)]
struct Heard {
    said: Delegated,
    artifacts: Artifacts,
    events: usize,
}

impl Heard {
    /// Takes in one event and sends its update; whether the task stops.
    async fn take(&mut self, event: StreamResponse, bearer: Option<&Bearer>, tx: &Sender<Update>) -> bool {
        let update = outcome::of(event, &mut self.artifacts, bearer);
        self.pass(update, tx).await
    }

    /// Sends `update`; whether the task stops.
    async fn pass(&mut self, update: Update, tx: &Sender<Update>) -> bool {
        // The agent's word over what it was given: it may go on in another
        // task or context than the one it was asked to.
        if let Some(t) = update.task() {
            self.said.task = Some(t.to_string());
        }
        if let Some(c) = update.context() {
            self.said.context = Some(c.to_string());
        }
        self.events += 1;
        self.said.why = None;
        self.said.stopped = update.stops();
        let _ = tx.send(update).await;
        self.said.stopped
    }
}

/// The events of one stream, as they're cut from its bytes.
#[derive(Default)]
pub(crate) struct Sse {
    buf: Vec<u8>,
}

impl Sse {
    /// Takes `bytes`; gives each whole event's data.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Result<Vec<String>, A2aError> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            let ends = [&b"\n\n"[..], b"\r\n\r\n"].iter().filter_map(|sep| self.buf.windows(sep.len()).position(|w| w == *sep).map(|i| (i, sep.len()))).min();
            let Some((at, len)) = ends else { break };
            let event: Vec<u8> = self.buf.drain(..at + len).collect();
            let text = String::from_utf8_lossy(&event[..at]).into_owned();
            let data: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
            if !data.is_empty() {
                out.push(data.join("\n"));
            }
        }
        if self.buf.len() > EVENT_MAX {
            return Err(A2aError::new("protocol", format!("one of the agent's events is over {} KiB", EVENT_MAX >> 10)));
        }
        Ok(out)
    }
}

/// A JSON-RPC answer's result, or the agent's error in its own words, the
/// bearer taken out.
pub(crate) fn result(text: &str, bearer: Option<&Bearer>) -> Result<Value, A2aError> {
    let r: JsonRpcResponse = serde_json::from_str(text).map_err(|e| A2aError::new("protocol", format!("the agent answered something that isn't JSON-RPC: {e}")))?;
    if let Some(e) = r.error {
        let code = if e.code == error_code::TASK_NOT_FOUND { "gone" } else { "remote" };
        return Err(A2aError::new(code, format!("the agent answered error {}: {}", e.code, bearer::redact(bearer, &e.message))));
    }
    r.result.ok_or_else(|| A2aError::new("protocol", "the agent's answer has neither a result nor an error"))
}

fn rpc(method: &str, params: Value) -> JsonRpcRequest {
    JsonRpcRequest::new(JsonRpcId::String(::a2a::new_message_id()), method, Some(params))
}

impl Agent {
    pub fn new(pinned: Pinned, bearer: Option<Bearer>) -> Agent {
        Agent { pinned, bearer, roots: None }
    }

    /// The same, trusting only `roots` (a test's own certificate).
    #[must_use]
    pub fn trusting(mut self, roots: Vec<reqwest::Certificate>) -> Agent {
        self.roots = Some(roots);
        self
    }

    fn private(&self) -> &Private {
        &self.pinned.private
    }

    /// The pinned interface, once the card fetched now still says what was
    /// pinned.
    async fn checked(&self) -> Result<Line, A2aError> {
        let card = card::fetch(&self.pinned.card_url, self.private(), self.roots.as_deref()).await?;
        self.pinned.check(&card)?;
        let url = guard::https(&self.pinned.interface_url)?;
        guard::check(&url, self.private())?;
        Ok(Line { client: guard::client(&self.private().for_url(&url), self.roots.as_deref(), false)?, url, tenant: card.interface.tenant })
    }

    async fn post(&self, line: &Line, request: &JsonRpcRequest, stream: bool, timeout: Option<Duration>) -> Result<reqwest::Response, A2aError> {
        let mut b = line
            .client
            .post(line.url.clone())
            .header("content-type", "application/json")
            .header("accept", if stream { "text/event-stream" } else { "application/json" })
            .header(::a2a::SVC_PARAM_VERSION, ::a2a::VERSION)
            .body(serde_json::to_vec(request).unwrap_or_default());
        if let Some(h) = self.bearer.as_ref().and_then(Bearer::header) {
            b = b.header("authorization", h);
        }
        if let Some(t) = timeout {
            b = b.timeout(t);
        }
        let r = b.send().await.map_err(|e| crate::transport(&e))?;
        let status = r.status();
        if status.is_redirection() {
            return Err(A2aError::new("redirect", "the agent's interface redirects, which XenoNet doesn't follow"));
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(A2aError::new("remote", format!("the agent refused its token ({}): put the right one in its secret card in XenoNet's window", status.as_u16())));
        }
        if !status.is_success() {
            // Some agents put a JSON-RPC error's own status on it: its words
            // and its code say more than the status does.
            let read = tokio::time::timeout(CALL, card::body(r, EVENT_MAX, "the agent's answer")).await;
            if let Ok(Ok(text)) = read {
                if let Err(e) = result(&String::from_utf8_lossy(&text), self.bearer.as_ref()) {
                    if e.code != "protocol" {
                        return Err(e);
                    }
                }
            }
            return Err(A2aError::new("remote", format!("the agent answered {}", status.as_u16())));
        }
        Ok(r)
    }

    /// Reads one stream to its end, sending each update; whether the task
    /// stopped. When it `answers` a question, the stream may begin with the
    /// task as it was, still asking: that isn't the task asking again unless
    /// the agent ends the stream there. One that's lost there is picked up
    /// again, which says how the task is by then.
    async fn follow(&self, r: reqwest::Response, answers: bool, heard: &mut Heard, tx: &Sender<Update>) -> Result<bool, A2aError> {
        let is_stream = r.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.to_ascii_lowercase().starts_with("text/event-stream"));
        let bearer = self.bearer.as_ref();
        let read = |data: &str| -> Result<Option<StreamResponse>, A2aError> {
            wire::event(result(data, bearer)?).map_err(|e| A2aError::new("protocol", format!("the agent sent an event A2A doesn't say: {e}")))
        };
        if !is_stream {
            // An agent may answer a streaming call with one JSON answer: its
            // error, or the task or message as it is.
            let text = card::body(r, EVENT_MAX, "the agent's answer").await?;
            return match read(&String::from_utf8_lossy(&text))? {
                Some(event) => Ok(heard.take(event, bearer, tx).await),
                None => Err(A2aError::new("protocol", "the agent answered with neither a task nor a message")),
            };
        }
        let mut sse = Sse::default();
        let mut r = r;
        let mut asked = None;
        // Until it's quiet for too long, drops, or ends.
        let ended = loop {
            let chunk = match tokio::time::timeout(QUIET, r.chunk()).await {
                Ok(Ok(Some(chunk))) => chunk,
                Ok(Ok(None)) => break true,
                _ => break false,
            };
            for data in sse.feed(&chunk)? {
                let Some(event) = read(&data)? else { continue };
                let asks = matches!(&event, StreamResponse::Task(t) if matches!(t.status.state, TaskState::InputRequired | TaskState::AuthRequired));
                if answers && asks && heard.events == 0 && asked.is_none() {
                    asked = Some(outcome::of(event, &mut heard.artifacts, bearer));
                    // The agent has the answer, whatever comes next.
                    heard.events += 1;
                    continue;
                }
                asked = None;
                if heard.take(event, bearer, tx).await {
                    return Ok(true);
                }
            }
        };
        match asked {
            Some(update) if ended => Ok(heard.pass(update, tx).await),
            _ => Ok(false),
        }
    }

    /// Hands `text` to the agent, in `context` when it goes on from an
    /// earlier task, as more for `task` when that one waits for it
    /// (input-required), and sends each update to `tx` as it comes. A full
    /// `tx` holds the stream back, since each update of a result carries
    /// all of it so far. The text is the delegating agent's own: XenoNet
    /// adds none of its authority, only the remote's bearer.
    pub async fn delegate(&self, text: &str, context: Option<&str>, task: Option<&str>, tx: &Sender<Update>) -> Result<Delegated, A2aError> {
        let line = self.checked().await?;
        let message = Message {
            context_id: context.map(str::to_string),
            task_id: task.map(str::to_string),
            ..Message::new(Role::User, vec![Part::text(text).with_media_type("text/plain")])
        };
        let config = SendMessageConfiguration {
            accepted_output_modes: Some(vec!["text/plain".into()]),
            task_push_notification_config: None,
            history_length: Some(0),
            return_immediately: None,
        };
        let params = serde_json::to_value(SendMessageRequest { message, configuration: Some(config), metadata: None, tenant: line.tenant.clone() }).unwrap_or(Value::Null);
        let mut heard = Heard { said: Delegated { task: task.map(str::to_string), context: context.map(str::to_string), ..Delegated::default() }, ..Heard::default() };
        let r = self.post(&line, &rpc(methods::SEND_STREAMING_MESSAGE, params), true, None).await?;
        match self.follow(r, task.is_some(), &mut heard, tx).await {
            Ok(true) => {}
            // It never took the text.
            Err(e) if heard.events == 0 => return Err(e),
            _ => match self.pick_up(&mut heard, AGAIN, tx).await {
                // It has the text, so this is a stream lost, not a call
                // that never went.
                Err(e) if e.code == "changed" => heard.said.why = Some(e.message),
                r => r?,
            },
        }
        Ok(heard.said)
    }

    /// Goes on with `task`, which an earlier call handed over and no longer
    /// follows, to where it stops: its state now, what its artifacts say,
    /// and each update from here on.
    pub async fn resume(&self, task: &str, tx: &Sender<Update>) -> Result<Delegated, A2aError> {
        let mut heard = Heard { said: Delegated { task: Some(task.to_string()), ..Delegated::default() }, ..Heard::default() };
        self.pick_up(&mut heard, Duration::ZERO, tx).await?;
        Ok(heard.said)
    }

    /// Follows the task `heard` names until it stops, or until the agent
    /// has nothing to say of it `RESUBSCRIBE` times in a row. Err only when
    /// the agent doesn't know the task, or its card isn't the one pinned.
    async fn pick_up(&self, heard: &mut Heard, first: Duration, tx: &Sender<Update>) -> Result<(), A2aError> {
        let (mut silent, mut wait) = (0, first);
        while silent < RESUBSCRIBE {
            let Some(task) = heard.said.task.clone() else { return Ok(()) };
            tokio::time::sleep(wait).await;
            wait = (wait * 2).clamp(AGAIN, AGAIN_MAX);
            let line = match self.checked().await {
                Ok(c) => c,
                Err(e) if e.code == "changed" => return Err(e),
                Err(e) => {
                    heard.said.why = Some(e.message);
                    silent += 1;
                    continue;
                }
            };
            let (before, began) = (heard.events, Instant::now());
            let ended = match self.subscribe(&line, &task).await {
                Ok(r) => self.follow(r, false, heard, tx).await,
                Err(e) => Err(e),
            };
            match ended {
                Ok(true) => return Ok(()),
                Ok(false) if heard.events > before => {
                    silent = 0;
                    if began.elapsed() >= HELD {
                        wait = AGAIN;
                    }
                    continue;
                }
                // It isn't there to ask.
                Err(e) if e.code == "transport" => heard.said.why = Some(e.message),
                _ => match self.read(&line, &task).await {
                    Ok(t) => {
                        if heard.take(StreamResponse::Task(t), self.bearer.as_ref(), tx).await {
                            return Ok(());
                        }
                    }
                    Err(e) if e.code == "gone" => return Err(e),
                    Err(e) => heard.said.why = Some(e.message),
                },
            }
            silent += 1;
        }
        Ok(())
    }

    /// The stream of `task`'s events from now on.
    async fn subscribe(&self, line: &Line, task: &str) -> Result<reqwest::Response, A2aError> {
        let params = serde_json::to_value(SubscribeToTaskRequest { id: task.to_string(), tenant: line.tenant.clone() }).unwrap_or(Value::Null);
        let request = rpc(methods::SUBSCRIBE_TO_TASK, params);
        let answer = tokio::time::timeout(QUIET, self.post(line, &request, true, None));
        answer.await.unwrap_or_else(|_| Err(A2aError::new("transport", "the agent didn't answer in time")))
    }

    /// `task` as the agent has it now.
    async fn read(&self, line: &Line, task: &str) -> Result<Task, A2aError> {
        let params = serde_json::to_value(GetTaskRequest { id: task.to_string(), history_length: Some(0), tenant: line.tenant.clone() }).unwrap_or(Value::Null);
        self.task(line, methods::GET_TASK, params).await
    }

    /// A plain call whose answer is a task.
    async fn task(&self, line: &Line, method: &str, params: Value) -> Result<Task, A2aError> {
        let r = self.post(line, &rpc(method, params), false, Some(CALL)).await?;
        let text = card::body(r, EVENT_MAX, "the agent's answer").await?;
        wire::task(result(&String::from_utf8_lossy(&text), self.bearer.as_ref())?)
            .map_err(|e| A2aError::new("protocol", format!("the agent answered {method} with something that isn't a task: {e}")))
    }

    /// Cancels `task` there: the task as the agent answers it.
    pub async fn cancel(&self, task: &str) -> Result<Update, A2aError> {
        let line = self.checked().await?;
        let params = serde_json::to_value(CancelTaskRequest { id: task.to_string(), metadata: None, tenant: line.tenant.clone() }).unwrap_or(Value::Null);
        let t = self.task(&line, methods::CANCEL_TASK, params).await?;
        Ok(outcome::of(StreamResponse::Task(t), &mut Artifacts::default(), self.bearer.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_cut_whole() {
        let mut s = Sse::default();
        assert_eq!(s.feed(b"data: {\"a\":").unwrap(), Vec::<String>::new());
        assert_eq!(s.feed(b"1}\n\n: keep-alive\n\ndata: x\r\n\r\n").unwrap(), vec!["{\"a\":1}".to_string(), "x".to_string()]);
        assert_eq!(s.feed(b"event: m\ndata: one\ndata: two\n\n").unwrap(), vec!["one\ntwo".to_string()]);
        let mut big = Sse::default();
        assert!(big.feed(&vec![b'a'; EVENT_MAX + 1]).is_err());
    }

    #[test]
    fn a_task_the_agent_doesnt_know_is_gone() {
        let e = |code: i32| result(&format!(r#"{{"jsonrpc":"2.0","id":"1","error":{{"code":{code},"message":"no"}}}}"#), None).unwrap_err().code;
        assert_eq!((e(-32001), e(-32004)), ("gone", "remote"));
    }

    #[test]
    fn a_remote_error_keeps_its_words_without_the_token() {
        let b = Bearer::new("tok-0123456789abcdef".into()).unwrap();
        let e = result(r#"{"jsonrpc":"2.0","id":"1","error":{"code":-32602,"message":"no task for tok-0123456789abcdef"}}"#, Some(&b)).unwrap_err();
        assert_eq!(e.code, "remote");
        assert!(!e.message.contains("tok-0123"), "{}", e.message);
    }
}
