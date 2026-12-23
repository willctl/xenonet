// The servers' golden answers, held to the specification they speak
// (integrations/mcp/contract/protocol.json, which integrations/mcp/probe.mjs
// takes from its schemas), and to what Claude Code takes of a server: past
// its limits it cuts a description short or leaves the tool out. A revision
// that renames a field, or a tool that grows too long, fails here by name.

#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

use serde_json::{json, Value};
use std::path::Path;

// Claude Code's limits, from https://code.claude.com/docs/en/mcp: a tool
// description and a server's instructions loaded upfront, a tool's full
// name, and a top-level property's name.
const DESCRIPTION: usize = 4096;
const TOOL_NAME: usize = 128;
const PROPERTY: usize = 64;

fn read(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

// Whether `v` has only what the revision's type has, and all it requires.
fn fits(contract: &Value, revision: &str, of: &str, v: &Value, at: &str) {
    let t = &contract["revisions"][revision]["types"][of];
    let names = |k: &str| t[k].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (known, required) = (names("properties"), names("required"));
    for k in v.as_object().unwrap().keys() {
        assert!(known.contains(k), "{at}: {revision}'s {of} has no {k}");
    }
    for k in required {
        assert!(v.get(&k).is_some(), "{at}: {revision}'s {of} needs {k}");
    }
}

#[test]
fn the_golden_answers_fit_the_specification_and_claude_codes_limits() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let contract = read(&here.join("../../integrations/mcp/contract/protocol.json"));
    let latest = contract["latest"].as_str().unwrap();
    let mut seen = 0;
    for f in std::fs::read_dir(here.join("tests").join("golden")).unwrap() {
        let f = f.unwrap().path();
        let golden = read(&f);
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        for a in golden["answers"].as_array().unwrap() {
            let Some(r) = a.get("result") else { continue };
            // Only the last revision's results say they're complete.
            let revision = if r.get("resultType").is_some() { latest } else { "2025-11-25" };
            let of = if r.get("supportedVersions").is_some() {
                "DiscoverResult"
            } else if r.get("protocolVersion").is_some() {
                "InitializeResult"
            } else if r.get("tools").is_some() {
                "ListToolsResult"
            } else {
                "CallToolResult"
            };
            fits(&contract, revision, of, r, &name);
            seen += 1;
            if let Some(c) = r.get("capabilities") {
                fits(&contract, revision, "ServerCapabilities", c, &name);
            }
            let info = r.get("serverInfo").or_else(|| r.get("_meta")?.get("io.modelcontextprotocol/serverInfo"));
            fits(&contract, revision, "Implementation", info.unwrap_or(&json!({ "name": "", "version": "" })), &name);
            assert!(r.get("instructions").is_none_or(|i| i.as_str().unwrap().chars().count() <= DESCRIPTION), "{name}: the instructions are cut short");
            for t in r.get("tools").and_then(Value::as_array).into_iter().flatten() {
                let tool = t["name"].as_str().unwrap();
                let at = format!("{name}, {tool}");
                fits(&contract, revision, "Tool", t, &at);
                fits(&contract, revision, "ToolAnnotations", &t["annotations"], &at);
                assert!(t["description"].as_str().unwrap().chars().count() <= DESCRIPTION, "{at}: its description is cut short");
                // The longest a server of XenoNet's is called.
                assert!(format!("mcp__xenonet-console__{tool}").len() <= TOOL_NAME, "{at}: its name is too long");
                for p in t["inputSchema"]["properties"].as_object().unwrap().keys() {
                    assert!((1..=PROPERTY).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)), "{at}: no API takes a property named {p}");
                }
            }
        }
    }
    assert!(seen > 20, "the goldens are where they were");
}
