//! What this adapter depends on of Grok Build, held against the real
//! thing: the contract its probe records (integrations/grok-build), and the
//! files and output of real runs, their names and paths made up
//! (tests/fixtures/1.0.116). A Grok Build that changes one of them fails
//! the test that names it.
#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use xenonet_adapter::delivery::{Finish, Start};
use xenonet_adapter::reader::{Unchecked, Where};
use xenonet_grok_build::reader::listing::list_sessions;
use xenonet_grok_build::Adapter;
use xenonet_sources::live::telemetry::Telemetry;

const MAIN: &str = "0190d3e0-0000-7000-8000-000000000001";
const CHILD: &str = "0190d3e0-0000-7000-8000-000000000003";

fn here(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn text(path: &str) -> String {
    std::fs::read_to_string(here(path)).expect(path)
}

fn contract(name: &str) -> Value {
    serde_json::from_str(&text(&format!("../../integrations/grok-build/contract/{name}.json"))).unwrap()
}

fn has(list: &Value, word: &str) -> bool {
    list.as_array().unwrap().iter().any(|v| v == word)
}

#[test]
fn every_argument_xenonet_gives_grok_is_one_it_takes() {
    let cli = contract("cli");
    let ways = Adapter::platform().delivery().unwrap();
    let (_, resume) = ways.resume.unwrap()("an-id", None);
    for mode in [None, Some("manual"), Some("plan"), Some("acceptEdits"), Some("auto"), Some("dontAsk")] {
        let (_, start) = ways.start.unwrap()(&Start { id: "an-id", cwd: "/w", mode, settings: None, server: "xenonet", prompt_file: Some("/p.txt") });
        for args in [&resume, &start] {
            for (i, a) in args.iter().enumerate().filter(|(_, a)| a.starts_with('-')) {
                let long = match a.as_str() {
                    "-r" => "--resume",
                    "-s" => "--session-id",
                    a => a,
                };
                assert_eq!(cli["flags"][long], json!(true), "{a}");
                match long {
                    "--output-format" => assert!(has(&cli["outputFormats"], &args[i + 1]), "{args:?}"),
                    "--permission-mode" => assert!(has(&cli["permissionModes"], &args[i + 1]), "{args:?}"),
                    _ => {}
                }
            }
        }
    }
    let acp = Adapter::platform().app().acp.clone().unwrap();
    assert_eq!(acp.args, ["agent", "--no-leader", "stdio"]);
    assert_eq!(cli["agent"], json!({ "stdio": true, "--no-leader": true }));
}

#[test]
fn the_programs_its_installers_leave_are_grok() {
    let rules = Adapter::platform().processes().unwrap();
    // npm's package runs the copy beside its bin entry, and its install
    // script puts grok-<version> in Grok's home, wherever that is.
    let is = |p: &str| (rules.program)(p, p.rsplit('/').next().unwrap());
    for p in [
        "/usr/lib/node_modules/@xai-official/grok/bin/grok-native",
        "/srv/grok-home/bin/grok-1.0.116",
        "C:/grok-home/bin/grok-1.0.116.exe",
        "/home/ada/.grok/downloads/grok-linux-x86_64",
    ] {
        assert!(is(p), "{p}");
    }
    for p in ["/usr/bin/grok-1", "/usr/bin/grok-nativeish", "/usr/bin/my-grok-1.0.116", "/usr/bin/agent"] {
        assert!(!is(p), "{p}");
    }
}

#[test]
fn grok_reads_the_hooks_and_server_xenonet_writes_and_sends_what_it_reads() {
    let (read, sent) = (contract("connect"), contract("hooks"));
    // The event in snake case, as Grok lists it.
    let snake = |e: &str| {
        e.chars()
            .enumerate()
            .map(|(i, c)| if c.is_ascii_uppercase() && i > 0 { format!("_{}", c.to_ascii_lowercase()) } else { c.to_ascii_lowercase().to_string() })
            .collect::<String>()
    };
    for (event, matcher) in xenonet_adapter::apps::hook_events("grok") {
        assert!(read["hooks"].as_array().unwrap().iter().any(|h| h["event"] == snake(event) && h["matcher"] == json!(matcher)), "{event}");
    }
    assert_eq!(read["mcpServers"], json!([{ "name": "xenonet", "transport": "stdio", "source": "configToml" }]));
    assert!(has(&read["mcpEnvironment"], "GROK_SESSION_ID"), "how the MCP server knows its session");
    for (event, fields) in sent.as_object().unwrap() {
        for f in ["hookEventName", "hook_event_name", "sessionId", "permissionMode"] {
            assert_eq!(fields[f], "string", "{event}'s {f}");
        }
    }
    for event in ["PreToolUse", "PostToolUse"] {
        assert_eq!((&sent[event]["toolName"], &sent[event]["toolInput"]), (&json!("string"), &json!("object")), "{event}");
    }
    assert_eq!((&sent["Stop"]["reason"], &sent["Stop"]["stopHookActive"]), (&json!("string"), &json!("boolean")));
    // A subagent's events come under its own id and name its type.
    let sub = contract("subagent");
    assert_eq!((&sub["allNameItsType"], has(&sub["hookEventsUnderItsOwnId"], "UserPromptSubmit")), (&json!(true), true));
}

#[test]
fn what_a_run_prints_says_its_session_and_how_it_ended() {
    let ways = Adapter::platform().delivery().unwrap();
    let run = |name: &str| text(&format!("tests/fixtures/1.0.116/runs/{name}.jsonl"));
    let of = |log: &str| (ways.session_of.unwrap()(log).is_some(), ways.finish.unwrap()(log), ways.reported.unwrap()(log));
    let sent = of(&run("send"));
    assert_eq!(sent, (true, Some(Finish { text: "All done.".into(), error: false, denied: vec![] }), true), "it called xenonet__send through use_tool");
    let denied = of(&run("deny"));
    assert_eq!(denied, (true, Some(Finish { text: "Working on it.".into(), error: false, denied: vec!["search_replace".into()] }), false));
    let (_, failed, _) = of(&run("fail"));
    let failed = failed.unwrap();
    assert!(failed.error && failed.denied.is_empty() && failed.text.contains("made-up failure"), "{failed:?}");
    // Mid-run the session is known and nothing has ended.
    let first = run("send").lines().next().unwrap().to_string();
    assert_eq!((of(&first).0, of(&first).1), (true, None));
    // Another MCP server's send isn't XenoNet's.
    assert!(!of(&run("send").replace("xenonet__send", "mail__send")).2);
}

// The real run's files where Grok keeps them, under a home of their own.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let home = std::env::temp_dir().join(format!("xenonet-grok-contract-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let group = home.join("sessions").join("%2Fhome%2Fada%2Fatlas");
        for (from, id) in [("main", MAIN), ("child", CHILD)] {
            let to = group.join(id);
            std::fs::create_dir_all(&to).unwrap();
            for f in ["updates.jsonl", "summary.json", "usage.json", "signals.json"] {
                std::fs::write(to.join(f), text(&format!("tests/fixtures/1.0.116/{from}/{f}"))).unwrap();
            }
        }
        let meta = group.join(MAIN).join("subagents").join(CHILD);
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(meta.join("meta.json"), text("tests/fixtures/1.0.116/main/subagents/child/meta.json")).unwrap();
        Home(home)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_real_session_and_its_subagent_are_listed() {
    let home = Home::new("list");
    let list = list_sessions(&home.0.to_string_lossy(), &mut |_, raw| Some(raw));
    let of = |id: &str| list.iter().find(|s| s["rawId"] == id).unwrap();
    let (main, child) = (of(MAIN), of(CHILD));
    assert_eq!((&main["cwd"], &main["background"], &main["model"], &main["parentId"]), (&json!("/home/ada/atlas"), &json!(true), &json!("mock"), &Value::Null));
    assert_eq!((&child["parentId"], &child["parentKind"], &child["agentKind"]), (&json!(format!("grok:{MAIN}")), &json!("subagent"), &json!("explore")));
}

#[test]
fn a_real_sessions_lines_are_its_context_its_turn_and_its_tokens_once() {
    xenonet_adapter::install(vec![Adapter::platform()]);
    let home = Home::new("live");
    let mut t = Telemetry::new(None, Vec::new());
    let mut read = |id: &str, upto: Option<&str>| {
        let file = home.0.join("sessions").join("%2Fhome%2Fada%2Fatlas").join(id).join("updates.jsonl");
        let at = Where { session_id: format!("grok:{id}"), agent_id: Value::Null, file: Value::String(file.to_string_lossy().into_owned()) };
        let mut out = Vec::new();
        for l in std::fs::read_to_string(&file).unwrap().lines() {
            let raw: Value = serde_json::from_str(l).unwrap();
            if upto.is_some_and(|k| raw["params"]["update"]["sessionUpdate"] == k) {
                break;
            }
            t.line("grok", &Unchecked, &at, raw, true, 1_798_046_600_000.0, &mut out).unwrap();
        }
        let i = t.find(&at.session_id).unwrap();
        let s = t.at_mut(i).snapshot(1_798_046_600_000.0);
        (!s["turnStartedAt"].is_null(), s)
    };
    let (active, _) = read(MAIN, Some("turn_completed"));
    assert!(active, "under way until its end is written");
    let (active, s) = read(MAIN, None);
    assert!(!active, "turn_completed ends it, with no hook heard");
    assert_eq!((&s["context"]["used"], &s["context"]["window"]), (&json!(1077), &json!(100000)), "as its signals.json has them: {s}");
    let usage: Value = serde_json::from_str(&text("tests/fixtures/1.0.116/main/usage.json")).unwrap();
    assert_eq!(s["tokens"]["processed"].as_f64(), usage["session"]["totalTokens"].as_f64());
    // Its subagent's call is in that ledger already.
    let (active, s) = read(CHILD, None);
    assert_eq!((active, s["tokens"]["processed"].as_f64()), (false, Some(0.0)));
    assert_eq!(contract("subagent")["parentTurnCountsIt"], json!(true));
}

// The types a schema's field takes.
fn types(s: &Value) -> Vec<String> {
    match &s["type"] {
        Value::String(t) => vec![t.clone()],
        Value::Array(l) => l.iter().filter_map(Value::as_str).map(String::from).collect(),
        _ => s["anyOf"].as_array().into_iter().flatten().flat_map(types).collect(),
    }
}

#[test]
fn the_schemas_take_what_grok_writes() {
    let schema = |name: &str| -> Value { serde_json::from_str(&text(&format!("../../schemas/vendor/spacexai/grok-build/{name}/v1.json"))).unwrap() };
    let check = |what: &str, schema: &Value, seen: &Value| {
        let mut met = 0;
        for (field, said) in seen.as_object().unwrap() {
            let takes = types(&schema["properties"][field]);
            if takes.is_empty() {
                continue;
            }
            met += 1;
            for t in said.as_str().unwrap().trim_end_matches('?').split('|') {
                assert!(takes.iter().any(|x| x == t), "{what}'s {field} is a {t}, and the schema takes {takes:?}");
            }
        }
        assert!(met > 0, "{what} has no field the schema names");
    };
    let session = contract("session");
    let line = schema("update-line");
    check("a line", &line, &session["line"]);
    for (kind, fields) in session["updates"].as_object().unwrap() {
        check(kind, &line["properties"]["params"]["properties"]["update"], fields);
    }
    check("summary.json", &schema("session-summary"), &session["summary"]);
    check("usage.json's session", &schema("usage")["properties"]["session"], &session["usageSession"]);
    check("a subagent's meta.json", &schema("subagent-meta"), &contract("subagent")["meta"]);
}
