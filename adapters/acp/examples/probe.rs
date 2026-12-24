//! A probe of a real agent's ACP mode, through this crate as XenoNet runs
//! it (revision 25 of phase 6: a fake agent built from the same SDK can't
//! catch a protocol mismatch). It starts the agent with no window and a
//! clean environment (PATH, HOME, USER, LANG, TMPDIR and SHELL), opens a
//! session in a fresh folder, sends one framed turn asking for a one-word
//! answer, denies any permission it asks for, opens the session again in a
//! new process as a message to a closed one does, asks for a session that
//! doesn't exist, and prints what happened as one JSON object: a row of
//! `integrations/acp/contract/agents.json`.
//!
//!   cargo run -p xenonet-acp --example probe -- <program> [args…]
//!   cargo run -p xenonet-acp --example probe -- grok agent --no-leader stdio
//!
//! It spends one short turn of the agent's plan. A sign-in the agent asks
//! for is reported, never answered.
#![expect(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr, reason = "a developer's probe, run by hand: it prints what it saw")]

use futures::future::BoxFuture;
use futures::FutureExt as _;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_acp::schema::{ContentBlock, SessionId, SessionUpdate};
use xenonet_acp::{AcpError, Answer, Client, Host, Launch, Prompt, Turn};
use xenonet_authz::Information;

/// How long each step has.
const STEP: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Probe {
    said: Mutex<String>,
    updates: Mutex<BTreeSet<String>>,
    asks: Mutex<u32>,
    refused: Mutex<BTreeSet<String>>,
}

impl Host for Probe {
    fn ask(&self, prompt: Prompt) -> BoxFuture<'static, Answer> {
        eprintln!("asked: {} ({:?}), denied", prompt.title.read(), prompt.kind);
        *self.asks.lock().unwrap() += 1;
        async { Answer::Deny }.boxed()
    }

    fn update(&self, _session: &SessionId, update: SessionUpdate) {
        if let SessionUpdate::AgentMessageChunk(c) = &update {
            if let ContentBlock::Text(t) = &c.content {
                self.said.lock().unwrap().push_str(&t.text);
            }
        }
        let kind = serde_json::to_value(&update).ok().and_then(|v| v.get("sessionUpdate").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
        self.updates.lock().unwrap().insert(kind);
    }

    fn refused(&self, method: &'static str) {
        self.refused.lock().unwrap().insert(method.into());
    }
}

/// A failure as a row names it: its kind, and the agent's code. Its words go
/// to standard error, since they can name paths.
fn failed(what: &str, e: &AcpError) -> String {
    eprintln!("{what}: {e}");
    match e {
        AcpError::Start(_) => "didn't start".into(),
        AcpError::Closed(_) => "closed".into(),
        AcpError::SignIn(_) => "asks to sign in".into(),
        AcpError::Agent { code, .. } => format!("error {code}"),
    }
}

async fn step<T>(what: &str, f: impl std::future::Future<Output = Result<T, AcpError>>) -> Result<T, String> {
    match tokio::time::timeout(STEP, f).await {
        Ok(r) => r.map_err(|e| failed(what, &e)),
        Err(_) => Err(format!("no answer in {} s", STEP.as_secs())),
    }
}

/// The probe, into `row`: it stops at the first step that fails.
async fn probe(launch: &Launch, host: &Arc<Probe>, row: &mut Value) -> Result<(), String> {
    let client = Box::pin(step("initialize", Client::start(launch, host.clone()))).await.inspect_err(|e| row["initialize"] = json!(e))?;
    let info = client.info();
    let caps = serde_json::to_value(&info.agent_capabilities).unwrap();
    let mut session_caps: Vec<&String> = caps["sessionCapabilities"].as_object().map(|o| o.keys().filter(|k| *k != "_meta").collect()).unwrap_or_default();
    session_caps.sort();
    row["initialize"] = json!("ok");
    row["agent"] = json!(info.agent_info.as_ref().map(|i| json!({ "name": i.name, "version": i.version })));
    row["loads"] = json!(client.loads());
    row["sessionCapabilities"] = json!(session_caps);
    row["authMethods"] = json!(info.auth_methods.iter().map(|m| m.id().0.to_string()).collect::<Vec<_>>());

    let none = SessionId::new("00000000-0000-4000-8000-000000000000");
    row["loadMissing"] = json!(step("session/load of none", client.load(&none, launch.cwd(), None)).await.map_or_else(|e| e, |_| "opened".into()));

    let session = match step("session/new", client.open(launch.cwd(), None)).await {
        Ok(s) => s,
        Err(e) => {
            row["new"] = json!(e);
            client.close().await;
            return Err(e);
        }
    };
    row["new"] = json!("ok");
    let id = session.id().clone();
    let by = json!({ "kind": "you", "id": "you", "title": "the probe" });
    let text = "Reply with the single word ok, and nothing else. Use no tools.";
    let turn = Turn::started(&by, None, &Information::new(text.to_string()), None);
    let ended = step("session/prompt", session.prompt(turn)).await;
    let ended = ended.map_or_else(
        |e| {
            let _ = session.cancel();
            e
        },
        |stop| serde_json::to_value(stop).unwrap().as_str().unwrap_or_default().to_string(),
    );
    row["turn"] = json!({ "ended": ended, "said": host.said.lock().unwrap().trim(), "asked": *host.asks.lock().unwrap() });
    client.close().await;

    let again = Box::pin(step("initialize again", Client::start(launch, host.clone()))).await?;
    let opened = step("session/load", again.load(&id, launch.cwd(), None)).await;
    row["reopen"] = json!(opened.map_or_else(|e| e, |_| "ok".into()));
    again.close().await;
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((program, rest)) = args.split_first() else {
        eprintln!("usage: probe <program> [args…]");
        std::process::exit(2);
    };
    let keep = ["PATH", "HOME", "USER", "LANG", "TMPDIR", "SHELL"];
    let base: Vec<(String, String)> = std::env::vars().filter(|(k, _)| keep.contains(&k.as_str())).collect();
    let cwd = std::env::temp_dir().join(format!("xenonet-acp-probe-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    let launch = Launch::new(program, rest.to_vec(), &cwd, base, &[]);
    let host = Arc::new(Probe::default());
    let mut row = json!({ "args": rest });
    let ran = Box::pin(probe(&launch, &host, &mut row)).await;
    row["updates"] = json!(*host.updates.lock().unwrap());
    row["refused"] = json!(*host.refused.lock().unwrap());
    println!("{}", serde_json::to_string_pretty(&row).unwrap());
    let _ = std::fs::remove_dir_all(&cwd);
    if ran.is_err() {
        std::process::exit(1);
    }
}
