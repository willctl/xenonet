//! XenoNet's A2A client against an agent on an official SDK, for the interop
//! run (integrations/a2a/interop/run.mjs):
//!
//!   A2A_TOKEN=… a2a_call <card address> <host:port to allow> <ca.pem>
//!
//! It hands the agent each thing the interop agents know how to do and
//! prints what came of it, a JSON line a case.

#![expect(clippy::print_stdout, reason = "its output is what the interop run reads")]

use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use xenonet_a2a::card::{self, Pinned};
use xenonet_a2a::{A2aError, Agent, Bearer, Delegated, Private, Update};

fn said(u: &Update) -> Value {
    match u {
        Update::Working { note, .. } => json!(["working", note.as_ref().map(|n| n.read().clone())]),
        Update::Artifact { text, .. } => json!(["artifact", text.read()]),
        Update::Done { text, .. } => json!(["done", text.read()]),
        Update::AsksAgent { question, .. } => json!(["asks-agent", question.read()]),
        Update::AsksPerson { question, .. } => json!(["asks-person", question.read()]),
        Update::Ended { how, why, .. } => json!([how.as_str(), why.read()]),
    }
}

fn print(case: &str, r: Result<Delegated, A2aError>, updates: &[Value]) {
    let end = match r {
        Ok(d) => json!({ "stopped": d.stopped, "why": d.why }),
        Err(e) => json!({ "error": e.code, "message": e.message }),
    };
    println!("{}", json!({ "case": case, "end": end, "updates": updates }));
}

/// Hands `text` over and prints all that came back.
async fn hand(agent: &Agent, text: &str, context: Option<&str>, task: Option<&str>) -> Option<Delegated> {
    let (tx, mut rx) = mpsc::channel(256);
    let r = agent.delegate(text, context, task, &tx).await;
    drop(tx);
    let mut updates = Vec::new();
    while let Some(u) = rx.recv().await {
        updates.push(said(&u));
    }
    let went = r.clone().ok();
    print(text, r, &updates);
    went
}

/// Hands `text` over and stops following once the agent named its task, as
/// when XenoNet restarts: the task's id.
async fn hand_and_go(agent: &Agent, text: &str) -> Option<String> {
    let (tx, mut rx) = mpsc::channel(256);
    tokio::select! {
        _ = agent.delegate(text, None, None, &tx) => None,
        u = rx.recv() => u.and_then(|u| u.task().map(str::to_string)),
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [address, host, ca] = args.as_slice() else {
        eprintln!("a2a_call <card address> <host:port to allow> <ca.pem>");
        std::process::exit(2);
    };
    let pem = std::fs::read(ca).unwrap_or_default();
    let roots: Vec<reqwest::Certificate> = reqwest::Certificate::from_pem(&pem).into_iter().collect();
    let private = Private { host: Some(host.clone()) };
    let card = match card::fetch(address, &private, Some(&roots)).await {
        Ok(c) => c,
        Err(e) => return print("card", Err(e), &[]),
    };
    println!("{}", json!({ "case": "card", "end": { "name": card.card.name, "skills": card.card.skills.len() }, "updates": [] }));
    let pinned = Pinned::of(&card, private);
    let token = std::env::var("A2A_TOKEN").unwrap_or_default();
    let agent = Agent::new(pinned.clone(), Bearer::new(token)).trusting(roots.clone());
    for text in ["hello", "chunks", "bare", "message", "sign in", "fail", "reject", "later"] {
        hand(&agent, text, None, None).await;
    }
    // A question, then the answer to it in the same task.
    if let Some(d) = hand(&agent, "more", None, None).await {
        hand(&agent, "main", d.context.as_deref(), d.task.as_deref()).await;
    }
    // A task picked up again by its id, while it works and once it ended.
    if let Some(task) = hand_and_go(&agent, "later").await {
        for case in ["resume", "resume once over"] {
            let (tx, mut rx) = mpsc::channel(256);
            let r = agent.resume(&task, &tx).await;
            drop(tx);
            let mut last = Value::Null;
            while let Some(u) = rx.recv().await {
                last = said(&u);
            }
            print(case, r, &[last]);
        }
    }
    let (tx, _rx) = mpsc::channel(1);
    print("no such task", agent.resume("nope", &tx).await, &[]);
    if let Some(task) = hand_and_go(&agent, "slow").await {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let r = agent.cancel(&task).await;
        let updates: Vec<Value> = r.iter().map(said).collect();
        print("cancel", r.map(|u| Delegated { stopped: u.stops(), ..Delegated::default() }), &updates);
    }
    let wrong = Agent::new(pinned, Bearer::new("tok-wrong-000000".into())).trusting(roots);
    hand(&wrong, "hello", None, None).await;
}
