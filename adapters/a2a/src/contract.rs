//! XenoNet's client held against what the official SDKs say A2A 1.0 is and
//! what agents on them answer (integrations/a2a/contract, which its
//! probe.mjs reads from the published packages).

use crate::outcome::{self, Artifacts, Update};
use crate::{card, client, wire};
use ::a2a::{error_code, methods, Role, TaskState};
use serde_json::{json, Map, Value};

const PROTOCOL: &str = include_str!("../../../integrations/a2a/contract/protocol.json");
const AGENTS: &str = include_str!("../../../integrations/a2a/contract/agents.json");

fn sdks(text: &str) -> Map<String, Value> {
    let all: Map<String, Value> = serde_json::from_str(text).unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), ["@a2a-js/sdk", "a2a-sdk"]);
    all
}

fn list(v: &Value) -> Vec<&str> {
    v.as_array().unwrap().iter().filter_map(Value::as_str).collect()
}

#[test]
fn a2a_lf_and_the_sdks_agree_on_what_a2a_is() {
    for (sdk, p) in sdks(PROTOCOL) {
        assert_eq!(p["version"], ::a2a::VERSION, "{sdk}");
        assert_eq!(p["versionHeader"], ::a2a::SVC_PARAM_VERSION, "{sdk}");
        assert_eq!(p["cardPath"], card::WELL_KNOWN, "{sdk}");
        for s in list(&p["taskStates"]) {
            let state: TaskState = serde_json::from_value(json!(s)).unwrap_or_else(|_| panic!("{sdk} has a state a2a-lf doesn't: {s}"));
            assert_eq!(json!(state), s);
        }
        for r in list(&p["roles"]) {
            serde_json::from_value::<Role>(json!(r)).unwrap_or_else(|_| panic!("{sdk} has a role a2a-lf doesn't: {r}"));
        }
    }
    let python = &sdks(PROTOCOL)["a2a-sdk"];
    let known = list(&python["methods"]);
    for m in [methods::SEND_STREAMING_MESSAGE, methods::SUBSCRIBE_TO_TASK, methods::GET_TASK, methods::CANCEL_TASK] {
        assert!(known.contains(&m), "{m}");
    }
    assert_eq!(python["errors"]["TaskNotFoundError"], error_code::TASK_NOT_FOUND);
    // What wire.rs reads by name.
    for (message, fields) in [
        ("AgentInterface", &["url", "protocolBinding", "protocolVersion", "tenant"][..]),
        ("AgentSkill", &["id", "name", "description", "tags", "securityRequirements"]),
        ("Artifact", &["artifactId", "parts"]),
        ("Message", &["messageId", "contextId", "taskId", "role", "parts"]),
        ("Part", &["text", "raw", "url", "data"]),
        ("Task", &["id", "contextId", "status", "artifacts"]),
        ("TaskArtifactUpdateEvent", &["taskId", "contextId", "artifact", "append"]),
        ("TaskStatus", &["state", "message"]),
        ("TaskStatusUpdateEvent", &["taskId", "contextId", "status"]),
    ] {
        for f in fields {
            assert!(list(&python["fields"][message]).contains(f), "{message}.{f}");
        }
    }
    assert_eq!(list(&python["fields"]["StreamResponse"]), ["artifactUpdate", "message", "statusUpdate", "task"], "an event of a kind XenoNet passes over");
}

#[test]
fn an_agents_card_is_read_from_either_sdk() {
    for (sdk, a) in sdks(AGENTS) {
        let c = wire::card(a["card"].clone()).unwrap_or_else(|e| panic!("{sdk}: {e}"));
        assert_eq!((c.name.as_str(), c.capabilities.streaming, c.skills[0].name.as_str()), ("Scout", Some(true), "Scout"), "{sdk}");
        assert_eq!(card::called(&c).map(|i| i.protocol_version.as_str()), Some("1.0"), "{sdk}: beside the one for 0.3");
    }
}

#[test]
fn a_task_is_followed_to_its_end_from_either_sdk() {
    let end = |u: &Update| match u {
        Update::Done { text, .. } => format!("done: {}", text.read()),
        Update::AsksAgent { question, .. } => format!("asks the agent: {}", question.read()),
        Update::AsksPerson { question, .. } => format!("asks the person: {}", question.read()),
        Update::Ended { how, why, .. } => format!("{}: {}", how.as_str(), why.read()),
        Update::Working { .. } | Update::Artifact { .. } => "goes on".into(),
    };
    for (sdk, a) in sdks(AGENTS) {
        for (words, expected) in [
            ("hello", "done: the answer"),
            ("chunks", "done: Done\n\nThe report is whole."),
            ("bare", "done: still here"),
            ("more", "asks the agent: Which branch?"),
            ("sign in", "asks the person: Sign in at example.com"),
            ("fail", "failed: it broke"),
            ("reject", "rejected: not that"),
            ("message", "done: just words"),
        ] {
            let mut artifacts = Artifacts::default();
            let mut ends = Vec::new();
            for e in a["events"][words].as_array().unwrap() {
                let event = wire::event(e.clone()).unwrap_or_else(|err| panic!("{sdk} {words}: {err}: {e}")).unwrap_or_else(|| panic!("{sdk} {words}: {e}"));
                ends.push(end(&outcome::of(event, &mut artifacts, None)));
            }
            let last = ends.pop();
            assert_eq!(last.as_deref(), Some(expected), "{sdk} {words}");
            assert!(ends.iter().all(|e| e == "goes on"), "{sdk} {words}: it stops only at its end: {ends:?}");
        }
        let gone = client::result(&a["no such task"].to_string(), None).unwrap_err();
        assert_eq!(gone.code, "gone", "{sdk}");
    }
}
