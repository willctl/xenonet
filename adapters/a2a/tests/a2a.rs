// Outbound A2A against a fake A2A 1.0 agent: a TLS server on loopback
// (std threads and rustls's own stream), with a test CA and its key made
// for these tests alone (tests/fixtures). It serves a card, answers
// SendStreamingMessage with each state a task can reach, drops one
// stream half way, and echoes the bearer in its errors, so the client's
// rules can be seen holding: the card pinned, https only, no redirect to
// another host, no loopback the person didn't allow, the interface on the
// card's host, states mapped, the bearer never in what comes back.

#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

mod fake;

use fake::{artifact, fake, roots, task, TOKEN};
use serde_json::json;
use tokio::sync::mpsc;
use xenonet_a2a::card::{self, Pinned};
use xenonet_a2a::{Agent, Bearer, Ended, Private, Update};

async fn delegate(agent: &Agent, text: &str) -> (Result<xenonet_a2a::Delegated, xenonet_a2a::A2aError>, Vec<Update>) {
    let (tx, mut rx) = mpsc::channel(64);
    let r = agent.delegate(text, None, None, &tx).await;
    drop(tx);
    let mut updates = Vec::new();
    while let Some(u) = rx.recv().await {
        updates.push(u);
    }
    (r, updates)
}

#[tokio::test]
async fn a_task_streams_to_its_result() {
    let f = fake();
    let c = card::fetch(&f.url("/"), &f.allowed(), Some(&roots())).await.unwrap();
    assert_eq!(c.card.name, "Scout");
    assert!(c.interface.same_host);
    assert_eq!(c.hash.len(), 64);
    let agent = f.agent().await;
    let (r, updates) = delegate(&agent, "hello").await;
    let r = r.unwrap();
    assert!(r.stopped);
    assert_eq!((r.task.as_deref(), r.context.as_deref()), (Some("task-1"), Some("ctx-1")));
    assert!(matches!(&updates[0], Update::Working { note: None, .. }));
    assert!(matches!(&updates[1], Update::Working { note: Some(n), .. } if n.read() == "reading"));
    assert!(matches!(&updates[2], Update::Artifact { text, .. } if text.read() == "the answer"));
    assert!(matches!(&updates[3], Update::Done { text, .. } if text.read() == "the answer"), "a completed status with no words: what the artifacts said");
    let seen = f.seen.lock().unwrap();
    assert_eq!(seen.auth, vec![format!("Bearer {TOKEN}")], "the remote's bearer, and nothing of XenoNet's");
    assert_eq!(seen.methods, vec!["SendStreamingMessage"]);
    assert!(!seen.bodies[0].contains("ushNotification"), "no push config, ever");
}

#[tokio::test]
async fn a_streamed_result_comes_back_whole() {
    let f = fake();
    let agent = f.agent().await;
    let (_, u) = delegate(&agent, "chunks").await;
    assert!(matches!(&u[2], Update::Artifact { text, .. } if text.read() == "The report is"), "the work so far, not its last piece: {:?}", u[2]);
    let Some(Update::Done { text, .. }) = u.last() else { panic!("{u:?}") };
    assert_eq!(text.read(), "Done\n\nThe report is whole.\n\nAnd a note.");
}

#[tokio::test]
async fn a_task_picked_up_again_brings_its_artifacts() {
    let f = fake();
    let agent = f.agent().await;
    let (_, u) = delegate(&agent, "drop half way").await;
    assert!(matches!(u.last(), Some(Update::Done { text, .. }) if text.read() == "picked up\n\nhalf"), "what came before the drop: {u:?}");
    // The agent keeps each piece it streamed as a part of the artifact.
    let mut done = task("TASK_STATE_COMPLETED", None);
    done["task"]["artifacts"] = json!([{ "artifactId": "a1", "parts": [{ "text": "half" }, { "text": " and half" }] }]);
    f.seen.lock().unwrap().subscribe.push_back(Some(vec![done]));
    let (_, u) = delegate(&agent, "drop half way").await;
    let Some(Update::Done { text, .. }) = u.last() else { panic!("{u:?}") };
    assert_eq!(text.read(), "half and half");
}

