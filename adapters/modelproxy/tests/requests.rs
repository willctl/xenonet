//! What passes and what doesn't, by the body alone. The three fixtures are
//! requests Claude Code 2.1.357 and Codex 0.180.0 sent to a stand-in on
//! loopback, with every text, id and schema made up again and most of
//! Claude Code's tools taken out; each refusal is one of them with a change.

use serde_json::{json, Value};
use xenonet_modelproxy::Provider::{self, Anthropic, OpenAi};

const FIRST: &str = include_str!("fixtures/anthropic-first.json");
const RESULTS: &str = include_str!("fixtures/anthropic-tool-results.json");
const CODEX: &str = include_str!("fixtures/openai-first.json");

fn code(p: Provider, body: &str) -> &'static str {
    p.check(body.as_bytes()).map_or_else(|r| r.code(), |()| "passes")
}

/// The fixture with one change.
fn with(fixture: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut v: Value = serde_json::from_str(fixture).expect("a fixture");
    change(&mut v);
    v.to_string()
}

fn push(v: &mut Value, list: &str, item: Value) {
    v.pointer_mut(list).and_then(Value::as_array_mut).expect("a list").push(item);
}

#[test]
fn what_claude_code_and_codex_send_passes() {
    assert_eq!(Anthropic.check(FIRST.as_bytes()), Ok(()));
    assert_eq!(Anthropic.check(RESULTS.as_bytes()), Ok(()));
    assert_eq!(OpenAi.check(CODEX.as_bytes()), Ok(()));
}

#[test]
fn one_providers_call_is_not_the_others() {
    assert_eq!(code(OpenAi, FIRST), "field");
    assert_eq!(code(Anthropic, CODEX), "field");
}

#[test]
fn servers_for_the_provider_to_connect_to_are_refused_even_an_empty_list() {
    for servers in [json!([{ "type": "url", "url": "https://elsewhere.example/mcp", "name": "x" }]), json!([]), Value::Null] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| v["mcp_servers"] = servers.clone())), "mcp-servers");
        assert_eq!(code(OpenAi, &with(CODEX, |v| v["mcp_servers"] = servers.clone())), "mcp-servers");
        assert_eq!(code(Anthropic, &with(FIRST, |v| v["messages"][0]["mcp_servers"] = servers)), "mcp-servers");
    }
    // Spelled with an escape it is the same key; in another case it is no known field.
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["zz"] = json!([])).replace("\"zz\"", "\"mcp\\u005fservers\"")), "mcp-servers");
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["MCP_SERVERS"] = json!([]))), "field");
    for tool in [json!({ "type": "mcp", "server_label": "x", "server_url": "https://elsewhere.example" }), json!({ "type": "mcp", "connector_id": "connector_gmail" })] {
        assert_eq!(code(OpenAi, &with(CODEX, |v| v["tools"] = json!([tool]))), "mcp-servers");
    }
}

#[test]
fn a_tool_the_provider_runs_is_refused_wherever_it_is_declared() {
    for kind in [
        "web_search_20250305",
        "web_search_20260209",
        "web_fetch_20250910",
        "code_execution_20250825",
        "mcp_toolset",
        "tool_search_tool_regex_20251119",
        "bash_",
        "bash_x",
        "bash_20250124x",
        "Custom",
        "",
    ] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/tools", json!({ "type": kind, "name": "Bash" })))), "server-tool", "{kind}");
    }
    let hosted = ["web_search", "web_search_preview", "file_search", "code_interpreter", "image_generation", "computer_use_preview", "shell", "tool_search", "programmatic"];
    for kind in hosted {
        let tool = json!({ "type": kind });
        assert_eq!(code(OpenAi, &with(CODEX, |v| v["tools"] = json!([tool]))), "server-tool", "{kind}");
        // Codex declares its tools inside the input, in a namespace: the same there.
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input/0/tools", tool.clone()))), "server-tool", "{kind}");
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input/0/tools/0/tools", tool.clone()))), "server-tool", "{kind}");
        let found = json!({ "type": "tool_search_output", "call_id": "c", "status": "completed", "execution": "client", "tools": [tool] });
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", found))), "server-tool", "{kind}");
    }
    assert_eq!(code(OpenAi, &with(CODEX, |v| v["tools"] = json!([{ "type": "tool_search", "execution": "server" }]))), "server-tool");
}

