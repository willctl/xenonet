// Outbound A2A actors, through the service's side (a2a/outbound.rs),
// against the fake A2A agent xenonet-a2a's tests run (its tests/fake):
// the person registers one with presence over exactly what they approved,
// sessions hand it work as xenonet-authz decides, and what comes back is
// the task as it stands, framed as information, with the bearer nowhere.

#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

#[path = "../../../adapters/a2a/tests/fake/mod.rs"]
#[expect(dead_code, reason = "the client's own helpers there are for its tests")]
mod fake;

use async_trait::async_trait;
use fake::{artifact, fake, roots, task, Fake, TOKEN};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Barrier;
use xenonet_authz::Attestation;
use xenonet_service::a2a::outbound::{Caller, Keep, Outbound, OutboundParts, Register};
use xenonet_service::a2a::store::{A2aStore, DelegationRow};
use xenonet_store::Db;

const NOW: f64 = 1_800_000_000_000.0;

/// The bearers, and what each read of one waits at, if anything.
#[derive(Default)]
struct Memory {
    kept: Mutex<HashMap<String, String>>,
    gate: Mutex<Option<Arc<Barrier>>>,
    /// Says it deletes, and doesn't, as a locked keyring may.
    stuck: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl Keep for Memory {
    async fn get(&self, target: &str) -> Result<Option<String>, String> {
        let gate = self.gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.wait().await;
        }
        Ok(self.kept.lock().unwrap().get(target).cloned())
    }
    async fn set(&self, target: &str, secret: &str) -> Result<(), String> {
        self.kept.lock().unwrap().insert(target.into(), secret.into());
        Ok(())
    }
    async fn remove(&self, target: &str) -> Result<(), String> {
        if !self.stuck.load(std::sync::atomic::Ordering::Relaxed) {
            self.kept.lock().unwrap().remove(target);
        }
        Ok(())
    }
}

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

fn outbound() -> (Arc<Outbound>, Asked, Arc<Memory>) {
    outbound_on(None)
}

fn outbound_on(db: Option<Arc<Db>>) -> (Arc<Outbound>, Asked, Arc<Memory>) {
    outbound_at(db, Arc::new(|| NOW))
}

fn outbound_at(db: Option<Arc<Db>>, now: Arc<dyn Fn() -> f64 + Send + Sync>) -> (Arc<Outbound>, Asked, Arc<Memory>) {
    let asked: Asked = Arc::default();
    let a = asked.clone();
    let keep = Arc::new(Memory::default());
    let o = Outbound::new(OutboundParts {
        db,
        keep: keep.clone(),
        present: Arc::new(move |slug: &str, scopes: &Value, _reason: &str| {
            a.lock().unwrap().push((slug.to_string(), scopes.clone()));
            Ok(())
        }),
        now,
        // Well past what any of these takes: an answer comes as soon as
        // its task stops.
        block: Duration::from_secs(30),
        roots: Some(roots()),
    })
    .unwrap();
    (o, asked, keep)
}

fn session(id: &str, project: Option<&str>) -> Caller {
    Caller { agent: id.into(), attestation: Attestation::ProcessChecked, project: project.map(str::to_string) }
}

async fn register(o: &Outbound, f: &Fake, approve_host: Option<String>) -> Result<Value, String> {
    register_for(o, f, approve_host, 30.0).await
}

async fn register_for(o: &Outbound, f: &Fake, approve_host: Option<String>, days: f64) -> Result<Value, String> {
    let private = format!("localhost:{}", f.port);
    let shown = o.preview(&f.url("/"), Some(&private)).await.map_err(|e| e.message)?;
    o.register(Register {
        slug: "scout".into(),
        card: f.url("/"),
        hash: shown["hash"].as_str().unwrap().into(),
        approve_host,
        private_host: Some(private),
        agents: json!(["claude:fix"]),
        projects: json!(["atlas"]),
        days,
        token: Some(TOKEN.into()),
    })
    .await
}