#[tokio::test]
async fn a_plain_answer_names_its_context() {
    let f = fake();
    let agent = f.agent().await;
    for words in ["plain", "message"] {
        let (r, u) = delegate(&agent, words).await;
        assert_eq!(r.unwrap().context.as_deref(), Some("ctx-1"), "{words}");
        assert_eq!(u.last().and_then(Update::context), Some("ctx-1"), "{words}");
    }
}

#[tokio::test]
async fn task_states_map() {
    let f = fake();
    let agent = f.agent().await;
    let (_, u) = delegate(&agent, "more").await;
    assert!(matches!(u.last(), Some(Update::AsksAgent { question, .. }) if question.read() == "Which branch?"));
    let (_, u) = delegate(&agent, "sign in").await;
    assert!(matches!(u.last(), Some(Update::AsksPerson { .. })));
    let (r, u) = delegate(&agent, "fail").await;
    assert!(r.unwrap().stopped);
    let Some(Update::Ended { how, why, .. }) = u.last() else { panic!("{u:?}") };
    assert_eq!(*how, Ended::Failed);
    assert!(!why.read().contains(TOKEN) && why.read().contains("[token]"), "{}", why.read());
    let canceled = agent.cancel("task-1").await.unwrap();
    assert!(matches!(canceled, Update::Ended { how: Ended::Canceled, .. }));
}

#[tokio::test]
async fn a_dropped_stream_is_picked_up_again_not_polled() {
    let f = fake();
    let agent = f.agent().await;
    let (r, u) = delegate(&agent, "drop").await;
    assert!(r.unwrap().stopped);
    assert!(matches!(u.last(), Some(Update::Done { text, .. }) if text.read() == "picked up"));
    assert_eq!(f.seen.lock().unwrap().methods, vec!["SendStreamingMessage", "SubscribeToTask"], "never GetTask");
}

#[tokio::test]
async fn a_task_that_ended_while_its_stream_was_down_is_read_once() {
    let f = fake();
    let agent = f.agent().await;
    {
        let mut seen = f.seen.lock().unwrap();
        seen.subscribe.push_back(None);
        seen.task = Some(task("TASK_STATE_COMPLETED", Some("finished meanwhile")));
    }
    let (r, u) = delegate(&agent, "drop").await;
    assert!(r.unwrap().stopped);
    assert!(matches!(u.last(), Some(Update::Done { text, .. }) if text.read() == "finished meanwhile"), "{u:?}");
    assert_eq!(f.seen.lock().unwrap().methods, vec!["SendStreamingMessage", "SubscribeToTask", "GetTask"]);
    // One the agent doesn't have any more isn't asked for again.
    {
        let mut seen = f.seen.lock().unwrap();
        seen.subscribe.push_back(None);
        seen.task = None;
    }
    let (r, _) = delegate(&agent, "drop").await;
    assert_eq!(r.unwrap_err().code, "gone");
}

#[tokio::test]
async fn streams_that_say_something_dont_use_up_the_tries() {
    let f = fake();
    let agent = f.agent().await;
    // An agent that ends each of its streams with the task still going.
    for n in 0..3 {
        f.seen.lock().unwrap().subscribe.push_back(Some(vec![task("TASK_STATE_WORKING", None), artifact("a1", &format!("{n}"), n > 0)]));
    }
    let (r, u) = delegate(&agent, "drop").await;
    assert!(r.unwrap().stopped);
    assert!(matches!(u.last(), Some(Update::Done { text, .. }) if text.read() == "picked up\n\n012"), "{u:?}");
}

