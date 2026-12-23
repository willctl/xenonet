//! XenoNet's reading of Claude Code's transcripts (`reader::sdk`) against
//! the Agent SDK's own answers over the same files: the SDK's real
//! listSessions() and getSessionMessages(), as
//! integrations/claude-agent-sdk/probe.mjs recorded them. When the SDK's
//! answers change, the probe records new ones and this says which case the
//! reader has fallen behind on.
//!
//! `XENONET_SDK_CASES=<file>` checks a file of the probe's made-up cases
//! too, more than are worth keeping.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use xenonet_claude_code::reader::sdk;

fn contract(name: &str) -> Value {
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/claude-agent-sdk/contract").join(name))
}

fn read(file: &Path) -> Value {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    xenonet_text::json::parse(&text).unwrap_or_else(|_| panic!("{} isn't JSON", file.display()))
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_else(|| panic!("no {key} in {v}"))
}

fn line(l: &Value) -> String {
    format!("{}\n", l.as_str().map_or_else(|| xenonet_text::json::stringify(l, 0), str::to_string))
}

// A case's files, as the probe writes them.
fn write(root: &Path, case: &Value) {
    for s in list(case, "sessions") {
        let folder = root.join(text(s, "folder"));
        let beside = folder.join(text(s, "id"));
        std::fs::create_dir_all(&beside).expect("a session's folder");
        for (key, name) in [("sidecar", "custom-title.json"), ("archived", "archived.json")] {
            if let Some(v) = s.get(key) {
                std::fs::write(beside.join(name), xenonet_text::json::stringify(v, 0)).expect("a sidecar");
            }
        }
        let content: String =
            list(s, "lines").iter().map(|l| l["times"].as_u64().map_or_else(|| line(l), |n| line(&l["line"]).repeat(usize::try_from(n).expect("a count")))).collect();
        let file = folder.join(format!("{}.jsonl", text(s, "id")));
        std::fs::write(&file, content).expect("a transcript");
        let at = UNIX_EPOCH + Duration::from_micros((s["mtime"].as_f64().expect("a time") * 1e6).round() as u64);
        std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(at)).expect("its time");
    }
}

fn differences(name: &str, cases: &[Value]) -> Vec<String> {
    let root: PathBuf = std::env::temp_dir().join(format!("xenonet-agent-sdk-{name}-{}", std::process::id()));
    let mut out = Vec::new();
    for case in cases {
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a projects folder");
        write(&root, case);
        let projects = root.to_string_lossy();
        let mut check = |what: &str, got: &[Value], want: &[Value]| {
            let at = (0..got.len().max(want.len())).find(|&i| got.get(i) != want.get(i));
            if let Some(i) = at {
                out.push(format!("{}: {what} {i}\n     XenoNet: {}\n     the SDK: {}", text(case, "name"), json!(got.get(i)), json!(want.get(i))));
            }
        };
        let mut listed = sdk::list_sessions(&projects);
        for s in &mut listed {
            // XenoNet's own field, which the SDK doesn't have.
            s.as_object_mut().expect("a listing").shift_remove("entrypoint");
        }
        check("listing", &listed, list(case, "listing"));
        for (id, want) in case["messages"].as_object().expect("its messages") {
            let want = want.as_array().expect("a list");
            let messages = sdk::messages(&projects, id);
            check("message", &messages.all(), want);
            // A page is the same messages, wherever it's cut.
            let (n, third) = (want.len(), want.len() / 3);
            check("message of a page,", &messages.page(third, n + 5), &want[third..]);
            assert!(messages.page(n + 1, n + 2).is_empty() && messages.page(n, third).is_empty());
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn agree(name: &str, cases: &[Value]) {
    let out = differences(name, cases);
    assert!(out.is_empty(), "{} of {} cases differ:\n\n{}", out.len(), cases.len(), out.iter().take(12).cloned().collect::<Vec<_>>().join("\n\n"));
}

#[test]
fn reads_transcripts_as_the_agent_sdk_does() {
    let contract = contract("sessions.json");
    let cases = list(&contract, "cases");
    assert!(cases.len() > 60, "the contract has its cases");
    agree("contract", cases);
}

#[test]
fn reads_made_up_transcripts_as_the_agent_sdk_does() {
    let Some(file) = std::env::var_os("XENONET_SDK_CASES") else { return };
    agree("made-up", list(&read(Path::new(&file)), "cases"));
}

// What the lister and the transcript view read is still what the SDK says
// it gives, and is all of what a listing has.
#[test]
fn the_fields_read_are_the_sdks() {
    let fields = contract("fields.json");
    let names = |of: &str| list(&fields, of).iter().filter_map(|f| f.as_str()?.split([':', '?']).next()).map(str::to_string).collect::<Vec<_>>();
    let schema = |path: &str| read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/vendor/anthropic/agent-sdk").join(path));
    let listing = schema("session-listing/v1.json");
    let mut known: Vec<&String> = listing["properties"].as_object().expect("fields").keys().filter(|k| *k != "entrypoint").collect();
    known.sort();
    assert_eq!(known, names("SDKSessionInfo").iter().collect::<Vec<_>>());
    for f in ["message", "type", "uuid"] {
        assert!(names("SessionMessage").iter().any(|n| n == f), "a message has its {f}");
    }
    // A plan's window, as the usage answer's schema has it.
    let usage = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/vendor/anthropic/oauth/usage/v1.json"));
    for f in usage["properties"]["five_hour"]["anyOf"][0]["properties"].as_object().expect("fields").keys() {
        assert!(names("usageWindow").contains(f), "a window has its {f}");
    }
}