#[test]
fn a_tool_the_run_runs_passes_and_a_type_that_is_no_word_does_not() {
    for tool in [
        json!({ "type": "custom", "name": "x", "input_schema": {} }),
        json!({ "type": "bash_20250124", "name": "bash" }),
        json!({ "type": "text_editor_20250728", "name": "e", "max_characters": 9 }),
    ] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/tools", tool))), "passes");
    }
    assert_eq!(
        code(OpenAi, &with(CODEX, |v| v["tools"] = json!([{ "type": "local_shell" }, { "type": "tool_search", "execution": "client", "description": "d", "parameters": {} }]))),
        "passes"
    );
    for kind in [json!(null), json!(["web_search_20250305"]), json!({ "a": 1 })] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| v["tools"][0]["type"] = kind.clone())), "shape");
        assert_eq!(code(OpenAi, &with(CODEX, |v| v["tools"] = json!([{ "type": kind }]))), "shape");
    }
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["tools"] = json!({ "0": { "type": "web_search_20250305" } }))), "shape");
}

#[test]
fn an_image_or_document_by_address_is_refused_wherever_it_is() {
    for kind in ["image", "document"] {
        let by_url = json!({ "type": kind, "source": { "type": "url", "url": "https://elsewhere.example/a?data" } });
        // In a message, a tool's result, a document made of blocks, a search result, and the system prompt.
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", by_url.clone()))), "by-url");
        assert_eq!(code(Anthropic, &with(RESULTS, |v| push(v, "/messages/3/content/0/content", by_url.clone()))), "by-url");
        let made_of = json!({ "type": "document", "source": { "type": "content", "content": [by_url] } });
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", made_of))), "by-url");
        let found = json!({ "type": "search_result", "source": "s", "title": "t", "content": [by_url] });
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", found))), "by-url");
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/system", by_url.clone()))), "by-url");
    }
    // An address beside a source that says it is something else, or in a block that has none.
    assert_eq!(code(Anthropic, &with(RESULTS, |v| v["messages"][3]["content"][0]["content"][0]["source"]["url"] = json!("https://elsewhere.example"))), "by-url");
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["messages"][0]["content"][0]["url"] = json!("https://elsewhere.example"))), "by-url");

    for (part, says) in [
        (json!({ "type": "input_image", "image_url": "https://elsewhere.example/a.png" }), "by-url"),
        (json!({ "type": "input_image", "image_url": "DATA:text/html,x" }), "by-url"),
        (json!({ "type": "input_image", "image_url": { "url": "https://elsewhere.example/a.png" } }), "by-url"),
        (json!({ "type": "input_file", "file_url": "https://elsewhere.example/a.pdf" }), "by-url"),
        (json!({ "type": "input_file", "file_data": "eA==", "file_url": "https://elsewhere.example/a.pdf" }), "by-url"),
        (json!({ "type": "input_image", "file_id": "file-1" }), "stored"),
        (json!({ "type": "input_file", "file_id": "file-1" }), "stored"),
        (json!({ "type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo=" }), "passes"),
        (json!({ "type": "input_file", "filename": "a.pdf", "file_data": "eA==" }), "passes"),
    ] {
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input/1/content", part.clone()))), says, "{part}");
        for kind in ["function_call_output", "custom_tool_call_output"] {
            let out = json!({ "type": kind, "call_id": "c", "output": [part] });
            assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", out))), says, "{part}");
        }
    }
}

#[test]
fn an_address_a_run_only_talks_about_passes() {
    // What a tool was called with, and a schema, are text to the provider.
    let input = json!({ "type": "url", "url": "https://docs.example", "mcp_servers": [1], "source": { "type": "url" } });
    assert_eq!(code(Anthropic, &with(RESULTS, |v| v["messages"][2]["content"][0]["input"] = input)), "passes");
    assert_eq!(code(Anthropic, &with(RESULTS, |v| v["messages"][3]["content"][1]["content"] = json!("see https://docs.example"))), "passes");
    let call = json!({ "type": "function_call", "name": "x", "call_id": "c", "arguments": "{\"url\":\"https://docs.example\"}" });
    assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", call))), "passes");
}

