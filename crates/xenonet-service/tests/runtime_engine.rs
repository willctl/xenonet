//! The engine as the binary drives it, on a made-up map: messages and the inbox that waits, the listening Stop hook and
//! its going away, the hooks' briefing and edit warnings, claims, the
//! policy's refusals and a Claude Code channel's poll.

use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use xenonet_api::cores::{Channels, Cores, Engine, State, R};
use xenonet_api::wire::WireEnv;
use xenonet_service::compose::runtime::Runtime;
use xenonet_service::compose::runtime::Setup;

const A: &str = "claude:aaaaaaaa-0001";
const B: &str = "codex:bbbbbbbb-0002";
const C: &str = "claude:cccccccc-0003";
const D: &str = "codex:dddddddd-0004";

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

/// A made-up session: its id, title, folder, last event, edits and status.
type Session = (&'static str, &'static str, &'static str, f64, Vec<(&'static str, f64)>, &'static str);

/// Sessions, their live view and where each lives, as a stand-in for
/// XenoNet's state has them.
struct Fake {
    at: f64,
}

impl Fake {
    fn sessions(&self) -> Vec<Session> {
        let t = self.at;
        vec![
            (A, "Add partial refunds", "/w/atlas", t - 30e3, vec![("/w/atlas/src/refunds.ts", t - 60e3)], "tool"),
            (B, "Rate-limit the API", "/w/atlas", t - 20e3, vec![("/w/atlas/src/routes.ts", t - 120e3)], "tool"),
            (C, "Fix the ledger test", "/w/ledger", t - 10e3, vec![], "tool"),
            (D, "Zoom on images", "/wt/atlas-zoom", t - 40e3, vec![("/wt/atlas-zoom/src/refunds.ts", t - 300e3)], "tool"),
        ]
    }
}

#[async_trait]
impl State for Fake {
    fn graph(&self) -> R<Option<Value>> {
        Ok(Some(json!({})))
    }
    fn graph_version(&self) -> u64 {
        1
    }
    fn nodes(&self) -> R<Vec<Value>> {
        let mut out = vec![
            json!({ "id": "project:atlas", "kind": "project", "name": "atlas", "path": "/w/atlas" }),
            json!({ "id": "project:ledger", "kind": "project", "name": "ledger", "path": "/w/ledger" }),
        ];
        for (id, title, cwd, at, _, _) in self.sessions() {
            out.push(json!({ "id": id, "kind": "session", "title": title, "cwd": cwd, "updatedAt": at }));
        }
        Ok(out)
    }
    fn node(&self, id: &str) -> R<Option<Value>> {
        Ok(self.nodes()?.into_iter().find(|n| n["id"] == id))
    }
    fn home_of(&self, id: &str) -> R<Value> {
        let cwd = self.node(id)?.and_then(|n| n["cwd"].as_str().map(str::to_string));
        Ok(match cwd.as_deref() {
            Some("/w/atlas" | "/wt/atlas-zoom") => json!("project:atlas"),
            Some("/w/ledger") => json!("project:ledger"),
            _ => Value::Null,
        })
    }
    fn live_ids(&self) -> R<Vec<(String, Value)>> {
        Ok(self.sessions().into_iter().map(|(id, _, _, at, _, _)| (id.to_string(), json!(at))).collect())
    }
    fn live_info(&self, id: &str, _now: f64) -> R<Option<Value>> {
        Ok(self.sessions().into_iter().find(|s| s.0 == id).map(|(_, _, _, at, edits, status)| {
            json!({ "lastEventAt": at, "endedAt": null, "status": status, "needsYou": null, "edits": edits.iter().map(|(p, ts)| json!({ "path": p, "ts": ts })).collect::<Vec<_>>() })
        }))
    }
    fn observed_live(&self, _id: &str) -> R<bool> {
        Ok(false)
    }
    fn identities(&self) -> R<Vec<Value>> {
        Ok(Vec::new())
    }
}

/// The area's parts on the made-up map, with its files in a folder of the
/// test's own and actors off.
fn world(name: &str) -> (Arc<Runtime>, std::path::PathBuf) {
    world_of(name, Arc::new(Fake { at: now() }))
}

