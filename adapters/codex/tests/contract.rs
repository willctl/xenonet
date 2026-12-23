//! XenoNet's code held against what Codex is, as `integrations/codex`
//! records it from the real command (`node scripts/integrations.mjs probe
//! codex`): a flag, a method, an item or a field that Codex renames fails
//! here, by name, once the snapshots are recorded again. The rollouts are
//! two of Codex 0.180.0's own, with their ids, paths and instructions made
//! up: a headless run that ran a command, made a file, moved it, called an
//! MCP tool and gave a subagent work, and the subagent's.
#![allow(clippy::unwrap_used, reason = "a test's own snapshots and samples")]

use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use xenonet_adapter::delivery::{Plan, SandboxFiles, Start};
use xenonet_adapter::reader::{Emit, Tailed, Unchecked, Where};
use xenonet_adapter::Platform;
use xenonet_codex::reader::{app_server, rollout_id, rollouts, threads, Reader};
use xenonet_sources::live::telemetry::Telemetry;

macro_rules! contract {
    ($name:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!("../../../integrations/codex/contract/", $name))).unwrap()
    };
}

const ROLLOUT: &str = include_str!("fixtures/0.180.0/rollout.jsonl");
const SUBAGENT: &str = include_str!("fixtures/0.180.0/subagent.jsonl");
const APP_SERVER: &str = include_str!("fixtures/0.180.0/app-server.json");
const PARENT_ID: &str = "0190d3e0-0000-7000-8000-000000000001";
const CHILD_ID: &str = "0190d3e0-0000-7000-8000-000000000002";

fn platform() -> std::sync::Arc<dyn Platform> {
    xenonet_codex::Adapter::platform()
}

fn strings(v: &Value) -> BTreeSet<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