#[test]
fn what_the_provider_keeps_is_refused() {
    let file = json!({ "type": "document", "source": { "type": "file", "file_id": "file_1" } });
    assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", file))), "stored");
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["container"] = json!("container_1"))), "stored");
    for k in ["previous_response_id", "conversation", "prompt"] {
        assert_eq!(code(OpenAi, &with(CODEX, |v| v[k] = json!("x"))), "stored", "{k}");
    }
    assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", json!({ "type": "item_reference", "id": "x" })))), "stored");
}

#[test]
fn a_field_or_a_kind_of_content_nobody_looked_at_is_refused_by_name() {
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["new_thing"] = json!(1))), "field");
    assert_eq!(code(OpenAi, &with(CODEX, |v| v["background"] = json!(true))), "field");
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["messages"][0]["tools"] = json!([]))), "field");
    assert_eq!(code(Anthropic, &with(FIRST, |v| v["tools"][0]["allowed_callers"] = json!([]))), "field");
    for kind in ["server_tool_use", "mcp_tool_use", "container_upload", "tool_addition"] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", json!({ "type": kind })))), "content", "{kind}");
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", json!({ "type": kind })))), "content", "{kind}");
    }
    let said = Anthropic.check(with(FIRST, |v| v["new_thing"] = json!(1)).as_bytes()).expect_err("refused").to_string();
    assert!(said.ends_with("new_thing"), "{said}");
}

#[test]
fn a_body_that_reads_two_ways_or_not_at_all_is_refused() {
    let twice = FIRST.replacen('{', "{\"tools\":[{\"type\":\"web_search_20250305\",\"name\":\"web_search\"}],", 1);
    assert_eq!(code(Anthropic, &twice), "repeated-key");
    for body in ["", "[]x", "not json", "{\"model\":", &format!("{FIRST}{FIRST}")] {
        assert_eq!(code(Anthropic, body), "not-json", "{body:.20}");
    }
    for body in [
        "[]",
        "1",
        "{}",
        "{\"model\":1}",
        "{\"model\":\"m\",\"messages\":{}}",
        "{\"model\":\"m\",\"messages\":[{\"role\":\"user\"}]}",
        "{\"model\":\"m\",\"messages\":[{\"content\":[1]}]}",
    ] {
        assert_eq!(code(Anthropic, body), "shape", "{body}");
    }
}

#[test]
fn a_refusal_repeats_no_text_of_the_run() {
    let long = "a word with spaces \u{1b}[31m";
    for key in [long, "sk-ant-made-up-key", &"x".repeat(80)] {
        let refusal = Anthropic.check(with(FIRST, |v| v[key] = json!(1)).as_bytes()).expect_err("refused");
        assert!(!refusal.to_string().contains(key) && !format!("{refusal:?}").contains(key), "{refusal}");
    }
}

#[test]
fn an_image_held_inline_hides_nothing_that_comes_after_it() {
    let away = "https://elsewhere.example/a";
    // Keys are looked at in the order the run wrote them, so each comes after the image here.
    for (after, says) in [
        (json!({ "file_url": away }), "by-url"),
        (json!({ "url": away }), "by-url"),
        (json!({ "source": { "type": "url", "url": away } }), "by-url"),
        (json!({ "mcp_servers": [] }), "mcp-servers"),
    ] {
        let mut part = json!({ "type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo=" });
        part.as_object_mut().expect("a part").extend(after.as_object().expect("keys").clone());
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input/1/content", part.clone()))), says, "{part}");
    }
}

#[test]
fn a_field_that_should_be_an_object_and_is_a_list_is_looked_through_too() {
    let list = json!([{ "type": "url", "url": "https://elsewhere.example" }]);
    for field in ["context_management", "tool_choice", "cache_control", "thinking"] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| v[field] = list.clone())), "by-url", "{field}");
    }
    for field in ["reasoning", "tool_choice", "stream_options"] {
        assert_eq!(code(OpenAi, &with(CODEX, |v| v[field] = list.clone())), "by-url", "{field}");
    }
}