#[tokio::test]
async fn a_card_that_changes_ends_the_following() {
    let f = fake();
    let agent = f.agent().await;
    let (tx, mut rx) = mpsc::channel(64);
    let following = tokio::spawn(async move { agent.delegate("drop", None, None, &tx).await });
    // It took the text and its stream dropped; the card changes before the
    // stream is picked up.
    assert!(matches!(rx.recv().await, Some(Update::Working { .. })));
    f.seen.lock().unwrap().version = "2.0.0".into();
    let r = following.await.unwrap().unwrap();
    assert!(!r.stopped && r.why.as_deref().unwrap().contains("card changed"), "{r:?}");
    assert_eq!(f.seen.lock().unwrap().methods, vec!["SendStreamingMessage"], "the bearer doesn't go out again");
}

#[tokio::test]
async fn a_task_is_resumed_from_its_id() {
    let f = fake();
    let agent = f.agent().await;
    f.seen.lock().unwrap().subscribe.push_back(Some(vec![task("TASK_STATE_WORKING", None), artifact("a1", "the rest", false)]));
    let (tx, mut rx) = mpsc::channel(64);
    let r = agent.resume("task-1", &tx).await.unwrap();
    assert!(r.stopped);
    assert_eq!(r.context.as_deref(), Some("ctx-1"));
    assert!(matches!(rx.recv().await, Some(Update::Working { .. })));
    assert!(!f.seen.lock().unwrap().methods.contains(&"SendStreamingMessage".to_string()), "nothing is handed over again");
    // The card's pin holds here too.
    f.seen.lock().unwrap().version = "2.0.0".into();
    assert_eq!(agent.resume("task-1", &tx).await.unwrap_err().code, "changed");
}

#[tokio::test]
async fn the_bearer_never_comes_back() {
    let f = fake();
    let agent = f.agent().await;
    let (r, u) = delegate(&agent, "echo").await;
    let e = r.unwrap_err();
    assert_eq!(e.code, "remote");
    assert!(!e.message.contains(TOKEN), "{}", e.message);
    assert!(!format!("{e:?}").contains(TOKEN));
    assert!(u.is_empty());
    let wrong =
        Agent::new(Pinned::of(&card::fetch(&f.url("/"), &f.allowed(), Some(&roots())).await.unwrap(), f.allowed()), Bearer::new("tok-wrong-000000".into())).trusting(roots());
    let (r, _) = delegate(&wrong, "hello").await;
    let e = r.unwrap_err();
    assert!(e.message.contains("refused its token"), "{}", e.message);
    assert!(!e.message.contains("tok-wrong"));
}

