//! What XenoNet reads and writes of Claude Code, held against the real
//! thing: transcripts Claude Code 2.1.357 wrote (tests/fixtures/transcripts,
//! recorded from the CLI over a made-up API, with the paths and prompts
//! changed), and the contract integrations/claude-code/probe.mjs asks of
//! the CLI itself.

#![expect(clippy::unwrap_used, clippy::panic, reason = "a test fails where its helpers unwrap")]

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use xenonet_adapter::apps::app;
use xenonet_adapter::delivery::{CellSettingsPlan, Plan, SandboxFiles, Start};
use xenonet_adapter::reader::{Emit, Unchecked, Where};
use xenonet_claude_code::Adapter;
use xenonet_schema::drift::DriftLog;
use xenonet_schema::vendor::{Checked, VendorReader};
use xenonet_sources::live::telemetry::Telemetry;

const SESSION: &str = "claude:11111111-1111-4111-8111-111111111111";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn contract(name: &str) -> Value {
    let file = repo().join("integrations/claude-code/contract").join(name);
    serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))).unwrap()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transcripts")
}

fn lines(name: &str) -> Vec<Value> {
    std::fs::read_to_string(fixtures().join(name)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn strings(v: &Value) -> BTreeSet<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

/// Reads a transcript as the live tailer does, and gives the kinds of what
/// it told, with when its last line was written.
fn read(t: &mut Telemetry, name: &str, agent: Value) -> (Vec<String>, f64) {
    let file = fixtures().join(name).to_string_lossy().into_owned();
    let mut at = 0.0;
    let mut kinds = Vec::new();
    for raw in lines(name) {
        at = raw.get("timestamp").and_then(Value::as_str).and_then(xenonet_text::time::parse_iso).unwrap_or(at);
        let mut out = Vec::new();
        let place = Where { session_id: SESSION.into(), agent_id: agent.clone(), file: file.clone().into() };
        t.line("claude", &Unchecked, &place, raw, true, at, &mut out).unwrap();
        kinds.extend(out.iter().filter_map(|e| match e {
            Emit::Activity(f) => f.iter().find(|(k, _)| *k == "kind").and_then(|(_, v)| v.as_ref()?.as_str()).map(String::from),
            _ => None,
        }));
    }
    (kinds, at)
}

fn telemetry() -> Telemetry {
    xenonet_adapter::install(vec![Adapter::platform()]);
    Telemetry::new(None, Vec::new())
}

fn snapshot(t: &mut Telemetry, now: f64) -> Value {
    let i = t.find(SESSION).unwrap();
    t.at_mut(i).snapshot(now)
}

#[test]
fn a_turn_the_api_failed_is_over_and_keeps_its_model() {
    let mut t = telemetry();
    let (kinds, at) = read(&mut t, "api-error.jsonl", Value::Null);
    assert_eq!(kinds, ["prompt", "message", "turn-end"]);
    let i = t.find(SESSION).unwrap();
    assert_ne!(t.at(i).status(at + 1000.0), "thinking", "Claude Code has given up: it waits for you");
    let snap = snapshot(&mut t, at + 1000.0);
    assert_eq!(snap["needsYou"]["kind"], "review");
    assert_eq!(snap["needsYou"]["text"], "API Error: 400 mock says no");
    // The reply that says so is Claude Code's own, under a model that is none.
    assert_eq!(contract("transcript.json")["apiError"], json!({ "model": "<synthetic>", "stop_reason": "stop_sequence" }));
    assert_ne!(snap["model"], "<synthetic>");
}

#[test]
fn an_interrupted_turn_after_a_failed_one_after_a_finished_one() {
    let mut t = telemetry();
    let (kinds, at) = read(&mut t, "interrupted.jsonl", Value::Null);
    let turns: Vec<&str> = kinds.iter().map(String::as_str).filter(|k| ["prompt", "turn-end"].contains(k)).collect();
    assert_eq!(turns, ["prompt", "turn-end", "prompt", "turn-end", "prompt", "turn-end"], "{kinds:?}");
    let snap = snapshot(&mut t, at + 1000.0);
    // You stopped the last one, so it asks nothing of you.
    assert_eq!(snap["needsYou"], Value::Null);
    assert_eq!(snap["model"], "claude-opus-5-6");
}

#[test]
fn tools_a_subagent_a_resumed_turn_and_a_compaction() {
    let mut t = telemetry();
    let (kinds, at) = read(&mut t, "tools-and-compact.jsonl", Value::Null);
    let count = |k: &str| kinds.iter().filter(|x| *x == k).count();
    // Two prompts of yours: neither /compact nor what it left is one.
    assert_eq!((count("prompt"), count("turn-end")), (2, 2), "{kinds:?}");
    // One the permission tool refused, and one that failed.
    assert_eq!(count("tool-error"), 2, "{kinds:?}");
    let snap = snapshot(&mut t, at);
    // Nine replies of 11 fresh, 5 written, 7 read and 3 out, each once.
    assert_eq!(snap["tokens"]["processed"], 9 * 26);

    let (kinds, _) = read(&mut t, "agent-ac876e399473c2f09.jsonl", "ac876e399473c2f09".into());
    assert_eq!((kinds.first().map(String::as_str), kinds.last().map(String::as_str)), (Some("subagent-start"), Some("subagent-stop")), "{kinds:?}");
}

#[test]
fn a_copy_of_a_session_counts_only_what_it_asked_for() {
    let mut t = telemetry();
    let (_, at) = read(&mut t, "fork.jsonl", Value::Null);
    assert_eq!(lines("fork.jsonl").iter().filter(|l| l["type"] == "assistant").count(), 10, "nine of them its original's");
    let snap = snapshot(&mut t, at);
    assert_eq!((&snap["tokens"]["processed"], &snap["context"]["used"]), (&json!(26), &json!(26)));
    assert_eq!(contract("transcript.json")["copied"], json!(true), "a copied reply still names the session that asked for it");
}

#[test]
fn a_background_task_that_ends_puts_the_session_to_work() {
    let mut t = telemetry();
    let all = lines("task-notification.jsonl");
    let mut working = Vec::new();
    for raw in all {
        let at = raw.get("timestamp").and_then(Value::as_str).and_then(xenonet_text::time::parse_iso).unwrap_or(1.0);
        let origin = raw.get("turnOrigin").and_then(Value::as_str).map(str::to_string);
        let place = Where { session_id: SESSION.into(), agent_id: Value::Null, file: Value::Null };
        t.line("claude", &Unchecked, &place, raw, true, at, &mut Vec::new()).unwrap();
        if let Some(origin) = origin {
            let i = t.find(SESSION).unwrap();
            working.push((origin, t.at(i).status(at)));
        }
    }
    let i = t.find(SESSION).unwrap();
    assert_eq!(working, [("sdk".into(), "thinking"), ("task_notification".into(), "thinking"), ("task_notification".into(), "thinking")]);
    assert_eq!(t.at_mut(i).snapshot(1.0)["turnStartedAt"], Value::Null, "the last of them is over");
    assert!(strings(&contract("transcript.json")["fields"]["user"]).contains("turnOrigin"));
}

#[test]
fn real_transcripts_fit_the_vendor_schema() {
    let mut reader = VendorReader::new("anthropic/claude-code/transcript-line", repo().join("schemas"), None);
    let mut log = DriftLog::new(100);
    for name in ["tools-and-compact.jsonl", "agent-ac876e399473c2f09.jsonl", "api-error.jsonl", "interrupted.jsonl", "task-notification.jsonl", "fork.jsonl"] {
        for raw in lines(name) {
            let version = raw.get("version").and_then(Value::as_str).unwrap_or("2.1.357").to_string();
            assert_eq!(reader.inspect(&raw, Some(&version), None, &mut log, 1.0), Checked::Same, "{name}: {raw}");
        }
    }
    assert_eq!(log.list(), Vec::<Value>::new());
}

#[test]
fn every_hook_connect_adds_is_one_claude_code_knows() {
    let known = strings(&contract("hooks.json")["events"]);
    for (event, _) in &app("claude").unwrap().connect.as_ref().unwrap().events {
        assert!(known.contains(event), "{event}");
    }
    // SessionStart takes a command, which is why connect gives it one.
    let http = &contract("hooks.json")["overHttp"];
    assert_eq!(http.get("SessionStart"), None);
    for event in ["PreToolUse", "PostToolUse"] {
        let fields = strings(&http[event]);
        for f in ["session_id", "cwd", "permission_mode", "tool_name", "tool_input"] {
            assert!(fields.contains(f), "{event}'s {f}");
        }
    }
    assert!(strings(&http["Stop"]).contains("stop_hook_active"));
}

#[test]
fn the_plugin_has_the_hooks_connect_adds() {
    let plugin: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("plugins/xenonet/hooks/hooks.json")).unwrap()).unwrap();
    let theirs: Vec<(String, Option<String>)> =
        plugin["hooks"].as_object().unwrap().iter().map(|(e, groups)| (e.clone(), groups[0].get("matcher").and_then(Value::as_str).map(str::to_string))).collect();
    assert_eq!(theirs, app("claude").unwrap().connect.as_ref().unwrap().events);
}