#[tokio::test]
async fn the_person_registers_one_with_presence_over_what_they_saw() {
    let f = fake();
    let (o, asked, keep) = outbound();
    let shown = o.preview(&f.url("/"), Some(&format!("localhost:{}", f.port))).await.unwrap();
    assert_eq!((shown["name"].as_str(), shown["sameHost"].as_bool()), (Some("Scout"), Some(true)));
    let status = register(&o, &f, None).await.unwrap();
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "one presence");
    assert_eq!(asked[0].0, "scout");
    assert_eq!(asked[0].1["card"], shown["hash"], "the presence covers the pin the window showed");
    assert_eq!(asked[0].1["agents"], json!(["claude:fix"]));
    assert_eq!(status["outbound"][0]["id"], "actor:scout");
    assert!(!status.to_string().contains(TOKEN), "the page never gets the bearer");
    let kept: Vec<(String, String)> = keep.kept.lock().unwrap().clone().into_iter().collect();
    assert!(matches!(&kept[..], [(at, token)] if at.starts_with("XenoNet/A2A agent/scout/") && token == TOKEN), "it's in the credential store");
    // A card that changed since the window showed it isn't registered.
    f.seen.lock().unwrap().version = "2.0.0".into();
    let e = o
        .register(Register {
            slug: "scout".into(),
            card: f.url("/"),
            hash: shown["hash"].as_str().unwrap().into(),
            private_host: Some(format!("localhost:{}", f.port)),
            agents: json!("all"),
            days: 1.0,
            ..Register::default()
        })
        .await
        .unwrap_err();
    assert!(e.contains("changed"), "{e}");
}

#[tokio::test]
async fn an_interface_on_another_host_is_registered_only_when_approved() {
    let f = fake();
    f.seen.lock().unwrap().interface = Some(format!("127.0.0.1:{}", f.port));
    let (o, asked, _) = outbound();
    let e = register(&o, &f, None).await.unwrap_err();
    assert!(e.contains("another host"), "{e}");
    assert!(asked.lock().unwrap().is_empty(), "nothing was asked of the person");
    register(&o, &f, Some(format!("127.0.0.1:{}", f.port))).await.unwrap();
    assert_eq!(asked.lock().unwrap()[0].1["host"], format!("127.0.0.1:{}", f.port));
}

#[tokio::test]
async fn sessions_in_the_scope_hand_it_work() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let a = o.delegate(&session("claude:fix", None), "actor:scout", Some("hello"), None).await.unwrap();
    assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("done"), Some("the answer")), "{a}");
    assert!(a["note"].as_str().unwrap().contains("approves nothing"));
    let a = o.delegate(&session("codex:other", Some("atlas")), "scout", Some("hello"), None).await.unwrap();
    assert_eq!(a["state"], "done", "by its project");
    assert_eq!(f.seen.lock().unwrap().auth, vec![format!("Bearer {TOKEN}"); 2], "the remote's bearer, and nothing of XenoNet's");
}

#[tokio::test]
async fn sessions_outside_it_are_refused() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let e = o.delegate(&session("codex:other", Some("billing")), "actor:scout", Some("hello"), None).await.unwrap_err();
    assert!(e.contains("didn't let codex:other"), "{e}");
    let unchecked = Caller { attestation: Attestation::Unchecked, ..session("claude:fix", None) };
    let e = o.delegate(&unchecked, "actor:scout", Some("hello"), None).await.unwrap_err();
    assert!(e.contains("unchecked"), "{e}");
    let e = o.delegate(&session("claude:fix", None), "actor:nobody", Some("hello"), None).await.unwrap_err();
    assert!(e.contains("no outbound actor"), "{e}");
    assert!(f.seen.lock().unwrap().methods.is_empty(), "nothing went out");
}

#[tokio::test]
async fn a_question_goes_back_and_its_answer_goes_on_in_the_task() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("more"), None).await.unwrap();
    assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("asks-you"), Some("Which branch?")));
    let id = a["delegation"].as_str().unwrap().to_string();
    let b = o.delegate(&me, "actor:scout", Some("main"), Some(&id)).await.unwrap();
    assert_eq!((b["state"].as_str(), b["text"].as_str(), b["delegation"].as_str()), (Some("done"), Some("went on with main"), Some(id.as_str())));
    // Another session can't read or answer it.
    let e = o.delegate(&session("codex:other", Some("atlas")), "actor:scout", None, Some(&id)).await.unwrap_err();
    assert!(e.contains("isn't a delegation of yours"), "{e}");
}

#[tokio::test]
async fn a_question_gets_one_answer_when_two_come_at_once() {
    let f = fake();
    let (o, _, keep) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("more"), None).await.unwrap();
    assert_eq!(a["state"], "asks-you");
    let id = a["delegation"].as_str().unwrap();
    // Both have seen the question before either has the bearer.
    *keep.gate.lock().unwrap() = Some(Arc::new(Barrier::new(2)));
    let before = f.seen.lock().unwrap().methods.len();
    let (x, y) = tokio::join!(o.delegate(&me, "actor:scout", Some("main"), Some(id)), o.delegate(&me, "actor:scout", Some("main"), Some(id)));
    let (went, not) = if x.is_ok() { (x, y) } else { (y, x) };
    let went = went.unwrap();
    assert_eq!((went["state"].as_str(), went["text"].as_str()), (Some("done"), Some("went on with main")));
    let e = not.unwrap_err();
    assert!(e.contains("wasn't handed over"), "{e}");
    assert_eq!(f.seen.lock().unwrap().methods.len(), before + 1, "the agent got one answer");
}