fn lines(text: &str) -> Vec<Value> {
    text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

// ---------- the command ----------

// Every flag of a turn's arguments is one its command has.
fn has_flags(args: &[String]) {
    let cli = contract!("cli.json");
    let mut command = "codex".to_string();
    for (i, a) in args.iter().enumerate() {
        if (i == 0 && a == "exec") || (command == "codex exec" && a == "resume") {
            command = format!("{command} {a}");
            continue;
        }
        let long = match a.as_str() {
            "-C" => "--cd",
            "-c" => "--config",
            "-s" => "--sandbox",
            "-a" => "--ask-for-approval",
            "-m" => "--model",
            f if f.starts_with("--") => f,
            _ => continue,
        };
        assert_eq!(cli["commands"][&command][long], true, "{command} {long}");
    }
}

#[test]
fn the_flags_xenonet_passes_are_ones_codex_has() {
    let p = platform();
    let ways = p.delivery().unwrap();
    let start = (ways.start.unwrap())(&Start { id: PARENT_ID, cwd: "/w/atlas", mode: None, settings: None, server: "xenonet", prompt_file: None }).1;
    let resume = (ways.resume.unwrap())(PARENT_ID, None).1;
    let turn = ways.sandbox.unwrap().turn;
    let files = || SandboxFiles {
        plan: Plan { folder: "/w/atlas", home: "/h", domains: &[], port: "47840", bin: "/x/xenonet", temp: None, reads: &[], guarded: false, imports: &[] },
        settings: "",
        mcp: "",
        server: "xenonet",
        not_own: false,
    };
    for args in [turn(&files(), start.clone()), turn(&files(), resume.clone()), start, resume] {
        has_flags(&args);
    }
    has_flags(&p.ask(&xenonet_adapter::platform::Ask { model: Some("m"), dir: "/d", sources: &["/x".into()], prompt: "Read" }).unwrap().1);
}

#[test]
fn what_a_cells_settings_turn_off_is_still_there_to_turn_off() {
    let cli = contract!("cli.json");
    let plan = xenonet_adapter::delivery::CellSettingsPlan { folder: "/w", home: "/h", temp: "/t", domains: &[], git_is_folder: true, path: "/bin", chatgpt: false };
    for feature in xenonet_codex::sandbox::cell_settings(&plan)["features"].as_object().unwrap().keys() {
        let stage = cli["features"][feature].as_str().unwrap_or("never probed");
        assert!(stage != "gone" && !stage.starts_with("removed") && stage != "never probed", "{feature}: {stage}");
    }
}

// ---------- the app-server ----------

#[test]
fn the_app_servers_methods_take_and_answer_what_the_client_uses() {
    let c = contract!("app-server.json");
    let has = |at: &Value, fields: &[&str]| {
        for f in fields {
            assert!(at.get(*f).or_else(|| at.get(format!("{f}?"))).is_some(), "{f}: {at}");
        }
    };
    has(&c["methods"]["initialize"], &["clientInfo", "capabilities"]);
    has(&c["methods"]["thread/list"], &["archived", "limit", "cursor", "sourceKinds", "useStateDbOnly"]);
    has(&c["methods"]["thread/items/list"], &["threadId", "limit", "cursor", "sortDirection"]);
    has(&c["methods"]["thread/name/set"], &["threadId", "name"]);
    has(&c["threadList"], &["data", "nextCursor"]);
    has(&c["itemsList"], &["data", "nextCursor"]);
    has(&c["entry"], &["item", "startedAtMs", "completedAtMs"]);
    has(
        &c["thread"],
        &[
            "id",
            "name",
            "preview",
            "cwd",
            "createdAt",
            "updatedAt",
            "recencyAt",
            "status",
            "model",
            "modelProvider",
            "reasoningEffort",
            "gitInfo",
            "source",
            "originator",
            "projectId",
            "parentThreadId",
            "forkedFromId",
            "agentNickname",
            "path",
        ],
    );
    // Every kind of thread is asked for: one left out would be missing from the map.
    let mut asked: BTreeSet<String> = app_server::SOURCE_KINDS.iter().map(ToString::to_string).collect();
    asked.insert("unknown".into());
    assert_eq!(asked, strings(&c["sourceKinds"]), "`unknown` is what a newer Codex wrote, and isn't asked for");
}

#[test]
fn every_kind_of_item_has_its_place_in_the_console() {
    // The kinds shown as themselves, and those shown as what they are: a
    // name and their JSON. A new kind lands here, to be looked at.
    let shown =
        ["agentMessage", "commandExecution", "contextCompaction", "dynamicToolCall", "fileChange", "hookPrompt", "mcpToolCall", "plan", "reasoning", "userMessage", "webSearch"];
    let as_json = ["collabAgentToolCall", "enteredReviewMode", "exitedReviewMode", "functionCallOutput", "imageGeneration", "imageView", "sleep", "subAgentActivity"];
    let kinds: BTreeSet<String> = contract!("app-server.json")["items"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(kinds, shown.iter().chain(&as_json).map(ToString::to_string).collect());
    for (kinds, own) in [(&shown[..], true), (&as_json[..], false)] {
        for kind in kinds {
            let e = threads::normalize_item(Some(&json!({ "item": { "id": "i", "type": kind } }))).unwrap();
            let e = xenonet_sources::record::obj_json(&e);
            assert_eq!(!(e["role"] == "system" && e["title"] == *kind), own, "{kind}");
        }
    }
}

// ---------- hooks ----------

#[test]
fn the_hooks_xenonet_connects_say_what_it_reads() {
    let c = contract!("hooks.json");
    let p = platform();
    let connected: BTreeSet<String> = p.app().connect.as_ref().unwrap().events.iter().map(|e| e.0.clone()).collect();
    assert_eq!(connected, strings(&c["connected"]));
    let known: BTreeSet<String> = strings(&contract!("app-server.json")["hookEvents"]);
    for event in &connected {
        let camel = format!("{}{}", event[..1].to_lowercase(), &event[1..]);
        assert!(known.contains(&camel), "{event}");
        for field in ["session_id", "cwd", "hook_event_name", "transcript_path"] {
            assert_eq!(c["fields"][event][field], "string", "{event}'s {field}");
        }
    }
    assert_eq!((&c["fields"]["PreToolUse"]["tool_name"], &c["fields"]["PreToolUse"]["tool_input"]), (&json!("string"), &json!("object")));
    assert_eq!(c["fields"]["Stop"]["stop_hook_active"], "boolean");
    // Which thread a call of the MCP server comes from.
    assert!(strings(&c["mcpMeta"]).contains("threadId"));
}

// ---------- rollouts ----------

#[test]
fn a_rollouts_name_ends_with_its_thread() {
    let name = contract!("run.json")["rolloutName"].as_str().unwrap().replace("<thread>", PARENT_ID);
    assert_eq!(rollout_id(&format!("/h/.codex/sessions/{name}")).as_deref(), Some(PARENT_ID));
}

#[test]
fn the_samples_are_what_the_snapshot_says() {
    let kinds: BTreeSet<String> = contract!("rollout.json").as_object().unwrap().keys().cloned().collect();
    for l in lines(ROLLOUT).iter().chain(&lines(SUBAGENT)) {
        let parts = [l["type"].as_str(), l["payload"]["type"].as_str(), l["payload"]["item"]["type"].as_str()];
        let kind = parts.into_iter().flatten().collect::<Vec<_>>().join(" › ");
        assert!(kinds.contains(&kind), "{kind}");
    }
}

// A rollout read as it's written, by the live tailer.
fn live(id: &str, text: &str) -> (Value, Vec<Map<String, Value>>) {
    const NOW: f64 = 1_798_046_900_000.0;
    let mut t = Telemetry::new(None, Vec::new());
    let mut out = Vec::new();
    let at = Where { session_id: format!("codex:{id}"), agent_id: Value::Null, file: Value::Null };
    let mut reader = Reader::new();
    for raw in lines(text) {
        reader.line(&mut t, &Unchecked, &at, raw, true, NOW, &mut out).unwrap();
    }
    let activity = out.into_iter().filter_map(|e| match e {
        Emit::Activity(f) => Some(f.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()),
        _ => None,
    });
    let activity = activity.collect();
    let i = t.find(&at.session_id).unwrap();
    (t.at_mut(i).snapshot(NOW), activity)
}

fn told(activity: &[Map<String, Value>], kind: &str) -> usize {
    activity.iter().filter(|a| a["kind"] == kind).count()
}

#[test]
fn a_run_reads_as_it_went() {
    let (s, activity) = live(PARENT_ID, ROLLOUT);
    assert_eq!((s["model"].as_str(), s["turnStartedAt"].is_null()), (Some("gpt-5.5"), true));
    assert_eq!((told(&activity, "prompt"), told(&activity, "turn-end"), told(&activity, "tool-error")), (1, 1, 0));
    assert!(s["lastMessage"].to_string().contains("Done."), "{}", s["lastMessage"]);
    let files: Vec<&str> = s["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(files.iter().collect::<BTreeSet<_>>(), ["/w/atlas/made.txt", "/w/atlas/moved.txt"].iter().collect(), "the one it moved in both places, each once and in full");
    assert_eq!(s["mcp"][0]["server"], "xenonet");
    // The one subagent it gave work, done; and none for the wait on it,
    // whose item names no thread.
    let subs = s["subagents"].as_array().unwrap();
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_eq!((subs[0]["id"].as_str(), subs[0]["label"].as_str(), subs[0]["done"].as_bool()), (Some(CHILD_ID), Some("/root/helper"), Some(true)));
    assert_eq!((told(&activity, "subagent-start"), told(&activity, "subagent-stop")), (1, 1));
}

#[test]
fn a_subagents_rollout_is_read_from_where_its_own_history_begins() {
    let copied = lines(SUBAGENT).iter().filter(|l| l["payload"]["name"] == "apply_patch").count();
    assert_eq!(copied, 2, "its parent's patches are in it");
    let (s, activity) = live(CHILD_ID, SUBAGENT);
    assert_eq!(s["files"], json!([]), "and aren't its own");
    assert_eq!((told(&activity, "turn-start"), told(&activity, "turn-end")), (1, 1), "nor is its parent's turn");
    assert!(s["lastMessage"].to_string().contains("Done."));
}

#[test]
fn a_rollout_shown_in_the_console_has_the_runs_items_in_order() {
    let mut r = rollouts::RolloutEntries::default();
    for l in lines(ROLLOUT) {
        r.add(l).unwrap();
    }
    let kinds: Vec<Value> = r.list().iter().map(|e| xenonet_sources::record::obj_json(e)["kind"].clone()).filter(|k| k != "Reasoning").collect();
    assert_eq!(
        kinds,
        ["UserMessage", "CommandExecution", "FileChange", "FileChange", "McpToolCall", "SubAgentActivity", "SubAgentActivity", "CollabAgentToolCall", "WebSearch", "AgentMessage"]
    );
}

#[test]
fn the_state_databases_columns_are_the_ones_read() {
    let c = contract!("state-db.json");
    let names: Vec<&String> = c.as_object().unwrap().keys().collect();
    assert_eq!(names, [&format!("state_{}.sqlite", xenonet_codex::reader::state_db::STATE_DB)], "a database of another number needs a look");
    let tables = &c[names[0]];
    assert!(strings(&tables["projects"]).is_superset(&["id", "name"].map(String::from).into()));
    assert!(strings(&tables["project_roots"]).is_superset(&["project_id", "path", "position"].map(String::from).into()));
}

// ---------- the schemas the reader checks against ----------

#[test]
fn what_codex_writes_and_answers_fits_the_schemas_without_drift() {
    use std::sync::{Arc, Mutex};
    use xenonet_schema::{drift::DriftLog, vendor::Readers};
    let drift = Arc::new(Mutex::new(DriftLog::new(100)));
    let readers = Readers::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas"), drift.clone());
    let reader = Reader::new();
    for l in lines(ROLLOUT).iter().chain(&lines(SUBAGENT)) {
        let _ = readers.check("openai/codex/rollout-line", l, Some("0.180.0"), Some(&reader.kind_of(l)), 0.0);
    }
    let answers: Value = serde_json::from_str(APP_SERVER).unwrap();
    for (method, answer) in answers.as_object().unwrap() {
        let _ = readers.check("openai/codex/app-server", &json!({ method.as_str(): answer }), Some("0.180.0"), None, 0.0);
    }
    assert_eq!(drift.lock().unwrap().list(), Vec::<Value>::new());
}

#[test]
fn the_app_servers_answers_read_as_the_run_they_are_of() {
    let answers: Value = serde_json::from_str(APP_SERVER).unwrap();
    let listed = threads::thread_to_session(Some(&answers["thread/list"]["data"][0]), false).unwrap();
    let s = xenonet_sources::record::obj_json(&listed);
    assert_eq!((&s["id"], &s["cwd"], &s["title"]), (&json!(format!("codex:{PARENT_ID}")), &json!("/w/atlas"), &json!("Make a file")));
    assert_eq!((&s["background"], &s["status"], &s["model"]), (&json!(true), &json!("notLoaded"), &json!("gpt-5.5")));
    let items = threads::normalize_items(answers["thread/items/list"].get("data")).unwrap();
    // The same run, item for item, from the app-server and from its rollout.
    let of = |list: &[xenonet_sources::record::Obj]| -> Vec<(Value, Value, Value)> {
        list.iter().map(xenonet_sources::record::obj_json).map(|e| (e["role"].clone(), e["text"].clone(), e["id"].clone())).filter(|e| e.0 != "system").collect()
    };
    let mut r = rollouts::RolloutEntries::default();
    for l in lines(ROLLOUT) {
        r.add(l).unwrap();
    }
    let (server, rollout) = (of(&items), of(r.list()));
    assert_eq!(server.iter().map(|e| (&e.0, &e.2)).collect::<Vec<_>>(), rollout.iter().map(|e| (&e.0, &e.2)).collect::<Vec<_>>());
}