// The keys of a settings value as `claude doctor` names them, down to the
// first that holds no object.
fn keys(v: &Value, at: &str, out: &mut BTreeSet<String>) {
    for (k, v) in v.as_object().into_iter().flatten() {
        let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
        match v {
            Value::Object(_) => keys(v, &path, out),
            Value::Array(a) if k == "envVars" => a.iter().for_each(|e| keys(e, &format!("{path}.0"), out)),
            _ => {
                out.insert(path);
            }
        }
    }
}

fn plan(domains: &[String]) -> Plan<'_> {
    Plan { folder: "/w/atlas", home: "/home/nova", domains, port: "47840", bin: "/x/xenonet", temp: Some("/tmp/xenonet-run-1"), reads: &[], guarded: true, imports: &[] }
}

// Claude Code passes over a settings key it doesn't know without a word, so
// a sandbox key it renamed would leave a run without that limit.
#[test]
fn every_sandbox_setting_written_is_one_claude_code_knows() {
    let known: BTreeSet<String> = contract("settings.json").as_object().unwrap().keys().cloned().collect();
    let ways = xenonet_claude_code::sandbox::ways();
    let domains = ["example.com".to_string()];
    let (run, _) = ways.files.unwrap()(&plan(&domains), None, "xenonet");
    let cell = xenonet_claude_code::sandbox::cell_settings(&CellSettingsPlan {
        folder: "/w/atlas",
        home: "/home/nova",
        temp: "/tmp/x",
        domains: &domains,
        git_is_folder: true,
        path: "/usr/bin",
        chatgpt: false,
    });
    for mut settings in [run, cell] {
        settings.as_object_mut().unwrap().remove("hooks");
        let mut written = BTreeSet::new();
        keys(&settings, "", &mut written);
        let unknown: Vec<&String> = written.difference(&known).collect();
        assert!(!written.is_empty() && unknown.is_empty(), "{unknown:?}");
    }
}