#[tokio::test]
async fn a_finished_tasks_context_goes_on_in_the_next_one() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    // Tasks that stop with the first thing the agent says of them.
    for words in ["plain", "message"] {
        let a = o.delegate(&me, "actor:scout", Some(words), None).await.unwrap();
        assert_eq!((a["state"].as_str(), a["context"].as_str()), (Some("done"), Some("ctx-1")), "{words}: {a}");
        o.delegate(&me, "actor:scout", Some("hello"), a["delegation"].as_str()).await.unwrap();
        let sent: Value = serde_json::from_str(f.seen.lock().unwrap().bodies.last().unwrap()).unwrap();
        assert_eq!(sent["params"]["message"]["contextId"], "ctx-1", "{words}");
    }
}

#[tokio::test]
async fn the_bearer_is_never_in_what_a_session_gets() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("fail"), None).await.unwrap();
    assert_eq!(a["state"], "failed");
    assert!(!a.to_string().contains(TOKEN) && a["text"].as_str().unwrap().contains("[token]"), "{a}");
    let a = o.delegate(&me, "actor:scout", Some("echo"), None).await.unwrap();
    assert_eq!(a["state"], "failed");
    assert!(!a.to_string().contains(TOKEN), "{a}");
    let a = o.delegate(&me, "actor:scout", Some("sign in"), None).await.unwrap();
    assert_eq!(a["state"], "asks-person");
    assert!(a["next"].as_str().unwrap().contains("sends no credential"));
    assert!(!o.status().to_string().contains(TOKEN));
}

#[tokio::test]
async fn a_lost_delegation_is_picked_up_by_reading_on() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    {
        let mut seen = f.seen.lock().unwrap();
        seen.subscribe.extend([None, None, None]);
        seen.task = Some(task("TASK_STATE_WORKING", None));
    }
    let a = o.delegate(&me, "actor:scout", Some("drop"), None).await.unwrap();
    assert_eq!(a["state"], "lost", "{a}");
    let id = a["delegation"].as_str().unwrap();
    assert!(a["next"].as_str().unwrap().contains(&format!("delegation {id}")), "in the delegate tool's own words: {a}");
    let a = o.delegate(&me, "actor:scout", None, Some(id)).await.unwrap();
    assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("done"), Some("picked up")));
}

#[tokio::test]
async fn a_delegation_goes_on_after_xenonet_restarts() {
    let f = fake();
    let db = Arc::new(Db::memory().unwrap());
    // The rows an earlier service left: one whose task the agent named,
    // one it hadn't yet.
    let store = A2aStore::new(db.clone());
    let left = |id: &str, task: Option<&str>| DelegationRow {
        id: id.into(),
        slug: "scout".into(),
        agent: "claude:fix".into(),
        task: task.map(str::to_string),
        context: None,
        state: "working".into(),
        text: Some("reading".into()),
        created_at: NOW,
        updated_at: NOW,
    };
    store.insert_delegation(&left("dlg_named", Some("task-1"))).unwrap();
    store.insert_delegation(&left("dlg_unnamed", None)).unwrap();
    let (o, _, _) = outbound_on(Some(db));
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let mut done = task("TASK_STATE_COMPLETED", None);
    done["task"]["artifacts"] = json!([{ "artifactId": "a1", "parts": [{ "text": "the report" }] }]);
    f.seen.lock().unwrap().subscribe.push_back(Some(vec![task("TASK_STATE_WORKING", None), artifact("a1", "the", false), done]));
    let (a, b) = tokio::join!(o.delegate(&me, "actor:scout", None, Some("dlg_named")), o.delegate(&me, "actor:scout", None, Some("dlg_named")));
    for a in [a.unwrap(), b.unwrap()] {
        assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("done"), Some("the report")), "{a}");
    }
    assert_eq!(f.seen.lock().unwrap().methods, vec!["SubscribeToTask"], "one follower for both");
    let a = o.delegate(&me, "actor:scout", None, Some("dlg_unnamed")).await.unwrap();
    assert_eq!(a["state"], "failed");
    assert!(a["text"].as_str().unwrap().contains("can't tell whether"), "{a}");
    assert_eq!(f.seen.lock().unwrap().methods.len(), 1, "there's nothing to ask the agent for");
}

