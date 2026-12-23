//! The state's orchestration on the demo's made-up world: what a refresh
//! puts on the map and says, refreshes asked for together, renaming, the projects
//! folder's rules and changes, identities, the live state's simulations,
//! handoffs, the live snapshot's throttle and the nudge to commit.

use super::*;
use crate::runtime::blocks::Block as _;
use crate::runtime::config::{process_env, MapConfig};
use crate::runtime::util::now_ms;
use std::sync::atomic::AtomicU16;

static PORTS: AtomicU16 = AtomicU16::new(0);

struct World {
    state: Arc<MapState>,
    root: String,
    home: String,
}

impl Drop for World {
    fn drop(&mut self) {
        self.state.end();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Deletes a test's folder. Windows refuses while anything has a file of it
/// open, which can be a moment after the state ended, so it's tried again
/// for ten seconds. What is still held then was never let go.
fn clean_up(home: &std::path::Path) {
    fn left(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        entries.flatten().flat_map(|e| if e.path().is_dir() { [vec![e.path()], left(&e.path())].concat() } else { vec![e.path()] }).collect()
    }
    let started = std::time::Instant::now();
    while let Err(e) = std::fs::remove_dir_all(home) {
        if !home.exists() {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "the test's folder is still held: {e}; left: {:?}", left(home));
        std::thread::sleep(Duration::from_millis(50));
    }
}

// A demo world of its own, on a port no other test uses.
fn world() -> World {
    world_with(crate::runtime::saved::in_memory())
}

// The same, over a store of the test's making.
fn world_with(store: Saved) -> World {
    world_on(store, crate::runtime::git::Git::default())
}

// The same, with its repos read through `git`.
fn world_on(store: Saved, git: crate::runtime::git::Git) -> World {
    let port = 52000 + (std::process::id() % 900) as u16 * 10 + PORTS.fetch_add(1, Ordering::SeqCst);
    let demo = Arc::new(DemoWorld::new(port));
    let w = demo.create().expect("the demo's world");
    let home = std::env::var("HOME").unwrap_or_default();
    // No Codex is asked here: a request would spawn this binary, which
    // isn't there.
    let mut env = process_env();
    env.insert("XENONET_CODEX_BIN".into(), json!("/nonexistent/codex"));
    xenonet_platforms::install();
    let mut cfg = MapConfig::new(true, false, env, &home, Some(&w));
    cfg.git = git;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let vendor = Vendor::new(dir, Arc::new(Mutex::new(xenonet_schema::drift::DriftLog::default())));
    // What the service saves as it starts the demo: Nova's identities.
    crate::runtime::saved::seed(&store, &demo.remembered().expect("the demo's world"));
    cfg.name_roots(&store.app_roots());
    let codex_sessions = std::path::Path::new(&cfg.codex_home).join("sessions").to_string_lossy().into_owned();
    let live = Live::new(
        &[(cfg.claude_projects_dir.clone(), "claude".into()), (codex_sessions.clone(), "codex".into())],
        cfg.claude_desktop_dir.as_deref(),
        false,
        &cfg.home_dir,
        vendor.clone(),
    );
    let state = MapState::new(cfg, store, vendor, &WireEnv::new("0.0.0"), Readers::Demo(demo), live);
    let root = w["root"].as_str().unwrap_or_default().to_string();
    World { state, root, home: w["home"].as_str().unwrap_or_default().to_string() }
}

// This machine's git, with something in the way of its first run: a phase
// of a refresh to hold up, or to panic in.
struct Hindered(AtomicBool, fn());

#[async_trait]
impl crate::runtime::git::GitHost for Hindered {
    fn available(&self) -> bool {
        crate::runtime::git::git_available()
    }
    async fn run(&self, args: &[String], env: &[(String, String)], clear: bool, timeout: Duration) -> crate::runtime::git::Ran {
        if !self.0.swap(true, Ordering::SeqCst) {
            crate::runtime::util::blocking(self.1).await;
        }
        crate::runtime::git::run_git(args, env, clear, timeout).await
    }
}

fn hindered(by: fn()) -> World {
    let w = world_on(crate::runtime::saved::in_memory(), crate::runtime::git::Git::new(Hindered(AtomicBool::new(false), by)));
    // The next refresh reads the repos, as the first after a start does.
    let root = w.state.projects_dir();
    lock(&w.state.inner).repo_pass_for = path_key(&root);
    w
}

const SESSION1: &str = "claude:0190d3e0-0000-7000-8000-000000000001";

fn sent(s: &MapState, name: &str) -> Vec<Value> {
    lock(&s.sent).iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).collect()
}

fn clear(s: &MapState) {
    lock(&s.sent).clear();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_maps_the_world_and_says_so_once() {
    let w = world();
    let s = &w.state;
    let g = s.refresh_map().await.expect("a map");
    let nodes = items(g.get("nodes"));
    assert!(nodes.iter().any(|n| s_of(n, "id") == Some(SESSION1) && truthy(n.get("actions"))), "the demo's first session, with what it offers");
    assert!(nodes.iter().any(|n| s_of(n, "kind") == Some("project") && s_of(n, "name") == Some("atlas-api")));
    assert_eq!(g["demo"], true);
    let names: Vec<&str> = items(g.get("sources")).iter().filter_map(|x| s_of(x, "name")).collect();
    assert_eq!(names, ["projects", "codex", "codex-projects", "claude", "grok", "live", "wiki", "search", "identities"]);
    assert!(items(g.get("sources")).iter().all(|x| x["ok"] == true || s_of(x, "name") == Some("live") || s_of(x, "name") == Some("search")), "{}", g["sources"]);
    assert!(!items(g.get("identities")).is_empty(), "who the demo's work ran as");
    assert_eq!(sent(s, "graph").len(), 1, "a new map goes out");
    // Nothing changed: no map goes out again, and nothing pulses.
    clear(s);
    s.refresh_map().await.expect("a map");
    assert!(sent(s, "graph").is_empty() && sent(s, "pulse").is_empty());
    assert_eq!(s.graph_version(), 2);
    // A session written to since pulses.
    let file = s.stats.files(SESSION1)[0].0.clone();
    std::thread::sleep(Duration::from_millis(20));
    let mut f = std::fs::OpenOptions::new().append(true).open(&file).expect("its transcript");
    std::io::Write::write_all(&mut f, b"{}\n").expect("a line");
    s.refresh_map().await.expect("a map");
    assert_eq!(sent(s, "pulse")[0], json!({ "nodeId": SESSION1, "reason": "updated" }));
    // The index follows the map.
    assert_eq!(s.node_of(SESSION1).and_then(|n| n.get("title").cloned()), Some(json!("Add partial refunds to the orders API")));
    assert!(s.home(SESSION1).is_some_and(|h| h.starts_with("project:")), "a session lives in its project");
    let _ = &w.home;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_refresh_says_which_phase_took_the_time() {
    if !crate::runtime::git::git_available() {
        return;
    }
    let w = hindered(|| std::thread::sleep(Duration::from_secs(2)));
    let asked = std::time::Instant::now();
    w.state.refresh_map().await.expect("a map");
    let took = asked.elapsed().as_secs_f64() * 1e3;
    let map = items(Some(&w.state.blocks().expect("the blocks"))).iter().find(|b| b["name"] == "map").cloned().expect("the map's block");
    let ms = map["last"]["ms"].as_f64().expect("its time");
    let phases: Vec<(&str, f64)> = map["last"]["phases"].as_object().expect("phases").iter().map(|(k, v)| (k.as_str(), v.as_f64().unwrap())).collect();
    let longest = phases.iter().max_by(|a, b| a.1.total_cmp(&b.1)).expect("a phase");
    assert!(longest.0 == "repos" && longest.1 >= 2000.0, "{map}");
    assert!((phases.iter().map(|(_, d)| d).sum::<f64>() - ms).abs() < 2.0 && ms <= took, "the phases are the whole refresh ({took}): {map}");
    assert_eq!(map["slowest"], map["last"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_that_panics_fails_and_the_next_one_makes_the_map() {
    if !crate::runtime::git::git_available() {
        return;
    }
    let w = hindered(|| panic!("a repo it can't read"));
    let s = &w.state;
    let (a, b) = tokio::join!(s.refresh_map(), s.refresh_map());
    assert_eq!((a.err().as_deref(), b.err().as_deref()), (Some("it panicked: a repo it can't read"), Some("it panicked: a repo it can't read")), "each who waited hears why");
    assert_eq!(s.refreshes.health()["state"], "degraded");
    let g = s.refresh_after().await.expect("a map");
    assert!(items(g.get("nodes")).iter().any(|n| s_of(n, "id") == Some(SESSION1)));
    assert_eq!(s.refreshes.health()["state"], "running");
}

#[tokio::test(flavor = "multi_thread")]
async fn refreshes_asked_for_together_are_one() {
    let w = world();
    let s = &w.state;
    let (a, b) = tokio::join!(s.refresh_map(), s.refresh_map());
    assert_eq!(a.expect("a map")["generatedAt"], b.expect("a map")["generatedAt"], "the same refresh");
    assert_eq!(lock(&s.sessions_gather("claude").state).runs(), 1.0);
    // One after a change sees it, whatever was running.
    let (_, c) = tokio::join!(s.refresh_map(), s.refresh_after());
    c.expect("a map");
    assert_eq!(lock(&s.sessions_gather("claude").state).runs(), 3.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_a_demo_session_keeps_the_name_here() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    clear(s);
    let done = s.rename_session(json!(SESSION1), json!("  Refunds,\n partial\u{7}  ")).await.expect("renamed");
    assert_eq!(done, json!({ "id": SESSION1, "title": "Refunds, partial", "saved": [], "note": null, "demo": true }));
    assert!(sent(s, "graph").iter().any(|g| items(g.get("nodes")).iter().any(|n| s_of(n, "title") == Some("Refunds, partial"))), "the map goes out with it");
    assert_eq!(s.rename_session(json!(SESSION1), json!(" \n\t ")).await.map_err(|e| e.status).err(), Some(Some(400)));
    assert_eq!(s.rename_session(json!("claude:nobody"), json!("x")).await.map_err(|e| e.status).err(), Some(Some(404)));
    assert_eq!(s.rename_session(json!("core"), json!("x")).await.map_err(|e| e.status).err(), Some(Some(404)), "only a session has a name to change");
    let long = s.rename_session(json!(SESSION1), json!("x".repeat(500))).await.expect("renamed");
    assert_eq!(long["title"].as_str().map(str::len), Some(120));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_projects_folders_rules_a_fresh_scan_and_codexs_pass() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    let d = s.project_detection().await.expect("detection");
    assert_eq!(d["scan"]["ok"], true);
    let labs = std::path::Path::new(d["root"].as_str().unwrap_or_default()).join("labs").to_string_lossy().into_owned();
    let ruled = s.set_project_rule(json!(labs), json!("project")).await.expect("a rule");
    assert_eq!(ruled["rules"][0]["as"], "project");
    assert_eq!(s.set_project_rule(json!(labs), json!("planet")).await.map_err(|e| e.message).err().as_deref(), Some("unknown rule"));
    assert!(s.set_project_rule(json!("/tmp"), json!("project")).await.is_err(), "only folders in the projects folder");
    assert_eq!(s.clear_project_rules(false).await.expect("cleared")["rules"], json!([]));
    assert_eq!(s.rescan_projects().await.expect("scanned")["scan"]["ok"], true);
    let outline = s.codex_outline().await.expect("an outline");
    assert_ne!(items(outline.get("outline")), &[] as &[Value]);
    let stale = s.ask_codex_about_projects(json!("stale"), false).await.map_err(|e| e.status).err();
    assert_eq!(stale, Some(Some(409)));
    let asked = s.ask_codex_about_projects(outline["fingerprint"].clone(), false).await.expect("picks");
    assert_eq!((asked["codex"]["picks"][0]["path"].as_str(), asked["codex"]["stale"].as_bool()), (Some("labs/snippets"), Some(false)));
    assert_eq!(s.forget_codex_picks().await.expect("forgotten")["codex"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_projects_folder_and_back() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    let before = s.root_info().expect("the root");
    assert_eq!((before["source"].as_str(), before["scan"]["ok"].as_bool()), (Some("default"), Some(true)));
    let check = s.check_root(json!("~/Clients")).await.expect("a check");
    assert_eq!(
        (check["ok"].as_bool(), check["current"].as_bool(), check["scan"]["projects"].as_u64(), check["scan"]["groups"].as_u64()),
        (Some(true), Some(false), Some(4), Some(1))
    );
    assert!(s.check_root(json!("~")).await.expect("a check")["error"].as_str().is_some_and(|e| e.contains("your home folder")));
    assert_eq!(s.set_root(json!("~/nowhere")).await.map_err(|e| e.status).err(), Some(Some(400)));
    let moved = s.set_root(json!("~/Clients")).await.expect("moved");
    assert_eq!((moved["source"].as_str(), moved["changed"].as_bool(), moved["scan"]["projects"].as_u64()), (Some("chosen"), Some(true), Some(4)));
    let core = s.node_of("core").expect("the core");
    assert_eq!(core["name"], "~/Clients", "the map follows at once");
    let back = s.set_root(Value::Null).await.expect("back");
    assert_eq!((back["source"].as_str(), back["changed"].as_bool(), back["path"].clone()), (Some("default"), Some(true), before["path"].clone()));
}

// A second pass over repos already read, which once took a gatherer's lock
// while it held it, and hung the service a minute after it started. A
// deadlock leaves its runtime nothing to time out with, so the passes run
// on a runtime of their own, and the test waits from outside it.
#[test]
fn identities_read_again_without_waiting_on_themselves() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime");
        rt.block_on(async {
            let w = world();
            let s = &w.state;
            s.refresh_map().await.expect("a map");
            for _ in 0..3 {
                s.refresh_repos().await;
            }
            let _ = tx.send(!items(s.identity_detection().expect("identities").get("identities")).is_empty());
        });
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(60)), Ok(true), "the repos' passes never ended, or found no identity");
}

// The repos' pass while the blocks' health, the identities and the map are
// asked for from other threads, as /api/health, the doctor and a refresh
// ask for them: one lock order everywhere, or this never ends.
#[test]
fn identities_read_while_their_health_and_the_map_are_asked_for() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("a runtime");
        rt.block_on(async {
            let w = world();
            let s = w.state.clone();
            s.refresh_map().await.expect("a map");
            let stop = Arc::new(AtomicBool::new(false));
            let mut askers = Vec::new();
            for _ in 0..3 {
                let (s, stop) = (s.clone(), stop.clone());
                askers.push(tokio::task::spawn_blocking(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let _ = s.blocks();
                        let _ = s.identity_detection();
                    }
                }));
            }
            let mapper = {
                let s = s.clone();
                tokio::spawn(async move {
                    for _ in 0..5 {
                        let _ = s.refresh_map().await;
                    }
                })
            };
            for _ in 0..20 {
                s.refresh_repos().await;
            }
            let _ = mapper.await;
            stop.store(true, Ordering::SeqCst);
            for a in askers {
                let _ = a.await;
            }
            let _ = tx.send(true);
        });
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(90)), Ok(true), "the passes and the asks never ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn identities_named_hidden_pinned_and_found_again() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    let d = s.identity_detection().expect("identities");
    assert_eq!(d["enabled"], true);
    let id = d["identities"][0]["id"].clone();
    assert!(s.name_identity(json!("github:nowhere/nobody"), json!("X")).await.is_err());
    let named = s.name_identity(id.clone(), json!(" Work\u{7} ")).await.expect("named");
    assert_eq!(items(named.get("identities")).iter().find(|i| i["id"] == id).map(|i| i["name"].clone()), Some(json!("Work")));
    let hidden = s.hide_identity(id.clone(), json!(true)).await.expect("hidden");
    assert_eq!(items(hidden.get("identities")).iter().find(|i| i["id"] == id).map(|i| i["hidden"].clone()), Some(json!(true)));
    let pinned = s.pin_identity(json!(SESSION1), id.clone()).await.expect("pinned");
    assert_eq!(items(pinned.get("pins")).iter().find(|p| p["node"] == SESSION1).map(|p| p["identity"].clone()), Some(id.clone()));
    assert!(s.pin_identity(json!("core"), id.clone()).await.is_err(), "only a session or a project");
    assert_eq!(s.pin_identity(json!(SESSION1), Value::Null).await.expect("unpinned")["pins"], json!([]));
    assert_ne!(items(s.rescan_identities().await.expect("again").get("identities")), &[] as &[Value]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_rule_is_checked_on_the_map() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.refresh_repos().await;
    s.refresh_map().await.expect("a map with the repos read");
    let graph = s.graph().expect("graph").expect("a map");
    let reads = |n: &Value, role: &str| items(n.get("identities")).iter().any(|l| l["role"] == role);
    let project = items(graph.get("nodes"))
        .iter()
        .find(|n| n["kind"] == "project" && reads(n, "commits-as") && n.get("identityRule").is_none())
        .expect("a project that commits as someone")
        .clone();
    let id = project["id"].as_str().unwrap().to_string();
    assert!(project.get("identityRule").is_none(), "no rule, no check");
    // A rule for an email nobody here commits with.
    let d = s.set_identity_rule(json!(id), json!({ "nodeId": id, "git": "ada@acme.example" })).await.expect("a rule");
    assert_eq!(d["rules"][&id]["git"], "ada@acme.example");
    let n = s.node_of(&id).expect("the project");
    assert_eq!((n["identityRule"]["git"]["state"].as_str(), n["identityRule"]["mismatch"].as_bool()), (Some("differs"), Some(true)), "{}", n["identityRule"]);
    let warned = s.summary().expect("a summary");
    assert!(items(warned.get("identityWarnings")).iter().any(|w| w["id"] == id.as_str()), "{warned}");
    // A rule for the one it does commit with matches.
    let uses = n["identityRule"]["git"]["uses"].as_str().expect("the email it commits with").to_string();
    s.set_identity_rule(json!(id), json!({ "git": uses })).await.expect("another rule");
    assert_eq!(s.node_of(&id).unwrap()["identityRule"]["mismatch"], false);
    assert!(!items(s.summary().unwrap().get("identityWarnings")).iter().any(|w| w["id"] == id.as_str()), "nothing to warn of for it");
    assert!(s.set_identity_rule(json!(SESSION1), json!({ "git": "ada@acme.example" })).await.is_err(), "only a project has a rule");
    assert!(s.set_identity_rule(json!(id), json!({ "git": "not an email" })).await.is_err());
    // Naming neither takes the rule out.
    let gone = s.set_identity_rule(json!(id), json!({})).await.expect("no rule");
    assert!(gone.get("rules").and_then(|r| r.get(&id)).is_none());
    assert!(s.node_of(&id).unwrap().get("identityRule").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_demos_rule_doesnt_match_and_a_folder_finds_its_project() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.refresh_repos().await;
    s.refresh_map().await.expect("a map with the repos read");
    let warned = s.summary().expect("a summary");
    // The ledger's session ran in the folder named for work, as another
    // account than the ledger's rule names; pathfinder commits as another.
    let warnings = items(warned.get("identityWarnings"));
    assert_eq!(warnings.len(), 2, "{warned}");
    let id = warnings.iter().find(|w| w["title"] == "pathfinder").expect("pathfinder")["id"].as_str().unwrap().to_string();
    let path = s.node_of(&id).expect("the project")["path"].as_str().unwrap().to_string();
    // The project's folder and a folder inside it both find it, with the rule and its check.
    for folder in [path.clone(), format!("{path}/src/deeper")] {
        let found = s.identity_project(&folder).expect("a project");
        assert_eq!(
            (found["project"]["id"].as_str(), found["rule"]["git"].as_str(), found["check"]["mismatch"].as_bool()),
            (Some(id.as_str()), Some("hello@orbitworks.example"), Some(true)),
            "{found}"
        );
    }
    let outside = s.identity_project("/nowhere/at/all").expect("an answer");
    assert!(outside["project"].is_null() && outside["rule"].is_null(), "{outside}");
    // The work folder taken away takes its made-up session with it.
    let rooted = || s.all_nodes().iter().filter(|n| n.get("root").is_some_and(Value::is_string)).count();
    assert_eq!(rooted(), 1);
    s.set_app_roots(json!("claude"), json!([])).await.expect("taken away");
    assert_eq!(rooted(), 0);
}

/// A service just restarted has no map yet, but the store still holds the
/// checkouts and the rules: a start into a ruled project's folder must find
/// its rule there, never read "no project" and place nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_folders_rule_is_found_in_the_store_while_the_map_is_empty() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.refresh_repos().await;
    s.refresh_map().await.expect("a map with the repos read");
    let id = items(s.summary().unwrap().get("identityWarnings"))[0]["id"].as_str().unwrap().to_string();
    let path = s.node_of(&id).expect("the project")["path"].as_str().unwrap().to_string();
    s.set_identity_rule(json!(id), json!({ "claude": "nova@example.com", "mode": "refuse" })).await.expect("a rule");
    // The map as a restart leaves it: nothing built yet.
    {
        let mut g = lock(&s.inner);
        g.map.graph = None;
        g.map.index.clear();
    }
    let found = s.identity_project(&format!("{path}/src")).expect("an answer");
    assert_eq!(
        (found["project"]["id"].as_str(), found["rule"]["claude"].as_str(), found["rule"]["mode"].as_str()),
        (Some(id.as_str()), Some("nova@example.com"), Some("refuse")),
        "{found}"
    );
    let outside = s.identity_project("/nowhere/at/all").expect("an answer");
    assert!(outside["rule"].is_null(), "{outside}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_id_found_in_two_folders_is_flagged_and_has_no_folder_to_resume_in() {
    let node = |id: &str, root: Option<&str>| match root {
        Some(r) => json!({ "id": id, "kind": "session", "root": r }),
        None => json!({ "id": id, "kind": "session" }),
    };
    let list = vec![node("claude:a", None), node("claude:b", Some("/h/.claude-work")), node("claude:a", Some("/h/.claude-work")), node("claude:b", Some("/h/.claude-work"))];
    let clashes = clashes_in(&[("claude", true, &list)]);
    assert_eq!(clashes.into_iter().collect::<Vec<_>>(), ["claude:a".to_string()], "the same id in the same folder twice is no clash");
    assert!(clashes_in(&[("claude", false, &list)]).is_empty(), "a list that failed says nothing");
    assert_eq!(index_of(&list).len(), 2);
    // The state refuses to name a folder for a clashing id, and still names the others'.
    let w = world();
    let s = &w.state;
    lock(&s.inner).map.clashes.insert("claude:a".into());
    let why = s.session_root("claude:a").unwrap_err().message;
    assert!(why.contains("claude:a") && why.contains("more than one folder"), "{why}");
    assert_eq!(s.session_root(SESSION1).unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_consoles_simulations_and_clear() {
    let w = world();
    let s = &w.state;
    s.live.start(Vec::new()).await;
    s.refresh_map().await.expect("a map");
    for kind in ["needs-you", "collision", "stuck", "turn-end", "wiki-write"] {
        assert_eq!(s.simulate_live(kind, None, None).map(|d| d["kind"].clone()), Some(json!(kind)), "{kind}");
        let live = s.snapshot();
        if kind == "needs-you" {
            assert!(items(live.get("sessions")).iter().any(|x| x["needsYou"]["text"].as_str().is_some_and(|t| t.starts_with("Should I run the migration"))));
        }
        if kind == "stuck" {
            assert!(items(live.get("sessions")).iter().any(|x| items(x["stuck"].get("reasons")).iter().any(|r| r == "4 failed tool calls in a row")), "{}", live["sessions"]);
        }
        if kind == "collision" {
            assert_ne!(items(live.get("collisions")), &[] as &[Value]);
        }
    }
    assert_eq!(s.simulate_live("clear", None, None), Some(json!({ "ok": true, "kind": "clear" })));
    assert!(!items(s.snapshot().get("sessions")).iter().any(|x| x["needsYou"]["text"].as_str().is_some_and(|t| t.starts_with("Should I run the migration"))));
    assert!(s.simulate_live("earthquake", None, None).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handoff_brief_from_what_the_tailer_saw() {
    let w = world();
    let s = &w.state;
    s.live.start(Vec::new()).await;
    s.refresh_map().await.expect("a map");
    let h = s.handoff(Some(SESSION1), "codex").await.expect("a brief");
    assert!(h["brief"].as_str().is_some_and(|b| b.contains("Continue the work from a Claude Code session titled \"Add partial refunds")), "{h}");
    assert!(h["folder"].as_str().is_some_and(|f| f.ends_with("atlas-api")));
    assert_eq!(s.handoff(Some("core"), "codex").await.map_err(|e| e.message).err().as_deref(), Some("unknown session"));
    let t = s.read_transcript(&s.node_of(SESSION1).expect("its node"), None, 20.0).await.expect("a transcript");
    assert_ne!(items(t.get("entries")), &[] as &[Value]);
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_goes_out_and_the_live_state_after_it_at_most_twice_a_second() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.live.start(Vec::new()).await;
    s.listening.store(true, Ordering::SeqCst);
    let weak = Arc::downgrade(s);
    s.live.listen(Arc::new(move |events| {
        if let Some(s) = weak.upgrade() {
            s.heard(events);
        }
    }));
    clear(s);
    let id = s.live.ids().into_iter().map(|(i, _)| i).find(|i| i == SESSION1).expect("a live session");
    for _ in 0..3 {
        s.live.activity(&id, vec![("kind".into(), Some(json!("tool"))), ("tool".into(), Some(json!("Bash"))), ("ts".into(), Some(num(now_ms())))]);
    }
    assert_eq!(sent(s, "activity").len(), 3);
    tokio::time::sleep(Duration::from_millis(LIVE_THROTTLE_MS + 300)).await;
    assert_eq!(sent(s, "live").len(), 1, "one snapshot for the three");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ends_with_uncommitted_work_is_nudged_once() {
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.repo_pass().await;
    s.refresh_map().await.expect("a map");
    let home = s.home(SESSION1).expect("a home");
    assert!(s.node_of(&home).is_some_and(|n| truthy(n["repo"].get("dirty"))), "atlas-api has uncommitted work");
    clear(s);
    let ev = json!({ "kind": "turn-end", "sessionId": SESSION1, "app": "claude", "ts": num(now_ms()) });
    s.maybe_ship_it(&ev);
    s.maybe_ship_it(&ev);
    let nudges: Vec<Value> = sent(s, "activity").into_iter().filter(|a| a["kind"] == "ship-it").collect();
    assert_eq!(nudges.len(), 1, "at most every 30 minutes a project");
    assert!(nudges[0]["detail"].as_str().is_some_and(|d| d.contains("uncommitted file") && d.ends_with("atlas-api")));
    s.maybe_ship_it(&json!({ "kind": "turn-end", "sessionId": SESSION1, "interrupted": true }));
    assert_eq!(sent(s, "activity").len(), 1, "not a turn you stopped");
}

// What a push from a terminal and Confirm change of a project, which no
// session's writing goes with.
#[tokio::test(flavor = "multi_thread")]
async fn a_push_and_a_confirmed_checkout_reach_the_page() {
    if !crate::runtime::git::git_available() {
        return;
    }
    let w = world();
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    s.refresh_repos().await;
    let of = |g: &Value, name: &str| items(g.get("nodes")).iter().find(|n| s_of(n, "kind") == Some("project") && s_of(n, "name") == Some(name)).cloned();
    let atlas = of(&s.graph().expect("graph").expect("a map"), "atlas-api").expect("atlas-api");
    let path = s_of(&atlas, "path").expect("its folder").to_string();
    let git = |dir: &str, args: &[&str]| {
        use xenonet_os::process::Background as _;
        let out = std::process::Command::new("git").no_window().args(xenonet_demo::GIT).args(args).current_dir(dir).output().expect("git");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let copy = std::path::Path::new(&path).with_file_name("atlas-api-copy").to_string_lossy().into_owned();
    git(&path, &["clone", "-q", ".", &copy]);
    git(&copy, &["commit", "-q", "--allow-empty", "-m", "to push"]);
    let upstream = format!("refs/remotes/origin/{}", git(&copy, &["branch", "--show-current"]));
    git(&copy, &["remote", "set-url", "origin", atlas["git"]["origin"].as_str().expect("its remote")]);
    let _ = s.rescan_projects().await.expect("scanned");
    s.refresh_repos().await;
    let node = of(&s.graph().expect("graph").expect("a map"), "atlas-api-copy").expect("the copy");
    assert_eq!((node["repo"]["ahead"].as_u64(), node["confirmed"].as_bool()), (Some(1), Some(false)), "{node}");
    // As a push leaves the repo: its upstream where its branch is.
    clear(s);
    git(&copy, &["update-ref", &upstream, "HEAD"]);
    s.refresh_repos().await;
    assert_eq!(sent(s, "graph").first().and_then(|g| of(g, "atlas-api-copy")).map(|n| n["repo"]["ahead"].clone()), Some(json!(0)));
    clear(s);
    s.store.core().confirm_checkout(s_of(&node, "checkout").expect("its checkout")).expect("confirmed");
    s.refresh_after().await.expect("a map");
    assert_eq!(sent(s, "graph").first().and_then(|g| of(g, "atlas-api-copy")).map(|n| n["confirmed"].clone()), Some(json!(true)));
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_actors_report_are_sessions_on_the_map() {
    let w = world();
    let s = &w.state;
    let runs = RunsCore(s.clone());
    let r = runs.report("actor:wren", json!({ "run": "sbx_1", "app": "claude", "title": "Running the tests" }));
    assert_eq!(r["ok"], true);
    let id = r["id"].as_str().unwrap_or_default().to_string();
    assert_eq!(runs.report("actor:wren", json!({ "run": "../x", "app": "claude" }))["ok"], false);
    s.refresh_map().await.expect("a map");
    let n = s.node_of(&id).expect("on the map");
    assert_eq!((n["observed"].as_str(), n["reportedBy"].as_str()), (Some("gateway"), Some("actor:wren")));
    assert!(s.observed_live(&id).expect("observed"));
    assert_eq!(s.live_info(&id, now_ms()).expect("its info").map(|i| i["status"].clone()), Some(json!("working")));
}

// A repo in a made-up home folder: once the map has it, its head and refs
// are watched, and a branch made and checked out is read without a poll.
#[tokio::test(flavor = "multi_thread")]
async fn a_repos_watch_reads_it_again_when_its_head_moves() {
    if !crate::runtime::git::git_available() {
        return;
    }
    let home = std::env::temp_dir().join(format!("xenonet-state-repo-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let p = home.join("Projects").join("atlas");
    std::fs::create_dir_all(&p).expect("a project");
    let git = |args: &[&str]| {
        use xenonet_os::process::Background as _;
        std::process::Command::new("git").no_window().args(xenonet_demo::GIT).args(args).current_dir(&p).output().expect("git")
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(p.join("a.txt"), "a").expect("a file");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    let home_s = std::fs::canonicalize(&home).expect("the home").to_string_lossy().into_owned();
    let mut env = process_env();
    env.insert("XENONET_CODEX_BIN".into(), json!("/nonexistent/codex"));
    env.insert("XENONET_CLAUDE_USAGE".into(), json!("off"));
    env.insert("XENONET_IDENTITIES".into(), json!("off"));
    env.insert("XENONET_CLAUDE_DESKTOP_DIR".into(), json!(home.join("no-desktop").to_string_lossy()));
    env.insert("XENONET_STATE_DIR".into(), json!(home.join(".state").to_string_lossy()));
    env.insert("XENONET_CACHE_DIR".into(), json!(home.join(".cache").to_string_lossy()));
    env.insert("XENONET_WIKI_DIR".into(), json!(home.join("wiki").to_string_lossy()));
    env.insert("HOME".into(), json!(home_s));
    for k in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "XENONET_PROJECTS_DIR", "XENONET_READERS", "XENONET_NUMBAT_FILE", "GH_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        env.shift_remove(k);
    }
    xenonet_platforms::install();
    let cfg = MapConfig::new(false, false, env, &home_s, None);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let vendor = Vendor::new(dir, Arc::new(Mutex::new(xenonet_schema::drift::DriftLog::default())));
    let live = Live::new(&[(cfg.claude_projects_dir.clone(), "claude".into())], None, false, &cfg.home_dir, vendor.clone());
    let s = MapState::new(cfg, crate::runtime::saved::in_memory(), vendor, &WireEnv::new("0.0.0"), Readers::Real, live);
    s.begin().await.expect("begun");
    let branch = || s.repo_status().into_iter().find(|(k, _)| k.ends_with("/atlas")).and_then(|(_, v)| v["branch"].as_str().map(str::to_string));
    let started = std::time::Instant::now();
    while branch().is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "the first pass read the repo");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(branch().as_deref(), Some("main"));
    let key = s.repo_status().into_iter().map(|(k, _)| k).find(|k| k.ends_with("/atlas")).expect("its key");
    let up = std::time::Instant::now();
    while !s.live.watched().contains(&format!("git:{key}")) {
        assert!(up.elapsed() < Duration::from_secs(30), "the repo is watched: {:?}", s.live.watched());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    git(&["checkout", "-q", "-b", "dev"]);
    let moved = std::time::Instant::now();
    // HEAD's write handed to the watcher as its folder's watch would say
    // it: FSEvents on a busy Mac can hold it back for tens of seconds.
    // The half minute is only a backstop.
    s.live.inject(&[std::fs::canonicalize(p.join(".git").join("HEAD")).expect("HEAD")]);
    while branch().as_deref() != Some("dev") {
        assert!(moved.elapsed() < Duration::from_secs(30), "the checkout was read");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    eprintln!("a checkout reached the repo's status in {:?}", moved.elapsed());
    s.end();
    clean_up(&home);
}

// A made-up home folder, not the demo: a project with a repo, Claude
// Code's transcript of a session in it, and its sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_folders_own_sessions_and_projects() {
    let home = std::env::temp_dir().join(format!("xenonet-state-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let p = home.join("Projects").join("atlas");
    std::fs::create_dir_all(p.join("src")).expect("a project");
    std::fs::write(p.join("package.json"), "{}").expect("its package");
    let home_s = std::fs::canonicalize(&home).expect("the home").to_string_lossy().into_owned();
    let cwd = std::path::Path::new(&home_s).join("Projects").join("atlas").to_string_lossy().into_owned();
    let id = "0190d3e0-0000-7000-8000-00000000aaaa";
    let folder = home.join(".claude").join("projects").join(cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
    std::fs::create_dir_all(&folder).expect("Claude Code's folder");
    let ts = |ago: f64| xenonet_text::time::iso(now_ms() - ago);
    let lines = [
        json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": id, "cwd": cwd, "gitBranch": "main", "version": "2.0.1", "timestamp": ts(60e3), "message": { "role": "user", "content": "Add a health check route" } }),
        json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": id, "cwd": cwd, "version": "2.0.1", "timestamp": ts(50e3), "message": { "id": "m1", "role": "assistant", "model": "claude-sonnet-4-5", "stop_reason": "end_turn", "usage": { "input_tokens": 10, "output_tokens": 20 }, "content": [{ "type": "text", "text": "Added GET /health." }] } }),
    ];
    let text: String = lines.iter().map(|l| xenonet_text::json::stringify(l, 0) + "\n").collect();
    std::fs::write(folder.join(format!("{id}.jsonl")), text).expect("a transcript");
    let mut env = process_env();
    env.insert("XENONET_CODEX_BIN".into(), json!("/nonexistent/codex"));
    env.insert("XENONET_CLAUDE_USAGE".into(), json!("off"));
    env.insert("XENONET_CLAUDE_DESKTOP_DIR".into(), json!(home.join("no-desktop").to_string_lossy()));
    env.insert("XENONET_STATE_DIR".into(), json!(home.join(".state").to_string_lossy()));
    env.insert("XENONET_CACHE_DIR".into(), json!(home.join(".cache").to_string_lossy()));
    env.insert("XENONET_WIKI_DIR".into(), json!(home.join("no-wiki").to_string_lossy()));
    env.insert("HOME".into(), json!(home_s));
    for k in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "XENONET_PROJECTS_DIR", "XENONET_READERS", "XENONET_NUMBAT_FILE", "GH_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        env.shift_remove(k);
    }
    xenonet_platforms::install();
    let cfg = MapConfig::new(false, false, env, &home_s, None);
    assert!(!cfg.demo && cfg.claude_projects_dir.starts_with(&home_s), "nothing of yours is read");
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let vendor = Vendor::new(dir, Arc::new(Mutex::new(xenonet_schema::drift::DriftLog::default())));
    let store = crate::runtime::saved::in_memory();
    let live = Live::new(&[(cfg.claude_projects_dir.clone(), "claude".into())], None, false, &cfg.home_dir, vendor.clone());
    let s = MapState::new(cfg, store, vendor, &WireEnv::new("0.0.0"), Readers::Real, live);
    let g = s.refresh_map().await.expect("a map");
    let session = items(g.get("nodes")).iter().find(|n| s_of(n, "id") == Some(&format!("claude:{id}"))).cloned().expect("the session, on the map");
    assert_eq!((session["title"].as_str(), session["cwd"].as_str()), (Some("Add a health check route"), Some(cwd.as_str())));
    let place = s.home(&format!("claude:{id}")).and_then(|h| s.node_of(&h)).expect("its home, on the map");
    assert!(s_of(&place, "path").is_some_and(|p| std::path::Path::new(p).ends_with("atlas")), "in its project");
    assert!(s_of(&place, "id").is_some_and(|i| i.starts_with("project:chk_")), "a project node is its checkout: {place}");
    assert_eq!((place["projectId"].as_str().map(|p| &p[..4]), place["confirmed"].as_bool()), (Some("prj_"), Some(true)), "the founding checkout of its project");
    let st = |name: &str| items(g.get("sources")).iter().find(|x| s_of(x, "name") == Some(name)).cloned().unwrap_or(Value::Null);
    assert_eq!((st("claude")["ok"].as_bool(), st("claude")["count"].as_u64()), (Some(true), Some(1)));
    assert_eq!(st("codex")["error"], "spawn /nonexistent/codex ENOENT", "no Codex here, said as Node says it");
    let t = s.read_transcript(&session, None, 120.0).await.expect("its transcript");
    assert_eq!(t["entries"][0]["text"], "Add a health check route");
    let renamed = s.rename_session(json!(format!("claude:{id}")), json!("Health check")).await.expect("renamed");
    assert_eq!((renamed["title"].as_str(), renamed["saved"].clone()), (Some("Health check"), json!(["Claude Code"])));
    s.end();
    clean_up(&home);
}

// The gate of revision 9: a project space whose marker holds by the
// context key Xenolith's grant names is tied to its project by prj_; an
// edited marker, or one about the project from someone who doesn't own
// it, ties nothing beyond the space's name. The space is named apart from
// the project (atlas-notes), so a tie by name would find nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_space_is_tied_by_its_signed_marker_not_its_folder() {
    use xenonet_id::sign::{KeyHome, SeedSigner, Signer};
    const WILL: &str = "prs_wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww";
    let home = std::env::temp_dir().join(format!("xenonet-state-space-tie-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("Projects").join("atlas")).expect("a project");
    std::fs::write(home.join("Projects").join("atlas").join("package.json"), "{}").expect("its package");
    let space = home.join("wiki").join("spaces").join("project").join("atlas-notes");
    std::fs::create_dir_all(space.join("pages")).expect("a space");
    std::fs::write(space.join("pages").join("notes.md"), "# Notes\n").expect("a page");
    let home_s = std::fs::canonicalize(&home).expect("the home").to_string_lossy().into_owned();
    let mut env = process_env();
    env.insert("XENONET_CODEX_BIN".into(), json!("/nonexistent/codex"));
    env.insert("XENONET_CLAUDE_USAGE".into(), json!("off"));
    env.insert("XENONET_IDENTITIES".into(), json!("off"));
    env.insert("XENONET_CLAUDE_DESKTOP_DIR".into(), json!(home.join("no-desktop").to_string_lossy()));
    env.insert("XENONET_STATE_DIR".into(), json!(home.join(".state").to_string_lossy()));
    env.insert("XENONET_CACHE_DIR".into(), json!(home.join(".cache").to_string_lossy()));
    env.insert("XENONET_WIKI_DIR".into(), json!(home.join("wiki").to_string_lossy()));
    env.insert("HOME".into(), json!(home_s));
    for k in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "XENONET_PROJECTS_DIR", "XENONET_READERS", "XENONET_NUMBAT_FILE", "GH_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        env.shift_remove(k);
    }
    xenonet_platforms::install();
    let cfg = MapConfig::new(false, false, env, &home_s, None);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let vendor = Vendor::new(dir, Arc::new(Mutex::new(xenonet_schema::drift::DriftLog::default())));
    // The store: Will's projects, and Xenolith's grant naming its key.
    let db = Arc::new(xenonet_store::Db::memory().expect("a store in memory"));
    db.set_owner(Arc::new(|| xenonet_store::projects::Owner { person: Some(WILL.into()), salt: Some([7; 32]) }));
    let (lith, agent) = (SeedSigner::from_seed(&[1; 32], KeyHome::File).expect("a key"), SeedSigner::from_seed(&[2; 32], KeyHome::File).expect("a key"));
    db.set_context_key(&lith.public().id(), "xenolith", &["aa01".into()], i64::MAX / 2, 0).expect("kept");
    let store = Saved::new(Arc::new(xenonet_saved::Saved::new(db)));
    let live = Live::new(&[(cfg.claude_projects_dir.clone(), "claude".into())], None, false, &cfg.home_dir, vendor.clone());
    let s = MapState::new(cfg, store, vendor, &WireEnv::new("0.0.0"), Readers::Real, live);
    let page = "wiki:project:atlas-notes/notes";
    // The page's projects (the map's `mentions`), and what its node says
    // the space is about when it isn't the project's.
    let read = |g: &Value| {
        let atlas = items(g.get("nodes"))
            .iter()
            .find(|n| s_of(n, "kind") == Some("project") && s_of(n, "path").is_some_and(|p| std::path::Path::new(p).ends_with("atlas")))
            .cloned()
            .expect("atlas");
        let tied = items(g.get("relations")).iter().any(|r| s_of(r, "a") == Some(page) && s_of(r, "kind") == Some("mentions") && r.get("b") == atlas.get("id"));
        let node = items(g.get("nodes")).iter().find(|n| s_of(n, "id") == Some(page)).cloned().expect("the page");
        (atlas, tied, node.get("spaceAbout").cloned())
    };
    let g = s.refresh_map().await.expect("a map");
    let (atlas, tied, _) = read(&g);
    assert!(!tied, "no marker: by its name, atlas-notes, which no project has");
    let prj = s_of(&atlas, "projectId").expect("atlas's id").to_string();
    let marker = |about: &str, owner: &str, by: &SeedSigner| {
        xenonet_log::space::marker::sign_parts("spc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", about, "Z2VuZXNpcw", owner, true, by).expect("a marker")
    };
    let write = |m: &Value| std::fs::write(space.join("xenolith-space.json"), m.to_string()).expect("the marker");
    let valid = marker(&prj, &format!("person:{WILL}"), &lith);
    write(&valid);
    assert!(read(&s.refresh_map().await.expect("a map")).1, "a valid marker ties the space to atlas by its prj_");
    let mut edited = valid.clone();
    edited["owner"] = json!("person:prs_mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm");
    write(&edited);
    assert!(!read(&s.refresh_map().await.expect("a map")).1, "an edited marker: by its name only");
    write(&marker(&prj, &format!("person:{WILL}"), &agent));
    assert!(!read(&s.refresh_map().await.expect("a map")).1, "signed by a key no grant names: by its name only");
    write(&marker(&prj, "person:prs_mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm", &lith));
    let (_, tied, about) = read(&s.refresh_map().await.expect("a map"));
    assert_eq!((tied, about), (false, Some(json!(prj))), "about atlas, owned by someone else: shown so, tied to nothing");
    s.end();
    clean_up(&home);
}

/// A made-up home with Claude Code's default folder and the folders named,
/// each holding a transcript of `id` for `cwd`, listed by the real
/// listers.
fn two_folders_world(tag: &str, named: &[&str], id: &str) -> (std::path::PathBuf, String, MapConfig) {
    // A home for each call: two tests may give one tag.
    let home = std::env::temp_dir().join(format!("xenonet-state-{tag}-{}-{}", std::process::id(), PORTS.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&home);
    let p = home.join("Projects").join("atlas");
    std::fs::create_dir_all(&p).expect("a project");
    // As a person's home is named, and the folders in it are saved: without
    // the \\?\ that canonicalize puts in front on Windows.
    let home_s = xenonet_os::fs::realpath_native(&home.to_string_lossy()).expect("the home");
    let cwd = std::path::Path::new(&home_s).join("Projects").join("atlas").to_string_lossy().into_owned();
    let line = json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": id, "cwd": cwd, "version": "2.0.1", "timestamp": xenonet_text::time::iso(now_ms() - 60e3), "message": { "role": "user", "content": "Add a health check route" } });
    for folder in named {
        let at = std::path::Path::new(&home_s).join(folder).join("projects").join(cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
        std::fs::create_dir_all(&at).expect("Claude Code's folder");
        std::fs::write(at.join(format!("{id}.jsonl")), xenonet_text::json::stringify(&line, 0) + "\n").expect("a transcript");
    }
    let mut env = process_env();
    env.insert("XENONET_CODEX_BIN".into(), json!("/nonexistent/codex"));
    env.insert("XENONET_CLAUDE_USAGE".into(), json!("off"));
    env.insert("XENONET_CLAUDE_DESKTOP_DIR".into(), json!(home.join("no-desktop").to_string_lossy()));
    env.insert("XENONET_STATE_DIR".into(), json!(home.join(".state").to_string_lossy()));
    env.insert("XENONET_CACHE_DIR".into(), json!(home.join(".cache").to_string_lossy()));
    env.insert("XENONET_WIKI_DIR".into(), json!(home.join("no-wiki").to_string_lossy()));
    env.insert("HOME".into(), json!(home_s));
    for k in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "XENONET_PROJECTS_DIR", "XENONET_READERS", "XENONET_NUMBAT_FILE", "GH_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        env.shift_remove(k);
    }
    xenonet_platforms::install();
    let cfg = MapConfig::new(false, false, env, &home_s, None);
    let paths = named.iter().map(|f| std::path::Path::new(&home_s).join(f).to_string_lossy().into_owned()).collect();
    cfg.name_roots(&std::collections::BTreeMap::from([("claude".to_string(), paths)]));
    (home, home_s, cfg)
}

fn real_state(cfg: MapConfig, store: Saved) -> Arc<MapState> {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let vendor = Vendor::new(dir, Arc::new(Mutex::new(xenonet_schema::drift::DriftLog::default())));
    let live = Live::new(&tailed_dirs(&cfg), None, false, &cfg.home_dir, vendor.clone());
    MapState::new(cfg, store, vendor, &WireEnv::new("0.0.0"), Readers::Real, live)
}

#[tokio::test(flavor = "multi_thread")]
async fn one_session_id_in_two_named_folders_is_refused_a_turn_as_the_listers_find_it() {
    let id = "0190d3e0-0000-7000-8000-00000000bbbb";
    let (home, _, cfg) = two_folders_world("clash", &[".claude-work", ".claude-play"], id);
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    s.refresh_map().await.expect("a map");
    let why = s.session_root(&format!("claude:{id}")).expect_err("a clash").message;
    assert!(why.contains("more than one folder"), "{why}");
    // The same folder read twice, or an id found once, is no clash.
    s.end();
    clean_up(&home);
    let (home, _, cfg) = two_folders_world("noclash", &[".claude-work"], id);
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    s.refresh_map().await.expect("a map");
    assert!(s.session_root(&format!("claude:{id}")).expect("no clash").is_some_and(|r| r.ends_with(".claude-work")));
    s.end();
    clean_up(&home);
}

// Within half a minute: what a task of its own does next.
async fn soon(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let since = std::time::Instant::now();
    while !done().await {
        assert!(since.elapsed() < Duration::from_secs(30), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// A Codex that starts and then hangs on its list holds no other app's
// sessions off the map: its own stay as they were, its source says why, and
// the map is made again once it answers. A change that came after it was
// asked still gets a list of its own.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_hangs_on_its_sessions_holds_up_no_other_app() {
    use std::os::unix::fs::PermissionsExt;
    const CODEX: &str = r#"#!/bin/sh
here=$(dirname "$0")
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"id":%s,"result":{"userAgent":"codex_cli_rs/0.150.0 (Test)"}}\n' "$id" ;;
    *'"method":"thread/list"'*)
      new=
      [ -e "$here/new" ] && new=',{"id":"0190d3e0-0000-7000-8000-00000000eeee","preview":"Add a page","createdAt":1790000200,"updatedAt":1790000300,"cwd":"/w/p","status":"idle","source":"cli"}'
      while [ -e "$here/hang" ]; do sleep 0.05; done
      case "$line" in
        *'"archived":false'*) printf '{"id":%s,"result":{"data":[{"id":"0190d3e0-0000-7000-8000-00000000cccc","preview":"Fix the build","createdAt":1790000000,"updatedAt":1790000100,"cwd":"/w/p","status":"idle","source":"cli"}%s],"nextCursor":null}}\n' "$id" "$new" ;;
        *) printf '{"id":%s,"result":{"data":[],"nextCursor":null}}\n' "$id" ;;
      esac ;;
  esac
done
"#;
    let first = "0190d3e0-0000-7000-8000-00000000bbbb";
    let (home, home_s, mut cfg) = two_folders_world("hangs", &[".claude-work"], first);
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("a folder for Codex");
    std::fs::write(bin.join("codex"), CODEX).expect("the stand-in");
    std::fs::set_permissions(bin.join("codex"), std::fs::Permissions::from_mode(0o755)).expect("runnable");
    cfg.env.insert("XENONET_CODEX_BIN".into(), json!(bin.join("codex").to_string_lossy()));
    cfg.list_within = Duration::from_secs(2);
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    *lock(&s.refresher) = Some(tx);
    let asks = tokio::spawn(refresher(s.me.clone(), rx));
    let codex = || items(Some(&s.sources().expect("the sources"))).iter().find(|x| s_of(x, "name") == Some("codex")).cloned().unwrap_or(Value::Null);
    let answers = || async {
        for _ in 0..300 {
            if codex()["ok"] == true {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("Codex's sessions never came: {}", codex());
    };
    s.refresh_map().await.expect("a map");
    answers().await;
    let on_map = |id: &str| s.node_of(id).is_some();
    assert!(on_map(&format!("claude:{first}")) && on_map("codex:0190d3e0-0000-7000-8000-00000000cccc"));

    std::fs::write(bin.join("hang"), "").expect("Codex hangs");
    let second = "0190d3e0-0000-7000-8000-00000000dddd";
    let projects = std::path::Path::new(&home_s).join(".claude-work").join("projects");
    let folder = std::fs::read_dir(projects).expect("Claude Code's folder").next().expect("its project").expect("its project").path();
    let text = std::fs::read_to_string(folder.join(format!("{first}.jsonl"))).expect("a transcript");
    std::fs::write(folder.join(format!("{second}.jsonl")), text.replace(first, second)).expect("another");
    let t0 = std::time::Instant::now();
    s.refresh_after().await.expect("a map");
    assert!(t0.elapsed() < Duration::from_secs(15), "it didn't wait for Codex's own 20 s: {:?}", t0.elapsed());
    assert!(on_map(&format!("claude:{second}")), "the other app's new session");
    assert!(on_map("codex:0190d3e0-0000-7000-8000-00000000cccc"), "Codex's as it was");
    assert_eq!((codex()["ok"].clone(), codex()["error"].as_str().is_some_and(|e| e.contains("more than 2s"))), (json!(false), true), "{}", codex());

    // A thread started since, whose refresh is still to come when the late
    // list is there: that list doesn't have it, and the refresh does.
    std::fs::write(bin.join("new"), "").expect("a new thread");
    s.refresh_in(Duration::from_secs(2));
    std::fs::remove_file(bin.join("hang")).expect("Codex answers");
    answers().await;
    for _ in 0..200 {
        if on_map("codex:0190d3e0-0000-7000-8000-00000000eeee") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(on_map("codex:0190d3e0-0000-7000-8000-00000000eeee"), "the thread started while the list ran");
    asks.abort();
    s.end();
    clean_up(&home);
}

// A list of Codex's sessions that is late, asked before she took one of its
// folders away, holds that folder's: they don't come back with it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_late_list_brings_back_nothing_of_a_folder_taken_away() {
    use std::os::unix::fs::PermissionsExt;
    // One session in each folder, by the folder's name.
    const CODEX: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$CODEX_HOME" in *-work) n=1 ;; *-play) n=2 ;; *) n=0 ;; esac
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"id":%s,"result":{"userAgent":"codex_cli_rs/0.150.0 (Test)"}}\n' "$id" ;;
    *'"method":"thread/list"'*)
      while [ -e "$here/hang-$n" ]; do sleep 0.05; done
      case "$line" in
        *'"archived":false'*) printf '{"id":%s,"result":{"data":[{"id":"0190d3e0-0000-7000-8000-00000000000%s","preview":"Fix the build","createdAt":1790000000,"updatedAt":1790000100,"cwd":"/w/p","status":"idle","source":"cli"}],"nextCursor":null}}\n' "$id" "$n" ;;
        *) printf '{"id":%s,"result":{"data":[],"nextCursor":null}}\n' "$id" ;;
      esac ;;
  esac
done
"#;
    let (home, home_s, mut cfg) = two_folders_world("late", &[], "0190d3e0-0000-7000-8000-00000000bbbb");
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("a folder for Codex");
    std::fs::write(bin.join("codex"), CODEX).expect("the stand-in");
    std::fs::set_permissions(bin.join("codex"), std::fs::Permissions::from_mode(0o755)).expect("runnable");
    let folder = |f: &str| {
        let at = std::path::Path::new(&home_s).join(f);
        std::fs::create_dir_all(at.join("sessions")).expect("a folder of Codex's");
        at.to_string_lossy().into_owned()
    };
    let (_, work, play) = (folder(".codex"), folder(".codex-work"), folder(".codex-play"));
    cfg.env.insert("XENONET_CODEX_BIN".into(), json!(bin.join("codex").to_string_lossy()));
    cfg.list_within = Duration::from_secs(2);
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    *lock(&s.refresher) = Some(tx);
    let asks = tokio::spawn(refresher(s.me.clone(), rx));
    let ok = || items(Some(&s.sources().expect("the sources"))).iter().any(|x| s_of(x, "name") == Some("codex") && x["ok"] == true);
    let on_map = || [0, 1, 2].map(|n| s.node_of(&format!("codex:0190d3e0-0000-7000-8000-00000000000{n}")).is_some());
    s.set_app_roots(json!("codex"), json!([work, play])).await.expect("named");
    soon("each folder's session", async || on_map() == [true, true, true]).await;

    // The last folder hangs once the one before it was listed.
    std::fs::write(bin.join("hang-2"), "").expect("it hangs");
    s.refresh_after().await.expect("a map");
    assert!(!ok(), "its list is late");
    s.set_app_roots(json!("codex"), json!([play])).await.expect("taken away");
    assert_eq!(on_map(), [true, false, true], "gone, and the rest as it was");
    std::fs::remove_file(bin.join("hang-2")).expect("it answers");
    let since = std::time::Instant::now();
    while !ok() {
        assert!(since.elapsed() < Duration::from_secs(30), "Codex's sessions never came");
        assert!(!on_map()[1], "back while the late list came");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(on_map(), [true, false, true], "the late list isn't taken");
    asks.abort();
    s.end();
    clean_up(&home);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_read_once_its_named_and_no_more_once_its_taken_away() {
    let raw = "0190d3e0-0000-7000-8000-00000000cccc";
    let id = format!("claude:{raw}");
    let (home, home_s, cfg) = two_folders_world("named", &[".claude", ".claude-work", ".claude-play"], raw);
    cfg.name_roots(&std::collections::BTreeMap::new());
    let plain = std::path::PathBuf::from(home_s);
    let at = |f: &str| plain.join(f).to_string_lossy().into_owned();
    let (work, play) = (at(".claude-work"), at(".claude-play"));
    // The session is in her work folder alone, signed in there.
    let file_in = |f: &str| {
        let project = std::fs::read_dir(plain.join(f).join("projects")).expect("the projects").next().expect("one").expect("one").path();
        project.join(format!("{raw}.jsonl"))
    };
    for f in [".claude", ".claude-play"] {
        std::fs::remove_file(file_in(f)).expect("not here");
    }
    let file = file_in(".claude-work");
    std::fs::write(
        plain.join(".claude-work").join(".claude.json"),
        json!({ "oauthAccount": { "accountUuid": "u-work", "organizationUuid": "o-work", "emailAddress": "nova-work@example.com" } }).to_string(),
    )
    .expect("a sign-in");
    let store = crate::runtime::saved::in_memory();
    let s = real_state(cfg, store.clone());
    s.begin().await.expect("started");
    let folders = |v: &Value| {
        let claude = items(v.get("apps")).iter().find(|a| a["app"] == "claude").cloned().expect("claude");
        let named: Vec<String> = items(claude.get("roots")).iter().filter(|r| r["named"] == true).filter_map(|r| r["root"].as_str().map(str::to_string)).collect();
        (named, claude["candidates"].clone())
    };
    let live = |s: &MapState| items(s.live.snapshot().get("sessions")).iter().any(|x| s_of(x, "id") == Some(&id));
    // Proposed, and nothing of it read.
    assert_eq!(folders(&s.app_roots().expect("the folders")), (vec![], json!([play, work])));
    assert!(!s.has(&id) && !live(&s) && s.stats.files(&id).is_empty());

    let named = s.set_app_roots(json!("claude"), json!([work])).await.expect("named");
    assert_eq!(folders(&named), (vec![work.clone()], json!([play])));
    assert_eq!(s.app_roots().expect("the folders"), named);
    // On the map by the time it's answered, with its folder and its account,
    // and its history read but not told as it happens.
    let node = s.node_of(&id).expect("its session");
    assert_eq!(s_of(&node, "root"), Some(work.as_str()));
    assert_eq!(node["ranAs"]["id"], "claude:u-work:o-work", "{node}");
    assert_eq!(s.app_account_roots("claude")[1], (Some(work.clone()), Some("nova-work@example.com".into())));
    assert!(live(&s) && s.stats.files(&id).len() == 1);
    assert!(sent(&s, "activity").iter().all(|a| s_of(a, "sessionId") != Some(&id)));
    soon("search finds it", async || !s.search.search("health check", 30.0).await.expect("a search").is_empty()).await;
    // Its next line is live. (Handed to the watcher, as its folder's watch
    // would say it: until that's up, it isn't heard.)
    let line = |text: &str| {
        xenonet_text::json::stringify(&json!({ "type": "user", "timestamp": xenonet_text::time::iso(now_ms()), "message": { "role": "user", "content": text } }), 0) + "\n"
    };
    let append = |text: &str| std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&file).expect("its transcript"), line(text).as_bytes()).expect("a line");
    append("And a readiness one");
    soon("its line is heard", async || {
        s.live.inject(std::slice::from_ref(&file));
        sent(&s, "activity").iter().any(|a| s_of(a, "sessionId") == Some(&id))
    })
    .await;

    // Taken away for another: gone from all of it, and a line still on its
    // way brings none of it back.
    let other = s.set_app_roots(json!("claude"), json!([play])).await.expect("taken away");
    assert_eq!(folders(&other), (vec![play.clone()], json!([work])));
    let nothing = async || {
        assert!(!s.has(&id) && !live(&s) && s.stats.files(&id).is_empty());
        assert_eq!(s.search.search("health check", 30.0).await, Ok(Vec::new()));
        assert!(items(Some(&s.live.history_since(0.0))).iter().all(|e| s_of(e, "sessionId") != Some(&id)));
    };
    nothing().await;
    assert!(s.app_account_roots("claude").iter().all(|(r, _)| r.as_deref() != Some(&work)), "a turn for it is refused");
    append("One more");
    let len = std::fs::metadata(&file).expect("its transcript").len();
    let late = xenonet_adapter::watch::Lines {
        session: raw.into(),
        agent: None,
        file: file.clone(),
        from: 0,
        to: len,
        read: xenonet_adapter::watch::Read::New,
        lines: vec![line("One more").trim_end().into()],
    };
    s.live.report(xenonet_adapter::watch::Report::Events { app: "claude".into(), events: vec![xenonet_adapter::watch::SessionEvent::Lines(late)] }).await;
    s.live.reconcile("a test").await;
    s.search.index().await;
    s.refresh_after().await.expect("a map");
    nothing().await;

    // Named again, it's read again.
    s.set_app_roots(json!("claude"), json!([play, work])).await.expect("named");
    assert!(s.has(&id) && live(&s));
    assert_eq!(store.app_roots().get("claude"), Some(&vec![play, work]));
    s.end();
    clean_up(&home);
}

// An app makes its transcripts' folder with its first session, which may be
// after she signs in there and names the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_named_before_its_first_session_is_read_once_it_has_one() {
    let raw = "0190d3e0-0000-7000-8000-00000000dddd";
    let id = format!("claude:{raw}");
    let (home, home_s, cfg) = two_folders_world("early", &[".claude-work"], raw);
    cfg.name_roots(&std::collections::BTreeMap::new());
    let work = std::path::Path::new(&home_s).join(".claude-work");
    let aside = home.join("aside");
    std::fs::rename(work.join("projects"), &aside).expect("no session yet");
    std::fs::write(work.join(".claude.json"), "{}").expect("signed in");
    // Not begun, so no watch brings its lines: what the reconcile and the
    // index read is what is told apart here.
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    s.set_app_roots(json!("claude"), json!([work.to_string_lossy()])).await.expect("named");
    assert!(!s.has(&id));
    std::fs::rename(&aside, work.join("projects")).expect("its first session");
    s.live.reconcile("a test").await;
    assert!(items(s.live.snapshot().get("sessions")).iter().any(|x| s_of(x, "id") == Some(&id)));
    s.search.index().await;
    assert_eq!(s.search.search("health check", 30.0).await.expect("a search").len(), 1);
    s.refresh_after().await.expect("a map");
    assert!(s.has(&id));
    s.end();
    clean_up(&home);
}

struct Broken;
impl Lister for Broken {
    fn sessions(&self, _: &dyn xenonet_adapter::reader::VendorCheck) -> Result<Vec<Value>, String> {
        Err("its settings can't be read".into())
    }
    fn transcript(&self, _: &dyn xenonet_adapter::reader::VendorCheck, _: &str, _: Option<&str>, _: f64, _: &dyn Fn() -> Vec<String>) -> Result<Value, String> {
        Err("its settings can't be read".into())
    }
}

// A listing that fails keeps the sessions on the map, but not those of a
// folder she took away.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_taken_away_leaves_the_map_when_the_folder_left_cant_be_listed() {
    let raw = "0190d3e0-0000-7000-8000-00000000eeee";
    let id = format!("claude:{raw}");
    let (home, _, cfg) = two_folders_world("broken", &[".claude-work"], raw);
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    let claude = s.lister("claude").expect("its lister");
    let mut parts = claude.parts();
    parts[0].1 = Arc::new(Broken);
    claude.set(parts);
    s.refresh_map().await.expect("a map");
    assert!(s.has(&id));
    s.set_app_roots(json!("claude"), json!([])).await.expect("taken away");
    assert!(!s.has(&id));
    s.end();
    clean_up(&home);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_named_folder_thats_gone_from_the_disk_can_be_taken_away() {
    let (home, home_s, cfg) = two_folders_world("deleted", &[".claude-work", ".claude-play"], "0190d3e0-0000-7000-8000-00000000abab");
    let at = |f: &str| std::path::Path::new(&home_s).join(f).to_string_lossy().into_owned();
    let (work, play) = (at(".claude-work"), at(".claude-play"));
    let store = crate::runtime::saved::in_memory();
    store.set_app_roots(&std::collections::BTreeMap::from([("claude".to_string(), vec![work.clone(), play.clone()])])).expect("saved");
    let s = real_state(cfg, store.clone());
    for gone in [&work, &play] {
        std::fs::remove_dir_all(gone).expect("deleted");
    }
    // The other one, gone too, holds nothing up; one that isn't there is
    // still not named.
    s.set_app_roots(json!("claude"), json!([play])).await.expect("taken away");
    assert_eq!(store.app_roots().get("claude"), Some(&vec![play.clone()]));
    assert!(s.set_app_roots(json!("claude"), json!([play, work])).await.is_err());
    s.set_app_roots(json!("claude"), json!([])).await.expect("taken away");
    assert!(store.app_roots().is_empty());
    s.end();
    clean_up(&home);
}

// On a busy Mac a watch can take seconds to come up. A run in a cell that
// ended in between, which no watch heard, is still told.
#[tokio::test(flavor = "multi_thread")]
async fn what_changed_before_its_watch_was_up_is_on_the_map() {
    let (home, _, cfg) = two_folders_world("gap", &[".claude"], "0190d3e0-0000-7000-8000-00000000ffff");
    let runs = crate::runtime::cell_runs::dir(&cfg.state_dir);
    let record = |state: &str| {
        std::fs::create_dir_all(runs.join("cell_a")).expect("its folder");
        let r = json!({ "id": "cell_a", "app": "claude", "state": state, "prompt": "Tidy atlas", "at": now_ms() });
        std::fs::write(runs.join("cell_a").join("record.json"), r.to_string()).expect("a record");
    };
    record("running");
    let s = real_state(cfg, crate::runtime::saved::in_memory());
    let state = || s.node_of("claude:cell_a").map(|n| n["cell"]["state"].clone());
    let spec = WatchSpec::tree("cell-runs", &runs, &["*/record.json"]);
    assert!(!changed_since(&spec, &runs, SystemTime::now() + Duration::from_secs(60)), "nothing yet");
    // The system is slow to take the watch, held up here.
    let (go, held) = std::sync::mpsc::channel::<()>();
    let (tx, holding) = std::sync::mpsc::channel();
    let live = s.live.clone();
    let holder = std::thread::spawn(move || {
        let _slow = lock(&live.changes);
        tx.send(()).expect("held");
        let _ = held.recv();
    });
    holding.recv().expect("held");
    s.begin().await.expect("started");
    assert_eq!(state(), Some(json!("running")));
    record("finished");
    go.send(()).expect("let go");
    holder.join().expect("let go");
    let since = std::time::Instant::now();
    while state() != Some(json!("finished")) {
        assert!(since.elapsed() < Duration::from_secs(30), "still {:?}", state());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.end();
    clean_up(&home);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_cannot_say_is_not_a_project_without_a_rule() {
    let (store, fails) = crate::runtime::saved::flaky();
    let w = world_with(store);
    let s = &w.state;
    s.refresh_map().await.expect("a map");
    let path = s
        .all_nodes()
        .into_iter()
        .find(|n| s_of(n, "kind") == Some("project") && s_of(n, "name") == Some("atlas-api"))
        .and_then(|n| s_of(&n, "path").map(str::to_string))
        .expect("atlas-api");
    // The map's way: a project it knows.
    assert!(s.identity_project(&path).is_ok());
    fails.store(true, Ordering::SeqCst);
    let why = s.identity_project(&path).expect_err("the rule can't be read").message;
    assert!(why.contains("rule") && why.contains("unreadable"), "{why}");
    // The store's way: the map isn't built yet.
    {
        let mut g = lock(&s.inner);
        g.map.graph = None;
        g.map.index.clear();
    }
    let why = s.identity_project(&path).expect_err("the rule can't be read").message;
    assert!(why.contains("rule") && why.contains("unreadable"), "{why}");
    fails.store(false, Ordering::SeqCst);
    assert!(s.identity_project(&path).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_folder_below_a_ruled_project_is_placed_by_the_projects_rule() {
    let (store, fails) = crate::runtime::saved::flaky();
    let w = world_with(store);
    let s = &w.state;
    let notes = std::path::Path::new(&w.root).join("notes");
    std::fs::create_dir_all(notes.join("sub")).expect("folders");
    let (notes_s, sub_s) = (notes.to_string_lossy().into_owned(), notes.join("sub").to_string_lossy().into_owned());
    // Outside git the store keeps the folder a session ran in at the
    // subfolder itself, deeper than the project it is in.
    let by_key = s.store.reconcile_checkouts(vec![json!({ "path": notes_s, "why": "folder" }), json!({ "path": sub_s, "why": "session" })], &[]).expect("kept");
    let notes_ch = by_key.get(&path_key(&notes_s).expect("a key")).expect("notes").clone();
    let id = format!("project:{}", notes_ch["id"].as_str().expect("an id"));
    s.store.set_identity_rule(&id, Some(&json!({ "claude": "nova@example.com", "mode": "refuse" })));
    let found = s.identity_project(&format!("{sub_s}/deep")).expect("an answer");
    assert_eq!((found["project"]["id"].as_str(), found["rule"]["claude"].as_str()), (Some(id.as_str()), Some("nova@example.com")), "{found}");
    // And a store that can't say is no answer, not "no rule".
    fails.store(true, Ordering::SeqCst);
    assert!(s.identity_project(&format!("{sub_s}/deep")).is_err());
}

// A drive that went and came back: the folder is away, then something that
// isn't a folder is in its place, then it's back. An empty one is empty.
#[tokio::test(flavor = "multi_thread")]
async fn a_projects_folder_that_cant_be_read_keeps_its_projects() {
    let w = world();
    let s = &w.state;
    let projects = |g: &Value| -> Vec<(String, Value, Value)> {
        let nodes = items(g.get("nodes")).iter().filter(|n| s_of(n, "kind") == Some("project"));
        nodes.map(|n| (s_of(n, "id").unwrap_or_default().to_string(), n["projectId"].clone(), n["confirmed"].clone())).collect()
    };
    let source = |g: &Value| items(g.get("sources")).iter().find(|x| s_of(x, "name") == Some("projects")).cloned().expect("the source");
    let kept = || s.store.kept_checkouts().expect("the checkouts").len();
    let first = s.refresh_map().await.expect("a map");
    let (had, checkouts) = (projects(&first), kept());
    let path = items(first.get("nodes")).iter().find(|n| s_of(n, "name") == Some("atlas-api")).and_then(|n| s_of(n, "path")).expect("atlas-api").to_string();
    let id = s.identity_project(&path).expect("its project")["project"]["id"].clone();
    s.set_identity_rule(id, json!({ "claude": "nova@example.com", "mode": "refuse" })).await.expect("a rule");
    let root = std::path::PathBuf::from(s.projects_dir());
    let away = root.with_extension("away");
    std::fs::rename(&root, &away).expect("away");
    for file in [false, true] {
        if file {
            std::fs::write(&root, "").expect("a file");
        }
        let g = s.refresh_map().await.expect("a map");
        assert_eq!(projects(&g), had);
        let st = source(&g);
        assert!(st["ok"] == false && s_of(&st, "error").is_some_and(|e| e.contains("couldn't read")), "{st}");
        assert_eq!(kept(), checkouts, "none is gone");
        assert_eq!(s.identity_project(&path).expect("its project")["rule"]["mode"], "refuse");
    }
    std::fs::remove_file(&root).expect("the file away");
    std::fs::create_dir(&root).expect("an empty folder");
    let g = s.refresh_map().await.expect("a map");
    assert!(source(&g)["ok"] == true && projects(&g).len() < had.len() && kept() < checkouts, "read, and empty");
    std::fs::remove_dir(&root).expect("the empty one away");
    std::fs::rename(&away, &root).expect("back");
    assert_eq!(projects(&s.refresh_map().await.expect("a map")), had);
}

// The same for one root of two, on a drive: the other's repos are found,
// placed and watched as ever, and what the store holds of the one that's
// out waits for it, over a start of the service too.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_on_a_drive_thats_out_holds_up_no_other_root() {
    let id = "0190d3e0-0000-7000-8000-00000000dddd";
    let (home, home_s, cfg) = two_folders_world("drive", &[".claude"], id);
    let home_at = std::path::PathBuf::from(&home_s);
    let git = |dir: &std::path::Path, args: &[&str]| {
        use xenonet_os::process::Background as _;
        let ran = std::process::Command::new("git").no_window().args(xenonet_demo::GIT).args(args).current_dir(dir).output().expect("git");
        assert!(ran.status.success(), "{ran:?}");
    };
    let repo = |dir: std::path::PathBuf, origin: &str| {
        std::fs::create_dir_all(dir.join("src")).expect("a folder");
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["remote", "add", "origin", origin]);
    };
    let (drive, out) = (home_at.join("drive"), home_at.join("out"));
    for clone in ["ledger", "ledger-copy"] {
        repo(drive.join("work").join(clone), "https://github.com/nova/ledger.git");
    }
    // The root is a link to the drive where one can be made, and a session
    // records the folder it leads to.
    #[cfg(unix)]
    let ext = {
        std::os::unix::fs::symlink(drive.join("work"), home_at.join("ext")).expect("a link");
        home_at.join("ext")
    };
    #[cfg(not(unix))]
    let ext = drive.join("work");
    let ran_in = drive.join("work").join("ledger").join("src").to_string_lossy().into_owned();
    let line = json!({ "type": "user", "uuid": "u2", "parentUuid": null, "sessionId": "0190d3e0-0000-7000-8000-00000000eeee", "cwd": ran_in, "version": "2.0.1", "timestamp": xenonet_text::time::iso(now_ms() - 50e3), "message": { "role": "user", "content": "Close the month" } });
    let at = home_at.join(".claude").join("projects").join("-ledger");
    std::fs::create_dir_all(&at).expect("its folder");
    std::fs::write(at.join("0190d3e0-0000-7000-8000-00000000eeee.jsonl"), xenonet_text::json::stringify(&line, 0) + "\n").expect("a transcript");

    let store = crate::runtime::saved::in_memory();
    store.set_roots(&[ext.to_string_lossy().into_owned()]).expect("named");
    let on_drive = || -> Vec<Value> {
        let all = store.kept_checkouts().expect("the checkouts");
        all.into_iter().filter(|c| s_of(c, "path").is_some_and(|p| std::path::Path::new(p).starts_with(&ext) || std::path::Path::new(p).starts_with(&drive))).collect()
    };
    let source = |g: &Value| items(g.get("sources")).iter().find(|x| s_of(x, "name") == Some("projects")).cloned().expect("the source");
    let watched = |s: &MapState, dir: &std::path::Path| lock(&s.repo_watches).contains_key(&path_key(&dir.to_string_lossy()).expect("a key"));
    let first = real_state(cfg.clone(), store.clone());
    first.refresh_map().await.expect("a map");
    for c in on_drive().iter().filter(|c| c["confirmed"] == false) {
        store.core().confirm_checkout(s_of(c, "id").expect("an id")).expect("confirmed");
    }
    let had = on_drive();
    assert!(had.len() >= 2 && had.iter().all(|c| c["confirmed"] == true && s_of(c, "kind") == Some("repo")), "{had:?}");
    assert!(watched(&first, &ext.join("ledger")));

    std::fs::rename(&drive, &out).expect("out");
    let second = real_state(cfg, store.clone());
    for (s, clone) in [(&first, "one"), (&second, "two")] {
        let dir = home_at.join("Projects").join(clone);
        repo(dir.clone(), &format!("https://github.com/nova/{clone}.git"));
        if clone == "one" {
            s.refresh_map().await.expect("a map");
        } else {
            s.begin().await.expect("started");
        }
        let g = s.graph().expect("a map").expect("made");
        let st = source(&g);
        assert!(st["ok"] == false && s_of(&st, "error").is_some_and(|e| e.contains(&*ext.to_string_lossy())), "{st}");
        assert_eq!(on_drive(), had, "as it was");
        let node = items(g.get("nodes")).iter().find(|n| s_of(n, "name") == Some(clone)).cloned().expect("the new clone");
        assert!(node["confirmed"] == true && node["projectId"].is_string(), "{node}");
        assert!(watched(s, &dir) && !watched(s, &ext.join("ledger")), "what's there");
    }
    first.end();

    // Back, on another branch: watched anew, and read once it is.
    git(&out.join("work").join("ledger"), &["symbolic-ref", "HEAD", "refs/heads/april"]);
    std::fs::rename(&out, &drive).expect("back");
    let g = second.refresh_after().await.expect("a map");
    assert_eq!(source(&g)["ok"], true);
    assert_eq!(on_drive().len(), had.len());
    assert!(on_drive().iter().zip(&had).all(|(is, was)| is["id"] == was["id"] && is["project"] == was["project"] && is["confirmed"] == true));
    assert!(watched(&second, &ext.join("ledger")));
    let key = path_key(&ext.join("ledger").to_string_lossy()).expect("a key");
    let since = std::time::Instant::now();
    while second.repos.status_of(&key).is_none_or(|v| v["branch"] != "april") {
        assert!(since.elapsed() < Duration::from_secs(30), "{:?}", second.repo_status());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    second.end();
    clean_up(&home);
}