// A run placed by an account must not sign in some other way.
#[test]
fn every_provider_switch_is_taken_from_a_placed_run() {
    let vars = Adapter::platform().sign_in_vars();
    for provider in ["BEDROCK", "VERTEX", "FOUNDRY", "MANTLE", "ANTHROPIC_AWS"] {
        assert!(vars.contains(&format!("CLAUDE_CODE_USE_{provider}").as_str()), "{provider}");
    }
}

#[test]
fn every_flag_and_mode_passed_is_one_claude_code_takes() {
    let cli = contract("cli.json");
    let ways = Adapter::platform().delivery().unwrap();
    let turn = ways.sandbox.unwrap().turn;
    let mut passed: Vec<String> = Vec::new();
    passed.extend(ways.start.unwrap()(&Start { id: "i", cwd: "/w/atlas", settings: Some("s"), mode: Some("plan"), server: "xenonet", prompt_file: None }).1);
    passed.extend(ways.resume.unwrap()("i", Some("s")).1);
    passed.extend(ways.fork.unwrap()("i", Some("s")).1);
    passed.extend(ways.permission_tool.unwrap()("xenonet"));
    passed.extend(ways.channel_command.unwrap()("xenonet").split(' ').map(str::to_string));
    passed.extend(Adapter::platform().refuse_args());
    let files = SandboxFiles { plan: plan(&[]), settings: "s", mcp: "m", server: "xenonet", not_own: true };
    let confined = turn(&files, vec!["-p".into()]);
    let mode = confined.iter().position(|a| a == "--permission-mode").map(|i| confined[i + 1].as_str());
    // The mode that asks. It is "manual" in the list Claude Code gives, which
    // still takes the older name and reports it in a session's first event.
    assert_eq!((mode, &cli["defaultMode"]), (Some("default"), &json!("default")));
    assert!(strings(&cli["permissionModes"]).contains("plan"));
    passed.extend(confined);
    for flag in passed.iter().filter(|a| a.starts_with('-')).map(|a| a.split('=').next().unwrap()) {
        assert_eq!(cli["flags"][flag], json!(true), "{flag}");
    }
}