#[tokio::test]
async fn a_card_over_http_is_refused() {
    let f = fake();
    let e = card::fetch(&format!("http://localhost:{}/", f.port), &f.allowed(), Some(&roots())).await.unwrap_err();
    assert_eq!(e.code, "http");
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused() {
    let f = fake();
    let e = card::fetch(&f.url("/elsewhere"), &f.allowed(), Some(&roots())).await.unwrap_err();
    assert_eq!(e.code, "redirect", "{}", e.message);
    // One within the card's host is followed.
    let c = card::fetch(&f.url("/here"), &f.allowed(), Some(&roots())).await.unwrap();
    assert_eq!(c.url.path(), "/.well-known/agent-card.json");
}

#[tokio::test]
async fn loopback_is_refused_unless_the_person_allowed_it() {
    let f = fake();
    let e = card::fetch(&f.url("/"), &Private::none(), Some(&roots())).await.unwrap_err();
    assert_eq!(e.code, "private", "localhost resolves to loopback: {}", e.message);
    let e = card::fetch(&format!("https://127.0.0.1:{}/", f.port), &Private::none(), Some(&roots())).await.unwrap_err();
    assert_eq!(e.code, "private", "https://127.0.0.1 itself");
    let other = Private { host: Some("localhost:1".into()) };
    assert_eq!(card::fetch(&f.url("/"), &other, Some(&roots())).await.unwrap_err().code, "private", "allowed for another port only");
}

#[tokio::test]
async fn an_interface_on_another_host_needs_the_persons_approval() {
    let f = fake();
    f.seen.lock().unwrap().interface = Some(format!("127.0.0.1:{}", f.port));
    let c = card::fetch(&f.url("/"), &f.allowed(), Some(&roots())).await.unwrap();
    assert!(!c.interface.same_host);
    assert_eq!(c.interface.host, format!("127.0.0.1:{}", f.port));
    let unapproved = Pinned { approved_host: None, ..Pinned::of(&c, f.allowed()) };
    let (r, _) = delegate(&Agent::new(unapproved, Bearer::new(TOKEN.into())).trusting(roots()), "hello").await;
    assert_eq!(r.unwrap_err().code, "host");
    assert!(f.seen.lock().unwrap().methods.is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_changed_card_is_refused_until_approved_again() {
    let f = fake();
    let agent = f.agent().await;
    f.seen.lock().unwrap().version = "2.0.0".into();
    let (r, _) = delegate(&agent, "hello").await;
    assert_eq!(r.unwrap_err().code, "changed");
    assert!(f.seen.lock().unwrap().methods.is_empty(), "nothing was sent");
}

#[tokio::test]
async fn each_request_names_the_tenant_the_card_does() {
    let f = fake();
    f.seen.lock().unwrap().tenant = Some("acme".into());
    let agent = f.agent().await;
    delegate(&agent, "drop").await.0.unwrap();
    f.seen.lock().unwrap().subscribe.push_back(None);
    f.seen.lock().unwrap().task = Some(task("TASK_STATE_COMPLETED", None));
    delegate(&agent, "drop").await.0.unwrap();
    agent.cancel("task-1").await.unwrap();
    let seen = f.seen.lock().unwrap();
    let methods: Vec<&str> = seen.methods.iter().map(String::as_str).collect();
    assert_eq!(methods, ["SendStreamingMessage", "SubscribeToTask", "SendStreamingMessage", "SubscribeToTask", "GetTask", "CancelTask"]);
    for b in &seen.bodies {
        let body: serde_json::Value = serde_json::from_str(b).unwrap();
        assert_eq!(body["params"]["tenant"], "acme", "{b}");
    }
}

#[tokio::test]
async fn a_card_is_asked_for_as_1_0() {
    let f = fake();
    delegate(&f.agent().await, "hello").await.0.unwrap();
    assert_eq!(f.seen.lock().unwrap().card_versions, ["1.0", "1.0"], "with no version said, an agent that speaks 0.3 too answers with that one's card");
}

#[tokio::test]
async fn an_error_with_a_status_of_its_own_keeps_its_words() {
    let f = fake();
    let agent = f.agent().await;
    let e = delegate(&agent, "nowhere").await.0.unwrap_err();
    assert_eq!((e.code, e.message.as_str()), ("gone", "the agent answered error -32001: no such task"));
    let e = delegate(&agent, "broken").await.0.unwrap_err();
    assert_eq!((e.code, e.message.as_str()), ("remote", "the agent answered 502"));
}

#[tokio::test]
async fn an_answered_task_isnt_asking_again_until_it_does() {
    let f = fake();
    let agent = f.agent().await;
    let last = |text: &'static str| {
        let agent = &agent;
        async move {
            let (tx, mut rx) = mpsc::channel(64);
            let r = agent.delegate(text, Some("ctx-1"), Some("task-1"), &tx).await.unwrap();
            drop(tx);
            let mut all = Vec::new();
            while let Some(u) = rx.recv().await {
                all.push(u);
            }
            assert!(r.stopped && all.len() == 1, "{r:?} {all:?}");
            all.remove(0)
        }
    };
    assert!(matches!(last("main, as asked").await, Update::Done { text, .. } if text.read() == "on main"), "the task as it was, then its end");
    assert!(matches!(last("hm").await, Update::AsksAgent { question, .. } if question.read() == "Which branch?"), "nothing followed: it still asks");
    // Its stream breaks after that first event: the agent has the answer, so
    // the task is picked up again.
    assert!(matches!(last("main, then nothing").await, Update::Done { text, .. } if text.read() == "picked up"));
}