fn world_of(name: &str, map: Arc<dyn State>) -> (Arc<Runtime>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("xenonet-runtime-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let home = dir.to_string_lossy().into_owned();
    let state = dir.join("state").to_string_lossy().into_owned();
    let setup = Setup {
        demo: false,
        actors: false,
        port: 47998,
        home: home.clone(),
        state_dir: state.clone(),
        projects_dir: dir.join("Projects").to_string_lossy().into_owned(),
        version: "0.0.0".into(),
        root: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the checkout").to_path_buf(),
        runs_bin: None,
        permission_hold_ms: None,
        launcher_exec: None,
        made_up: xenonet_service::compose::runtime::actors::MadeUp::none(),
        db: Some(Arc::new(xenonet_store::Db::open(std::path::Path::new(&state)).expect("the test machine's store"))),
    };
    let mut cores = Cores::pending(false, false);
    cores.state = map;
    let env = WireEnv::new("0.0.0");
    // The real adapters, as the binary installs them at start.
    xenonet_platforms::install();
    let w = xenonet_service::compose::runtime::runtime(&cores, setup, &env).expect("the engine's parts");
    (w, dir)
}

fn engine(w: &Arc<Runtime>) -> xenonet_service::compose::runtime::engine::EngineDriver {
    xenonet_service::compose::runtime::engine::EngineDriver(w.clone())
}

fn ids(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v.as_array().into_iter().flatten().filter_map(|a| a["id"].as_str().map(str::to_string)).collect();
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_to_one_agent_to_the_repo_replies_and_an_inbox_that_waits() {
    let (w, dir) = world("messages");
    let e = engine(&w);
    let to_repo = e.send(A, json!({ "to": "repo", "text": "I'm moving refunds into its own module." }), None).await.unwrap();
    assert_eq!(ids(&to_repo["to"]), vec![B.to_string(), D.to_string()]);
    assert!(to_repo["to"][0]["delivery"].as_str().unwrap().contains("isn't connected"), "{to_repo}");
    let got = e.inbox(B, Duration::ZERO).await.unwrap();
    assert_eq!(got.as_array().unwrap().len(), 1);
    assert_eq!((got[0]["from"]["id"].clone(), got[0]["to"].clone()), (json!(A), json!("repo:atlas")));
    assert_eq!(e.inbox(B, Duration::ZERO).await.unwrap(), json!([]), "read once");
    // A reply goes back to the sender without naming it.
    let reply = e.send(B, json!({ "replyTo": got[0]["id"], "text": "OK, I'll stay out of src/refunds.ts." }), None).await.unwrap();
    assert_eq!(ids(&reply["to"]), vec![A.to_string()]);
    // By words from the title, and an inbox that waits for mail.
    let waiting = {
        let e = engine(&w);
        tokio::spawn(async move { e.inbox(C, Duration::from_secs(5)).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    e.send(A, json!({ "to": "ledger test", "text": "Is the ledger fixture stable now?" }), None).await.unwrap();
    let got = waiting.await.unwrap().unwrap();
    assert_eq!(got[0]["text"], "Is the ledger fixture stable now?");
    assert!(started.elapsed() < Duration::from_secs(3), "the wait ended when the message came");
    assert_eq!(e.inbox(A, Duration::ZERO).await.unwrap().as_array().unwrap().len(), 1, "the reply");
    let none = e.send(A, json!({ "to": "nobody here", "text": "hi" }), None).await.unwrap_err();
    assert!(none.message.contains("no session or actor matches"), "{}", none.message);
    assert!(e.send(A, json!({ "to": B, "text": "" }), None).await.unwrap_err().message.contains("empty"));
    // The same message twice, at once: the policy's refusal, 429.
    e.send(A, json!({ "to": C, "text": "twice" }), None).await.unwrap();
    let again = e.send(A, json!({ "to": C, "text": "twice" }), None).await.unwrap_err();
    assert_eq!((again.status, again.code.as_deref()), (Some(429), Some("duplicate")), "{}", again.message);
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listening_stop_hook_hands_mail_over_and_stops_when_the_hook_goes() {
    let (w, dir) = world("listen");
    let e = engine(&w);
    // The hook goes away: the wait ends at once, with nothing taken.
    let listening = {
        let e = engine(&w);
        tokio::spawn(async move { e.listen(C, Duration::from_secs(30)).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(e.listening().unwrap().iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(), vec![C]);
    let started = Instant::now();
    listening.abort();
    while !e.listening().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(2), "the wait ends with its request");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // A message while it listens: handed over as a block, the session's
    // turn going on.
    let listening = {
        let e = engine(&w);
        tokio::spawn(async move { e.listen(C, Duration::from_secs(10)).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    e.send(A, json!({ "to": C, "text": "the fixture moved" }), None).await.unwrap();
    let out = listening.await.unwrap().unwrap().expect("the message");
    assert_eq!(out["decision"], "block");
    assert!(out["reason"].as_str().unwrap().contains("the fixture moved"));
    assert_eq!(e.inbox(C, Duration::ZERO).await.unwrap(), json!([]), "read");
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hooks_that_come_together_hand_a_message_over_once() {
    let (w, dir) = world("together");
    let e = Arc::new(engine(&w));
    let heard = |out: R<Option<Value>>, text: &str| usize::from(out.unwrap().is_some_and(|v| v.to_string().contains(text)));
    // Tools run in parallel, whose hooks end at the same moment.
    for round in 0..15 {
        let text = format!("round {round} moved");
        e.send(A, json!({ "to": C, "text": text }), None).await.unwrap();
        let hooks: Vec<_> = (0..4)
            .map(|_| {
                let e = e.clone();
                tokio::spawn(async move { e.hook("claude", Some("PostToolUse"), &json!({ "session_id": "cccccccc-0003", "tool_name": "Read" })).await })
            })
            .collect();
        let mut times = 0;
        for h in hooks {
            times += heard(h.await.unwrap(), &text);
        }
        assert_eq!(times, 1, "{text}");
    }
    // A turn's end fires both Stop hooks: the main one and the one that
    // listens.
    e.send(A, json!({ "to": C, "text": "the last one" }), None).await.unwrap();
    let stop = json!({ "session_id": "cccccccc-0003", "hook_event_name": "Stop" });
    let (main, listening) = tokio::join!(e.hook("claude", Some("Stop"), &stop), e.listen(C, Duration::from_secs(2)));
    assert_eq!(heard(main, "the last one") + heard(listening, "the last one"), 1);
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

/// When the router heard that its newest message was seen, null until then.
fn acked(w: &Arc<Runtime>) -> Value {
    use xenonet_api::cores::Router;
    let recent = xenonet_service::compose::runtime::delivery::RouterDriver(w.clone()).list(1).expect("the router's records");
    recent[0]["ackedAt"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_that_went_before_its_answer_takes_no_mail() {
    let (w, dir) = world("went");
    let e = Arc::new(engine(&w));
    // An inbox that waits, stopped, then a message: the wait takes nothing.
    let waiting = {
        let e = e.clone();
        tokio::spawn(async move { e.inbox(C, Duration::from_secs(60)).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    e.send(A, json!({ "to": C, "text": "the fixture moved" }), None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.store.with(|s| s.unseen(C)).unwrap().len(), 1, "still unread");
    // A hook that timed out while its answer was made: the message it took
    // goes back, and wakes whoever waits for it now.
    let prompt = json!({ "session_id": "cccccccc-0003", "hook_event_name": "UserPromptSubmit" });
    // The store is held meanwhile, so the hook is at work when it's dropped.
    w.store.with(xenonet_store::engine::EngineStore::begin).expect("the store held");
    tokio::select! {
        biased;
        out = e.hook("claude", Some("UserPromptSubmit"), &prompt) => panic!("answered without the store: {out:?}"),
        () = std::future::ready(()) => {}
    }
    w.store.with(xenonet_store::engine::EngineStore::commit).expect("the store let go");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(acked(&w), Value::Null, "its sender isn't told it was seen");
    let got = e.inbox(C, Duration::from_secs(5)).await.unwrap();
    assert_eq!(got[0]["text"], "the fixture moved");
    assert!(acked(&w).is_number(), "seen, once it was handed over");
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_comes_as_a_wait_begins_ends_it() {
    use xenonet_engine::host::Waits;
    let (w, dir) = world("begins");
    let side = xenonet_service::compose::runtime::engine::Side::new(&w, None);
    let started = Instant::now();
    // Between the look for mail and the wait, where its wake-up was lost.
    let comes = || {
        w.mail.wake(C);
        false
    };
    Waits::wait(&side, C, 10e3, &comes);
    Waits::listen_wait(&side, C, 10e3, &comes);
    // One that came before the wait was in place.
    Waits::wait(&side, C, 10e3, &|| true);
    assert!(started.elapsed() < Duration::from_secs(5));
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread")]
async fn delivery_records_a_message_handed_to_a_listening_hook_and_the_pause_switch_holds_the_rest() {
    let (w, dir) = world("delivery");
    let e = engine(&w);
    let router = xenonet_service::compose::runtime::delivery::RouterDriver(w.clone());
    let policy = xenonet_service::compose::runtime::delivery::PolicyDriver(w.clone());
    let listening = {
        let e = engine(&w);
        tokio::spawn(async move { e.listen(C, Duration::from_secs(10)).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    let sent = e.send(A, json!({ "to": C, "text": "ping" }), None).await.unwrap();
    assert_eq!(sent["to"][0]["delivery"], "right away: it's listening for messages", "{sent}");
    listening.await.unwrap().unwrap().expect("handed over");
    // The router's record, once its route has run: it's "queued" from the
    // moment the message is sent until then, which on a slow machine can be
    // a while after the hand-over.
    let mut recent = Value::Null;
    for _ in 0..100 {
        recent = router.list(50).unwrap();
        if recent.as_array().and_then(|l| l.first()).is_some_and(|r| r["state"] != "queued") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((recent[0]["agent"].clone(), recent[0]["state"].clone(), recent[0]["how"].clone()), (json!(C), json!("live"), json!("listen")), "{recent}");
    // Paused: kept in the store, and a session's message refused.
    use xenonet_api::cores::{Policy, Router};
    policy.set_paused(true).unwrap();
    assert!(policy.paused().unwrap());
    let kept = w.store.0.db().delivery_policy().unwrap().expect("the policy, kept");
    assert_eq!(kept["paused"], json!(true), "{kept:?}");
    let held = e.send(A, json!({ "to": C, "text": "while paused" }), None).await.unwrap_err();
    assert_eq!((held.status, held.code.as_deref()), (Some(429), Some("paused")));
    assert_eq!(policy.read_audit(10.0).unwrap().as_array().unwrap().last().unwrap()["kind"], "refused");
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread")]
async fn hooks_brief_a_starting_session_and_warn_before_an_edit() {
    let (w, dir) = world("hooks");
    let e = engine(&w);
    let start = e.hook("claude", Some("SessionStart"), &json!({ "session_id": "aaaaaaaa-0001", "cwd": "/w/atlas" })).await.unwrap().expect("a briefing");
    let said = start["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(said.contains("Rate-limit the API") && said.contains(&format!("You are {A}")), "{said}");
    let warn = e
        .hook(
            "claude",
            Some("PreToolUse"),
            &json!({ "session_id": "aaaaaaaa-0001", "cwd": "/w/atlas", "tool_name": "Edit", "tool_input": { "file_path": "/w/atlas/src/routes.ts" } }),
        )
        .await
        .unwrap()
        .expect("a warning");
    let said = warn["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(said.starts_with("XenoNet: before you edit routes.ts") && said.contains(B), "{said}");
    // Once is enough for the same file and session.
    assert_eq!(
        e.hook("claude", Some("PreToolUse"), &json!({ "session_id": "aaaaaaaa-0001", "tool_name": "Edit", "tool_input": { "file_path": "/w/atlas/src/routes.ts" } }))
            .await
            .unwrap(),
        None
    );
    // A claim, and who has the file.
    let claimed = e.claim(C, json!({ "paths": ["/w/atlas/docs/"], "note": "rewriting the docs" })).await.unwrap();
    assert_eq!(claimed["claimed"], json!(["/w/atlas/docs/"]));
    let who = e.who_has(Some(A), "/w/atlas/docs/guide.md").await.unwrap();
    assert_eq!((who[0]["agent"]["id"].clone(), who[0]["how"].clone()), (json!(C), json!("claimed")));
    assert_eq!(e.release(C, Value::Null).await.unwrap(), json!({ "released": 1 }));
    // SessionEnd: the session's contact ends.
    assert_eq!(e.hook("claude", Some("SessionEnd"), &json!({ "session_id": "aaaaaaaa-0001" })).await.unwrap(), None);
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_poll_waits_for_its_session_and_ends_empty_at_its_time() {
    let (w, dir) = world("channel");
    let channels = xenonet_service::compose::runtime::delivery::ChannelsDriver(w.clone());
    // No poll yet: nothing to hand over to.
    assert!(!w.channels.push(A, json!("early")));
    let polling = {
        let w = w.clone();
        tokio::spawn(async move { xenonet_service::compose::runtime::delivery::ChannelsDriver(w).poll(A, Duration::from_secs(10)).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(w.channels.live(A));
    assert!(w.channels.push(A, json!("hello")));
    assert_eq!(polling.await.unwrap().unwrap(), json!(["hello"]));
    // Just polled, so still live: a push waits for the next poll.
    assert!(w.channels.push(A, json!("next")));
    assert_eq!(channels.poll(A, Duration::from_secs(1)).await.unwrap(), json!(["next"]));
    let started = Instant::now();
    assert_eq!(channels.poll(A, Duration::from_millis(200)).await.unwrap(), json!([]));
    assert!(started.elapsed() >= Duration::from_millis(150));
    let _ = std::fs::remove_dir_all(dir); // Windows keeps a folder whose files are still open.
}

/// Many sessions at work, in 20 projects.
struct Many {
    at: f64,
    nodes: Vec<Value>,
}

impl Many {
    fn new(n: usize) -> Many {
        let at = now();
        let mut nodes: Vec<Value> = (0..20).map(|p| json!({ "id": format!("project:p{p}"), "kind": "project", "name": format!("p{p}"), "path": format!("/w/p{p}") })).collect();
        nodes.extend((0..n).map(|i| json!({ "id": Many::id(i), "kind": "session", "title": format!("Session {i}"), "cwd": format!("/w/p{}", i % 20), "updatedAt": at })));
        Many { at, nodes }
    }

    fn id(i: usize) -> String {
        format!("claude:{i:08x}-0001")
    }
}

impl State for Many {
    fn graph(&self) -> R<Option<Value>> {
        Ok(Some(json!({})))
    }
    fn graph_version(&self) -> u64 {
        1
    }
    fn nodes(&self) -> R<Vec<Value>> {
        Ok(self.nodes.clone())
    }
    fn node(&self, id: &str) -> R<Option<Value>> {
        Ok(self.nodes.iter().find(|n| n["id"] == id).cloned())
    }
    fn home_of(&self, id: &str) -> R<Value> {
        Ok(self.nodes.iter().find(|n| n["id"] == id).and_then(|n| n["cwd"].as_str()).map_or(Value::Null, |cwd| json!(cwd.replace("/w/", "project:"))))
    }
    fn live_ids(&self) -> R<Vec<(String, Value)>> {
        Ok(self.nodes[20..].iter().map(|n| (n["id"].as_str().unwrap_or_default().to_string(), json!(self.at))).collect())
    }
    fn live_info(&self, id: &str, _now: f64) -> R<Option<Value>> {
        Ok(self.nodes.iter().any(|n| n["id"] == id).then(|| json!({ "lastEventAt": self.at, "endedAt": null, "status": "tool", "needsYou": null, "edits": [] })))
    }
    fn observed_live(&self, _id: &str) -> R<bool> {
        Ok(false)
    }
    fn identities(&self) -> R<Vec<Value>> {
        Ok(Vec::new())
    }
}

/// What the hooks of a crowded machine cost, with 200 sessions at work,
/// 1,000 claims and a week's 100,000 messages:
/// `cargo test -p xenonet-service --test runtime_engine crowded -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement: prints its times"]
async fn measure_a_crowded_machines_hooks() {
    let (w, dir) = world_of("crowded", Arc::new(Many::new(200)));
    let e = engine(&w);
    let t = now();
    w.store
        .transaction(|| -> xenonet_store::sql::Result<()> {
            for i in 0..100_000 {
                let scope = (i % 2 == 0).then(|| format!("project:p{}", i % 20));
                let m = json!({ "sender": Many::id(1), "target": "repo:x", "scope": scope, "body": "hi", "recipients": [Many::id(i % 200)] });
                w.store.with(|s| s.send(&m, t - f64::from(i as u32) * 6048.0))?;
            }
            for i in 0..1000 {
                let c = json!({ "project": "prj_x", "path": format!("src/{i}.rs"), "agent": Many::id(i % 200), "author": "xns1_me", "pattern": format!("/w/p1/src/{i}.rs"), "created_at": t, "expires_at": t + 3600e3 });
                w.store.with(|s| s.claim(&c))?;
            }
            Ok(())
        })
        .unwrap();
    for (event, tool) in [("PostToolUse", json!({ "file_path": "/w/p2/src/a.rs" })), ("PreToolUse", json!({ "file_path": "/w/p2/src/a.rs" }))] {
        let ask = json!({ "session_id": "00000002-0001", "cwd": "/w/p2", "tool_name": "Edit", "tool_input": tool });
        // The first takes the session's mail and fills the caches.
        e.hook("claude", Some(event), &ask).await.unwrap();
        let runs = 20;
        let from = Instant::now();
        for _ in 0..runs {
            e.hook("claude", Some(event), &ask).await.unwrap();
        }
        println!("{event}: {:?}", from.elapsed() / runs);
    }
    let _ = std::fs::remove_dir_all(dir);
}
