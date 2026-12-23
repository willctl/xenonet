// The limits on what runs with nobody watching, and the off-switch
// (docs/design/confinement.md, "How long a run may go on"), through the API
// of a real service with the fake CLI and a fake cell.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]
#![expect(dead_code, reason = "the shared engine harness does more than this file uses")]

mod common;
#[path = "common/engine.rs"]
mod engine;
mod ports;

use engine::*;

use serde_json::{json, Value};
use std::time::Duration;
use xenonet_engine::delivery::limits;

fn root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("xenonet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root.canonicalize().unwrap()
}

/// The person's own start at `h`'s window, in a project on its map (atlas or
/// ledger): one in any other folder is refused before its limits are read.
async fn start(h: &Host, folder: &std::path::Path, prompt: &str) -> (u16, Value) {
    h.window("POST", "/api/start", json!({ "folder": folder.to_string_lossy(), "prompt": prompt, "confine": "off" })).await
}

async fn running(h: &Host) -> Vec<Value> {
    let (s, v) = h.window("GET", "/api/runs/list", Value::Null).await;
    assert_eq!(s, 200, "{v}");
    v["runs"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_run_starts_with_the_persons_limits_and_none_starts_when_they_cannot_be_read() {
    let root = root("bounds-limits");
    let t = two_networks(&root).await;
    let (desk, atlas) = (&t.desk, root.join("desk/home/atlas"));
    let (s, v) = desk.window("GET", "/api/runs/limits", Value::Null).await;
    assert_eq!((s, v), (200, json!({ "minutes": 30, "steps": 200 })));
    // One out of range changes nothing; one alone leaves the other.
    let (s, v) = desk.window("PUT", "/api/runs/limits", json!({ "minutes": 100_000 })).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = desk.window("PUT", "/api/runs/limits", json!({ "steps": 7 })).await;
    assert_eq!((s, v), (200, json!({ "minutes": 30, "steps": 7 })));
    // A run is told them, and is listed with them.
    let (s, v) = start(desk, &atlas, "hold-on: tidy atlas").await;
    assert_eq!(s, 200, "{v}");
    let (args, _) = ran(desk, 1).await;
    assert!(args.windows(2).any(|w| w == ["--max-turns", "7"]), "{args:?}");
    let all = running(desk).await;
    assert_eq!((all.len(), &all[0]["limits"], &all[0]["session"]), (1, &json!({ "minutes": 30, "steps": 7 }), &v["session"]), "{all:?}");
    // Ones that can't be read start nothing, and only the person mends them.
    let db = desk.world.store.0.db();
    for bad in [json!({ "minutes": 30 }), json!("unlimited"), json!({ "minutes": 0, "steps": 0 })] {
        db.set_setting(limits::SETTING, Some(&bad)).unwrap();
        let (s, v) = start(desk, &root.join("desk/home/ledger"), &format!("tidy {bad}")).await;
        assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("can't be read") && e.contains("starts nothing")), "{bad}: {s} {v}");
        let (s, _) = desk.window("GET", "/api/runs/limits", Value::Null).await;
        assert_eq!(s, 409);
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(fake_runs(desk).len(), 1, "nothing ran without them");
    let (s, v) = desk.window("DELETE", "/api/runs/limits", Value::Null).await;
    assert_eq!((s, v), (200, json!({ "minutes": 30, "steps": 200 })));
    let (s, v) = start(desk, &root.join("desk/home/ledger"), "tidy it now").await;
    assert_eq!(s, 200, "{v}");
    end_runs(desk).await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn one_run_is_stopped_without_the_others_and_a_stop_of_everything_pauses_what_would_follow() {
    let root = root("bounds-stop");
    let t = two_networks(&root).await;
    let desk = &t.desk;
    let mut sessions = Vec::new();
    for (name, project) in [("one", "atlas"), ("two", "ledger"), ("three", "atlas")] {
        let (s, v) = start(desk, &root.join("desk/home").join(project), &format!("hold-on: tidy {name}")).await;
        assert_eq!(s, 200, "{v}");
        sessions.push(v["session"].as_str().unwrap().to_string());
    }
    // A stop that names nothing isn't a stop of everything.
    let (s, v) = desk.window("POST", "/api/runs/stop", json!({})).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = desk.window("POST", "/api/runs/stop", json!({ "run": "run_not-there" })).await;
    assert_eq!(s, 404, "{v}");
    assert_eq!(running(desk).await.len(), 3);
    // By the run's id, and only it.
    let id = running(desk).await.iter().find(|r| r["session"] == sessions[0].as_str()).unwrap()["id"].clone();
    let (s, v) = desk.window("POST", "/api/runs/stop", json!({ "run": id })).await;
    assert_eq!((s, v["ok"].clone()), (200, json!(true)), "{v}");
    until("the first is over, and the others go on", 10, || async { running(desk).await.len() == 2 }).await;
    let (s, v) = desk.window("GET", "/api/delivery", Value::Null).await;
    assert_eq!((s, v["paused"].clone()), (200, json!(false)), "stopping one pauses nothing");
    let (s, v) = desk.window("POST", "/api/runs/stop", json!({ "all": true })).await;
    assert_eq!((s, &v["ok"], &v["stopped"]["runs"], &v["paused"]), (200, &json!(true), &json!(2), &json!(true)), "{v}");
    until("all are over", 10, || async { running(desk).await.is_empty() }).await;
    let runner = desk.world.router.resume.as_ref().unwrap().runner.clone();
    let how: Vec<Option<&str>> = sessions.iter().map(|s| runner.list().iter().find(|r| &r.key == s).unwrap().ended.map(limits::Ended::as_str)).collect();
    assert_eq!(how, [Some("stopped"), Some("stopped-all"), Some("stopped-all")], "the record says which");
    // Nothing starts behind it until the person resumes.
    let (s, v) = start(desk, &root.join("desk/home/ledger"), "tidy four").await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("paused")), "{s} {v}");
    let (s, _) = desk.window("POST", "/api/delivery/pause", json!({ "paused": false })).await;
    assert_eq!(s, 200);
    let (s, v) = start(desk, &root.join("desk/home/ledger"), "tidy four again").await;
    assert_eq!(s, 200, "{v}");
    // Neither stopped session is taken up again by itself.
    for s in &sessions {
        assert!(runner.for_good(s).is_some_and(|w| w.contains("was stopped")), "{s}");
    }
    end_runs(desk).await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The rules hold the limits and the stop to the person at the routes; a call
/// that says it is a session's is refused whatever it asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nothing_that_is_held_to_a_limit_can_move_it() {
    let root = root("bounds-yours");
    let t = two_networks(&root).await;
    let desk = &t.desk;
    for (method, path, body) in [
        ("PUT", "/api/runs/limits", json!({ "minutes": 1440 })),
        ("DELETE", "/api/runs/limits", Value::Null),
        ("POST", "/api/runs/stop", json!({ "all": true })),
        ("GET", "/api/runs/list", Value::Null),
    ] {
        let (_, token) = actor_with_token(desk, &format!("wren {} {}", method.to_lowercase(), path.rsplit('/').next().unwrap()));
        let (s, v) = desk.call(method, path, body, &[("authorization", &format!("Bearer {token}"))]).await;
        assert!(s == 401 || s == 403, "{method} {path} by an actor: {s} {v}");
    }
    let (_, v) = desk.window("GET", "/api/runs/limits", Value::Null).await;
    assert_eq!(v, json!({ "minutes": 30, "steps": 200 }));
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}