#[tokio::test]
async fn a_task_the_person_signed_in_for_is_heard_of() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("sign in"), None).await.unwrap();
    assert_eq!(a["state"], "asks-person");
    let id = a["delegation"].as_str().unwrap();
    // Not yet: the question again.
    f.seen.lock().unwrap().subscribe.push_back(Some(vec![task("TASK_STATE_AUTH_REQUIRED", Some("Still waiting"))]));
    let a = o.delegate(&me, "actor:scout", None, Some(id)).await.unwrap();
    assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("asks-person"), Some("Still waiting")));
    let a = o.delegate(&me, "actor:scout", None, Some(id)).await.unwrap();
    assert_eq!((a["state"].as_str(), a["text"].as_str()), (Some("done"), Some("picked up")));
    // A finished one is read here, without asking the agent.
    let asked = f.seen.lock().unwrap().methods.len();
    assert_eq!(o.delegate(&me, "actor:scout", None, Some(id)).await.unwrap()["state"], "done");
    assert_eq!(f.seen.lock().unwrap().methods.len(), asked);
}

/// An agent whose task goes on, each of its streams ending with it
/// working.
fn never_done(f: &Fake) {
    f.seen.lock().unwrap().subscribe.extend((0..50).map(|_| Some(vec![task("TASK_STATE_WORKING", None)])));
}

fn resubscribed(f: &Fake) -> usize {
    f.seen.lock().unwrap().methods.iter().filter(|m| *m == "SubscribeToTask").count()
}

#[tokio::test]
async fn removing_one_ends_the_following_of_its_tasks() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    never_done(&f);
    let handed = tokio::spawn({
        let o = o.clone();
        async move { o.delegate(&session("claude:fix", None), "actor:scout", Some("drop"), None).await }
    });
    while resubscribed(&f) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(o.remove("actor:scout").await.unwrap());
    let e = tokio::time::timeout(Duration::from_secs(5), handed).await.unwrap().unwrap().unwrap_err();
    assert!(e.contains("gone"), "{e}");
    // The next would have been a second after the first.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(resubscribed(&f), 1, "nothing more goes out with its bearer");
}

#[tokio::test]
async fn a_registration_that_runs_out_ends_the_following_of_its_tasks() {
    let f = fake();
    let began = std::time::Instant::now();
    let (o, _, _) = outbound_at(None, Arc::new(move || NOW + began.elapsed().as_secs_f64() * 1000.0));
    register_for(&o, &f, None, 3.0 / 86400.0).await.unwrap();
    never_done(&f);
    let a = o.delegate(&session("claude:fix", None), "actor:scout", Some("drop"), None).await.unwrap();
    assert_eq!(a["state"], "lost", "{a}");
    assert!(a["text"].as_str().unwrap().contains("ran out"), "{a}");
}

#[tokio::test]
async fn removing_one_takes_its_bearer() {
    let f = fake();
    let (o, _, keep) = outbound();
    register(&o, &f, None).await.unwrap();
    assert!(o.remove("actor:scout").await.unwrap());
    assert!(keep.kept.lock().unwrap().is_empty());
    assert!(o.delegate(&session("claude:fix", None), "actor:scout", Some("hello"), None).await.is_err());
}

#[tokio::test]
async fn registered_again_with_no_token_it_keeps_the_one_it_has_only_at_the_same_address() {
    let f = fake();
    let (o, _, keep) = outbound();
    register(&o, &f, None).await.unwrap();
    let again = |hash: &Value, approve_host: Option<String>| Register {
        slug: "scout".into(),
        card: f.url("/"),
        hash: hash.as_str().unwrap().into(),
        approve_host,
        private_host: Some(format!("localhost:{}", f.port)),
        agents: json!("all"),
        days: 30.0,
        ..Register::default()
    };
    let private = format!("localhost:{}", f.port);
    f.seen.lock().unwrap().version = "2.0.0".into();
    let shown = o.preview(&f.url("/"), Some(&private)).await.unwrap();
    o.register(again(&shown["hash"], None)).await.unwrap();
    assert_eq!(keep.kept.lock().unwrap().len(), 1, "the same agent, its card looked at again");
    let elsewhere = format!("127.0.0.1:{}", f.port);
    f.seen.lock().unwrap().interface = Some(elsewhere.clone());
    let shown = o.preview(&f.url("/"), Some(&private)).await.unwrap();
    o.register(again(&shown["hash"], Some(elsewhere))).await.unwrap();
    assert!(keep.kept.lock().unwrap().is_empty(), "another address never gets the bearer given for the first");
}

