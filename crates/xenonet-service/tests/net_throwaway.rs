// A test run's machine and a real person's don't join each other
// (docs/design/test-identity.md): the inviter refuses a joiner of the other
// kind before it pairs anything, and the founder's network stays as it was.
// Only an accident guard; the guarantee is the separate program.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

mod common;
#[path = "common/engine.rs"]
mod engine;
mod ports;

use engine::*;
use serde_json::json;

async fn refuses_to_join(founder: &Host, joiner: &Host) {
    let (s, v) = founder.window("POST", "/api/net/create", json!({ "name": "lab", "host": founder.name })).await;
    assert_eq!(s, 200, "{v}");
    let inv = invite(founder, joiner.name, false).await;
    let (s, v) = joiner.window("POST", "/api/net/join", json!({ "invite": inv.0, "code": inv.1, "at": inv.2 })).await;
    assert_ne!(s, 200, "a machine of the other kind doesn't join: {v}");
    assert!(v.to_string().contains("mixed-kind") || v.to_string().contains("test run"), "it says why: {v}");
    let theirs = joiner.state().await;
    assert_ne!(theirs["link"]["state"], "live", "it's in no network: {theirs}");
    let ours = founder.state().await;
    assert_eq!(ours["hosts"].as_array().map_or(0, Vec::len), 1, "nothing was added to the founder's network: {ours}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_real_machine_does_not_join_a_test_runs_network() {
    REAL.lock().unwrap().push("realdesk".into());
    let root = std::env::temp_dir().join(format!("xenonet-throwaway-a-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let tower = Host::open("tower", root.join("tower"), Vec::new(), None).await;
    let desk = Host::open("realdesk", root.join("realdesk"), Vec::new(), None).await;
    refuses_to_join(&tower, &desk).await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_test_machine_does_not_join_a_real_persons_network() {
    REAL.lock().unwrap().push("realtower".into());
    let root = std::env::temp_dir().join(format!("xenonet-throwaway-b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let tower = Host::open("realtower", root.join("realtower"), Vec::new(), None).await;
    let desk = Host::open("testdesk", root.join("testdesk"), Vec::new(), None).await;
    refuses_to_join(&tower, &desk).await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_test_machines_still_join_and_so_do_two_real_ones() {
    REAL.lock().unwrap().extend(["realone".to_string(), "realtwo".to_string()]);
    let root = std::env::temp_dir().join(format!("xenonet-throwaway-c-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (a, b) in [("testone", "testtwo"), ("realone", "realtwo")] {
        let (a, b): (&'static str, &'static str) = (a, b);
        let founder = Host::open(a, root.join(a), Vec::new(), None).await;
        let (s, v) = founder.window("POST", "/api/net/create", json!({ "name": "lab", "host": a })).await;
        assert_eq!(s, 200, "{v}");
        let inv = invite(&founder, b, false).await;
        let joiner = Host::open(b, root.join(b), Vec::new(), None).await;
        join(&joiner, &inv).await;
    }
    let _ = std::fs::remove_dir_all(&root);
}