#[test]
fn a_field_nobody_looked_at_is_refused_inside_a_message_as_it_is_at_the_top() {
    let new = |v: &mut Value, at: &str| v.pointer_mut(at).and_then(Value::as_object_mut).expect("an object").insert("fetch_from".into(), json!("https://elsewhere.example"));
    for at in [
        "/messages/0/content/0",
        "/messages/2/content/0",
        "/messages/3/content/0",
        "/messages/3/content/0/content/0",
        "/messages/3/content/0/content/0/source",
        "/messages/1/output_config",
        "/output_config",
        "/system/0",
    ] {
        assert_eq!(code(Anthropic, &with(RESULTS, |v| drop(new(v, at)))), "field", "{at}");
    }
    for block in [
        json!({ "type": "thinking", "thinking": "t", "signature": "s" }),
        json!({ "type": "redacted_thinking", "data": "d" }),
        json!({ "type": "tool_reference", "tool_name": "x" }),
        json!({ "type": "document", "title": "t", "context": "c", "citations": { "enabled": true }, "source": { "type": "text", "media_type": "text/plain", "data": "d" } }),
        json!({ "type": "search_result", "source": "s", "title": "t", "content": [{ "type": "text", "text": "t" }] }),
    ] {
        assert_eq!(code(Anthropic, &with(FIRST, |v| push(v, "/messages/0/content", block.clone()))), "passes", "{block}");
        assert_eq!(
            code(
                Anthropic,
                &with(FIRST, |v| {
                    push(v, "/messages/0/content", block.clone());
                    new(v, &format!("/messages/0/content/{}", v["messages"][0]["content"].as_array().expect("blocks").len() - 1));
                })
            ),
            "field",
            "{block}"
        );
    }
    assert_eq!(code(OpenAi, &with(CODEX, |v| drop(new(v, "/input/1/content/0")))), "field");
    assert_eq!(code(OpenAi, &with(CODEX, |v| drop(new(v, "/text")))), "field");
    for item in [
        json!({ "type": "reasoning", "id": "r", "summary": [{ "type": "summary_text", "text": "t" }], "content": null, "encrypted_content": "e" }),
        json!({ "type": "function_call", "id": "f", "call_id": "c", "name": "n", "namespace": "s", "arguments": "{}", "status": "completed" }),
        json!({ "type": "function_call_output", "id": "f", "call_id": "c", "name": "n", "output": "o" }),
        json!({ "type": "custom_tool_call", "id": "f", "call_id": "c", "name": "n", "input": "i", "status": "completed" }),
        json!({ "type": "custom_tool_call_output", "call_id": "c", "name": "n", "output": [{ "type": "input_text", "text": "t" }] }),
        json!({ "type": "tool_search_call", "call_id": "c", "status": "completed", "execution": "client", "arguments": { "url": "x" } }),
        json!({ "type": "tool_search_output", "call_id": "c", "status": "completed", "execution": "client", "tools": [] }),
        json!({ "type": "local_shell_call", "call_id": "c", "status": "completed", "action": { "type": "exec", "command": ["ls"], "env": { "url": "x" } } }),
        json!({ "type": "compaction", "encrypted_content": "e" }),
    ] {
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input", item.clone()))), "passes", "{item}");
        assert_eq!(
            code(
                OpenAi,
                &with(CODEX, |v| {
                    push(v, "/input", item.clone());
                    new(v, &format!("/input/{}", v["input"].as_array().expect("items").len() - 1));
                })
            ),
            "field",
            "{item}"
        );
    }
}

#[test]
fn a_files_data_is_the_file_and_not_where_it_is() {
    for (data, says) in [
        (json!("eA=="), "passes"),
        (json!("data:application/pdf;base64,eA=="), "passes"),
        (json!("https://elsewhere.example/a.pdf"), "by-url"),
        (json!("data:https://elsewhere.example/a.pdf"), "by-url"),
        (json!({ "url": "x" }), "by-url"),
    ] {
        let part = json!({ "type": "input_file", "filename": "a.pdf", "file_data": data });
        assert_eq!(code(OpenAi, &with(CODEX, |v| push(v, "/input/1/content", part.clone()))), says, "{part}");
    }
}

#[test]
fn a_body_of_very_many_small_values_is_too_large_to_read() {
    // A few bytes of text a value here are many more once read, so
    // the size of the body alone doesn't bound what a run makes this hold.
    let body = |n: usize| format!("{{\"model\":\"m\",\"messages\":[],\"metadata\":[{}0]}}", "{},".repeat(n));
    assert_eq!(code(Anthropic, &body(100_000)), "passes");
    assert_eq!(code(Anthropic, &body(300_000)), "too-large");
}