#[tokio::test]
async fn a_bearer_the_store_didnt_forget_goes_to_no_other_address() {
    let f = fake();
    let (o, _, keep) = outbound();
    let elsewhere = format!("127.0.0.1:{}", f.port);
    f.seen.lock().unwrap().interface = Some(elsewhere.clone());
    register(&o, &f, Some(elsewhere)).await.unwrap();
    keep.stuck.store(true, std::sync::atomic::Ordering::Relaxed);
    f.seen.lock().unwrap().interface = None;
    let private = Some(format!("localhost:{}", f.port));
    let shown = o.preview(&f.url("/"), private.as_deref()).await.unwrap();
    let again = Register {
        slug: "scout".into(),
        card: f.url("/"),
        hash: shown["hash"].as_str().unwrap().into(),
        private_host: private,
        agents: json!("all"),
        days: 30.0,
        ..Register::default()
    };
    o.register(again).await.unwrap();
    assert_eq!(keep.kept.lock().unwrap().len(), 1, "the store has it still");
    o.delegate(&session("claude:fix", None), "actor:scout", Some("hello"), None).await.unwrap();
    assert_eq!(f.seen.lock().unwrap().auth, [""], "it's called, with no bearer");
}

#[tokio::test]
async fn the_window_reads_what_an_agent_asks_of_the_person_and_hears_when_that_changes() {
    let f = fake();
    // Each look at the clock is a moment later, so the latest is the latest.
    let ticks = std::sync::atomic::AtomicU32::new(0);
    let (o, _, _) = outbound_at(None, Arc::new(move || NOW + f64::from(ticks.fetch_add(1, std::sync::atomic::Ordering::Relaxed))));
    register(&o, &f, None).await.unwrap();
    let (told, mut heard) = tokio::sync::mpsc::unbounded_channel();
    o.watch(move || told.send(()).is_ok());
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("sign in"), None).await.unwrap();
    assert_eq!(a["state"], "asks-person");
    tokio::time::timeout(Duration::from_secs(5), heard.recv()).await.unwrap().unwrap();
    let d = o.status()["outbound"][0]["delegations"][0].clone();
    assert_eq!((d["id"].as_str(), d["question"].as_str()), (a["delegation"].as_str(), Some("Sign in at https://agents.example.com/login")));
    // Eleven later ones don't push it off the list, and only it comes with
    // the agent's words.
    for _ in 0..11 {
        o.delegate(&me, "actor:scout", Some("hello"), None).await.unwrap();
    }
    let list = o.status()["outbound"][0]["delegations"].as_array().unwrap().clone();
    assert_eq!(list.iter().filter(|d| d["state"] == "done" && d.get("question").is_none()).count(), 10);
    assert!(list.iter().any(|x| x["id"] == d["id"] && x["question"] == d["question"]), "{list:?}");
}

#[tokio::test]
async fn a_question_that_hides_where_it_sends_the_person_shows_it() {
    let f = fake();
    let (o, _, _) = outbound();
    register(&o, &f, None).await.unwrap();
    let me = session("claude:fix", None);
    let a = o.delegate(&me, "actor:scout", Some("sign in"), None).await.unwrap();
    let words = format!("At https://a.example/\u{202e}moc.elppa\u{200b}\u{7}\nthen here {}", "x".repeat(2000));
    f.seen.lock().unwrap().subscribe.push_back(Some(vec![task("TASK_STATE_AUTH_REQUIRED", Some(&words))]));
    o.delegate(&me, "actor:scout", None, a["delegation"].as_str()).await.unwrap();
    let status = o.status();
    let q = status["outbound"][0]["delegations"][0]["question"].as_str().unwrap();
    assert!(q.starts_with("At https://a.example/moc.elppa\nthen here xxx") && q.ends_with('…'), "{q}");
    assert_eq!(q.chars().count(), 1201);
}

#[tokio::test]
async fn a_made_up_agent_waits_for_a_sign_in_until_its_cleared() {
    let (o, _, _) = outbound();
    assert!(o.simulate("a2a-nothing", "claude:fix").is_none());
    o.simulate("a2a-agent", "claude:fix").unwrap();
    assert!(!o.status().to_string().contains("asks-person"));
    let made = o.simulate("a2a-sign-in", "claude:fix").unwrap();
    let status = o.status();
    assert_eq!(status["outbound"].as_array().unwrap().len(), 1, "one Scout, however often it's made up");
    let first = &status["outbound"][0]["delegations"][0];
    assert_eq!((first["id"].as_str(), first["state"].as_str()), (made["delegation"].as_str(), Some("asks-person")));
    o.simulate("clear", "").unwrap();
    assert_eq!(o.status(), json!({ "outbound": [] }));
}
