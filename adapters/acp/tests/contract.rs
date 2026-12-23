//! This client against what the protocol's published schema says
//! (`integrations/acp/contract/protocol.json`) and what real agents answered
//! it (`integrations/acp/contract/agents.json`). A probe that moves either
//! fails the test that names what XenoNet relied on.
#![expect(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests, which clippy.toml's test allowances don't reach: a failing test says where")]

use serde_json::{json, Value};
use xenonet_acp::prompt_kind;
use xenonet_acp::schema::{
    CancelNotification, ClientCapabilities, ContentBlock, InitializeRequest, LoadSessionRequest, McpServer, McpServerStdio, NewSessionRequest, PermissionOptionKind, PromptRequest,
    RequestPermissionOutcome, RequestPermissionResponse, SelectedPermissionOutcome, StopReason, TextContent, ToolKind,
};
use xenonet_authz::PromptKind;

fn contract(file: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/acp/contract").join(file);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn words(v: &Value) -> Vec<&str> {
    v.as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect()
}

fn read<T: serde::de::DeserializeOwned>(word: &str) -> T {
    serde_json::from_value(json!(word)).unwrap_or_else(|e| panic!("the client can't read {word}: {e}"))
}

#[test]
fn the_methods_the_client_uses_are_the_protocols() {
    let p = contract("protocol.json");
    let agent = words(&p["methods"]["agent"]);
    for m in ["initialize", "session/new", "session/load", "session/prompt", "session/cancel"] {
        assert!(agent.contains(&m), "{m}");
    }
    // Every request an agent can make of a client is one this client serves
    // or turns down on purpose. A new one is a decision to make here.
    assert_eq!(
        words(&p["methods"]["client"]),
        [
            "auth/status_update",         // not heard
            "elicitation/complete",       // never offered
            "elicitation/create",         // never offered
            "fs/read_text_file",          // refused
            "fs/write_text_file",         // refused
            "session/request_permission", // a prompt
            "session/update",             // the host's
            "terminal/create",            // refused, as the rest
            "terminal/kill",
            "terminal/output",
            "terminal/release",
            "terminal/wait_for_exit",
        ]
    );
    assert_eq!(words(&p["methods"]["protocol"]), ["$/cancel_request"]);
}

/// What the client sends holds every field the schema requires, and none it
/// doesn't know.
#[test]
fn what_the_client_sends_is_what_the_schema_takes() {
    let p = contract("protocol.json");
    let mcp = McpServerStdio::new("xenonet", "/opt/xenonet").args(vec!["mcp".into()]);
    let servers = vec![McpServer::Stdio(mcp.clone())];
    let sent = [
        ("InitializeRequest", json!(InitializeRequest::new(agent_client_protocol::schema::ProtocolVersion::V1).client_capabilities(ClientCapabilities::default()))),
        ("ClientCapabilities", json!(ClientCapabilities::default())),
        ("NewSessionRequest", json!(NewSessionRequest::new("/w").mcp_servers(servers.clone()))),
        ("LoadSessionRequest", json!(LoadSessionRequest::new("s1", "/w").mcp_servers(servers))),
        ("McpServerStdio", json!(mcp)),
        ("PromptRequest", json!(PromptRequest::new("s1", vec![ContentBlock::Text(TextContent::new("hi"))]))),
        ("CancelNotification", json!(CancelNotification::new("s1"))),
        ("RequestPermissionResponse", json!(RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled))),
        ("SelectedPermissionOutcome", json!(SelectedPermissionOutcome::new("o1"))),
    ];
    for (name, value) in sent {
        let fields: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        let (required, optional) = (words(&p["messages"][name]["required"]), words(&p["messages"][name]["optional"]));
        assert!(required.iter().all(|f| fields.contains(f)), "{name} lacks one of {required:?}: {value}");
        assert!(fields.iter().all(|f| required.contains(f) || optional.contains(f)), "{name} sends what the schema doesn't have: {value}");
    }
}

/// Each kind of tool, option and end the schema has is one the client reads,
/// and sorts as decided here.
#[test]
fn every_kind_the_schema_has_is_read() {
    let p = contract("protocol.json");
    let sorted: Vec<(&str, PromptKind)> = words(&p["toolKinds"]).into_iter().map(|w| (w, prompt_kind(read::<ToolKind>(w)))).collect();
    assert_eq!(
        sorted,
        [
            ("delete", PromptKind::Edit),
            ("edit", PromptKind::Edit),
            ("execute", PromptKind::Command),
            ("fetch", PromptKind::Web),
            ("move", PromptKind::Edit),
            ("other", PromptKind::Tool),
            ("read", PromptKind::Read),
            ("search", PromptKind::Read),
            ("switch_mode", PromptKind::Tool),
            ("think", PromptKind::Tool),
        ]
    );
    let options: Vec<PermissionOptionKind> = words(&p["permissionOptions"]).into_iter().map(read).collect();
    assert_eq!(options, [PermissionOptionKind::AllowAlways, PermissionOptionKind::AllowOnce, PermissionOptionKind::RejectAlways, PermissionOptionKind::RejectOnce]);
    assert_eq!(words(&p["permissionOutcomes"]), ["cancelled", "selected"]);
    let ends: Vec<StopReason> = words(&p["stopReasons"]).into_iter().map(read).collect();
    assert_eq!(ends, [StopReason::Cancelled, StopReason::EndTurn, StopReason::MaxTokens, StopReason::MaxTurnRequests, StopReason::Refusal]);
    assert_eq!(p["errorCodes"]["Authentication required"], i32::from(agent_client_protocol::ErrorCode::AUTH_REQUIRED));
}

/// The matrix of real agents: each answered `initialize` in ACP v1, and none
/// opened a session it doesn't have. The command each app the registry
/// starts over ACP has is the one the matrix ran.
#[test]
fn the_agents_xenonet_starts_are_the_ones_that_were_run() {
    let m = contract("agents.json");
    let rows = m["agents"].as_array().unwrap();
    for r in rows {
        assert_eq!(r["initialize"], "ok", "{r}");
        assert_ne!(r["loadMissing"], "opened", "{r}");
    }
    for (command, args) in registered() {
        let row = rows.iter().find(|r| r["command"] == command.as_str() && r["args"] == json!(args));
        assert!(row.is_some_and(|r| r["new"] == "ok" && r["turn"]["ended"] != Value::Null && r["reopen"] == "ok"), "{command} {args:?} has no full run in the matrix");
    }
}

/// What XenoNet starts over ACP: the registry's apps and the actor products
/// with a command for it.
fn registered() -> Vec<(String, Vec<String>)> {
    let apps = xenonet_adapter::apps::apps().iter().filter_map(|a| a.acp.as_ref()).map(|a| (a.command.clone(), a.args.clone()));
    let products = xenonet_adapter::products::PRODUCTS.iter().filter_map(|p| p.acp).map(|(c, args)| (c.to_string(), args.iter().map(|a| (*a).to_string()).collect()));
    let found: Vec<(String, Vec<String>)> = apps.chain(products).collect();
    assert!(!found.is_empty(), "XenoNet starts an app over ACP");
    found
}
