//! XenoNet's A2A side behind its real front door, on 127.0.0.1, for the
//! interop run (integrations/a2a/interop/run.mjs). The sessions behind it
//! are made up: `claude:x` answers at once, `claude:slow` after two seconds
//! and `claude:never` not at all. It prints its address and a gateway token
//! as one JSON line, and goes when its stdin closes.

#![expect(clippy::print_stdout, reason = "its output is what the interop run reads")]

use async_trait::async_trait;
use serde_json::{json, Value};
use std::io::Read as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use xenonet_api::cores::{self, R};
use xenonet_service::a2a::{A2a, A2aCores, A2aParts, Limits};
use xenonet_service::gateway::actor_gateway::{ActorGateway, GatewayCores, GatewayHooks};

fn token() -> String {
    format!("xenonet_gateway_{}", "c".repeat(64))
}

#[derive(Default)]
struct Inbox {
    messages: Mutex<Vec<Value>>,
    arrived: Notify,
}

#[derive(Default)]
struct Stand {
    inbox: Arc<Inbox>,
    sent: Mutex<i64>,
}

#[async_trait]
impl cores::Engine for Stand {
    async fn send(&self, _me: &str, msg: Value, _extra: Option<Value>) -> R<Value> {
        let to = msg["to"].as_str().unwrap_or("").to_string();
        let after = match to.as_str() {
            "claude:x" => Some(Duration::from_millis(50)),
            "claude:slow" => Some(Duration::from_secs(2)),
            "claude:never" => None,
            _ => return Err(cores::CoreError::new(format!("no session or actor you can reach is {to}"))),
        };
        let id = {
            let mut n = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
            *n += 2;
            *n
        };
        if let Some(after) = after {
            let (inbox, from) = (self.inbox.clone(), to.clone());
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                inbox.messages.lock().unwrap_or_else(PoisonError::into_inner).push(json!({
                    "id": id + 1, "from": { "id": from, "title": "Docs" }, "to": "actor:wren", "text": "The docs build is green.",
                    "at": 1.0, "replyTo": id, "envelope": { "mid": format!("msg_reply-{id}") }
                }));
                inbox.arrived.notify_waiters();
            });
        }
        Ok(json!({ "id": id, "to": [{ "id": to, "title": "Docs" }] }))
    }

    async fn inbox(&self, _me: &str, wait: Duration) -> R<Value> {
        let take = || std::mem::take(&mut *self.inbox.messages.lock().unwrap_or_else(PoisonError::into_inner));
        let now = take();
        if !now.is_empty() || wait.is_zero() {
            return Ok(Value::Array(now));
        }
        let _ = tokio::time::timeout(wait.min(Duration::from_millis(200)), self.inbox.arrived.notified()).await;
        Ok(Value::Array(take()))
    }
}

impl cores::Registration for Stand {
    fn authenticate_gateway(&self, t: &str) -> Value {
        if t == token() {
            json!({ "ok": true, "id": "actor:wren", "slug": "wren", "state": "allowed", "allows": ["message", "handoff"] })
        } else {
            json!({ "ok": false, "status": 401, "code": "bad-token", "error": "XenoNet doesn't know that token" })
        }
    }
}

impl cores::Actors for Stand {
    fn info(&self, _id: &str) -> Option<Value> {
        Some(json!({ "name": "Wren" }))
    }
}

impl cores::Reports for Stand {}

#[tokio::main]
async fn main() -> Result<(), String> {
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let stand = Arc::new(Stand::default());
    let cores = GatewayCores { engine: stand.clone(), registration: stand.clone(), actors: stand.clone(), reports: stand.clone(), runs: None };
    let gateway = ActorGateway::new(cores, GatewayHooks::default(), port, None, "interop");
    let a2a = A2a::new(A2aParts {
        cores: A2aCores { engine: stand.clone(), actors: stand },
        db: None,
        version: "0.0.0-interop".into(),
        home: "/home/nova".into(),
        name: Arc::new(|| Some("interop".into())),
        now: Arc::new(|| std::time::UNIX_EPOCH.elapsed().map_or(0.0, |d| d.as_millis() as f64)),
        limits: Limits { block: Duration::from_secs(5), ..Limits::default() },
    })?;
    a2a.set_enabled(true)?;
    gateway.set_a2a(a2a);
    gateway.start().await.map_err(|e| format!("{e:?}"))?;
    println!("{}", json!({ "url": format!("http://127.0.0.1:{port}"), "token": token() }));
    let _ = tokio::task::spawn_blocking(|| std::io::stdin().read_to_end(&mut Vec::new())).await;
    gateway.stop();
    Ok(())
}
