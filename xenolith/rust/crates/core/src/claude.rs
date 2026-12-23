//! Claude Code as the agent (agents.rs): the isolated `claude -p` for the curator (an edit plan) and
//! Ask (an answer found with the wiki's read-only tools). It uses the person's own sign-in, with
//! none of their settings, hooks, skills, memory, CLAUDE.md or MCP servers, no built-in tool, and
//! nothing kept of the conversation, and returns the answer checked against a JSON schema.

use crate::agents::{self, AgentCfg, ModelCfg, ModelError, ModelOut, RunOpts, WIKI_TOOLS, WikiTools};
use crate::reqlog::clip_str;
use crate::text::{display_path, now_ms};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// In place of Claude Code's own system prompt; what to do is in the prompt itself, which both
/// programs get.
const SYSTEM_PROMPT: &str = "Follow the instructions in the message and answer with the structured output it asks for.";

/// What every run leaves out: the person's settings (and with them hooks and plugins), their MCP
/// servers, the built-in tools and the skills.
const ISOLATED: [&str; 9] = ["--setting-sources", "", "--strict-mcp-config", "--tools", "", "--no-session-persistence", "--disable-slash-commands", "--permission-mode", "dontAsk"];

fn claude_args(cfg: &ModelCfg, schema: &Value, tools: Option<&WikiTools>) -> Vec<String> {
    let mut a: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose"].iter().chain(ISOLATED.iter()).map(|s| s.to_string()).collect();
    a.extend(["--model".into(), cfg.model.clone(), "--effort".into(), cfg.reasoning_effort.clone(), "--system-prompt".into(), SYSTEM_PROMPT.into(), "--json-schema".into(), schema.to_string()]);
    if let Some(t) = tools {
        let env: serde_json::Map<String, Value> = t.env.iter().map(|(k, v)| (k.clone(), json!(display_path(v)))).collect();
        let servers = json!({ "mcpServers": { "wiki": { "type": "stdio", "command": display_path(&t.server.to_string_lossy()), "args": ["serve", "--read-only"], "env": env } } });
        a.extend(["--mcp-config".into(), servers.to_string(), "--allowedTools".into(), WIKI_TOOLS.map(|t| format!("mcp__wiki__{t}")).join(",")]);
    }
    a
}

/// Claude Code as the person runs it, minus what would change whose account pays (an API key in the
/// environment) or tell it that it runs inside another Claude Code.
fn command(cfg: &AgentCfg, program: &Path, args: &[String]) -> Command {
    let mut cmd = agents::command(program, args);
    environment(cfg, &mut cmd);
    cmd
}

fn environment(cfg: &AgentCfg, cmd: &mut Command) {
    for k in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
        cmd.env_remove(k);
    }
    if let Some(d) = &cfg.claude_config_dir {
        cmd.env("CLAUDE_CONFIG_DIR", d);
    }
}

/// `claude auth status`: only whether it is signed in is looked at, not who as.
pub fn signed_in(cfg: &AgentCfg, program: &Path) -> bool {
    let (code, text) = agents::ask_program(command(cfg, program, &["auth".into(), "status".into()]));
    let said = text.find('{').and_then(|i| serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>().next()).and_then(Result::ok).and_then(|v| v["loggedIn"].as_bool());
    said.unwrap_or(code == Some(0))
}

/// Signs in, on this terminal.
pub fn sign_in(cfg: &AgentCfg, program: &Path) -> std::io::Result<std::process::ExitStatus> {
    let (program, lead) = agents::start_with(program);
    let mut cmd = Command::new(program);
    cmd.args(lead).args(["auth", "login"]);
    environment(cfg, &mut cmd);
    cmd.status()
}

/// The models this account may use, as Claude Code lists them for its own picker (asked without
/// running one), in models.rs's shape. The rest of the answer, the account among it, is dropped.
pub fn models(cfg: &AgentCfg, program: &Path) -> Option<Vec<Value>> {
    let args: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"].iter().chain(ISOLATED.iter()).map(|s| s.to_string()).collect();
    let mut cmd = command(cfg, program, &args);
    cmd.current_dir(std::env::temp_dir());
    let mut list = None;
    let ask = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
    agents::run_child(cmd, &format!("{ask}\n"), Duration::from_secs(30), &AtomicBool::new(false), |e| {
        if e["type"] == "control_response" {
            list = e["response"]["response"]["models"].as_array().map(|l| read_models(l));
        }
        list.is_none()
    });
    list.filter(|l| !l.is_empty())
}

fn read_models(list: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for m in list {
        let value = m["value"].as_str().unwrap_or_default();
        // "[1m]" asks for a long context; the model is the same.
        let slug = m["resolvedModel"].as_str().unwrap_or(value).split('[').next().unwrap_or_default();
        if value == "default" || !crate::settings::valid_model(slug) || out.iter().any(|o| o["slug"] == slug) {
            continue;
        }
        out.push(json!({
            "slug": slug,
            "alias": (value != slug && crate::settings::valid_model(value)).then_some(value),
            "name": m["displayName"].as_str().unwrap_or(slug),
            "description": m["description"].as_str().unwrap_or_default(),
            "defaultEffort": Value::Null,
            "efforts": m["supportedEffortLevels"].as_array().cloned().unwrap_or_default(),
            "listed": m["overflow"] != true,
        }));
    }
    out
}

// ---------------------------------------------------------------- a run

pub(crate) fn run(cfg: &ModelCfg, program: &Path, prompt: &str, o: &mut RunOpts<'_>) -> Result<ModelOut, ModelError> {
    let t0 = now_ms();
    let mut cmd = command(&cfg.agents.cfg, program, &claude_args(cfg, o.schema, o.tools));
    cmd.current_dir(o.run_dir.join("work"));
    let mut steps = Steps::default();
    let mut result = Value::Null;
    let mut error = String::new();
    let mut resets_at = None;
    let listener = &mut o.on_event;
    let ran = agents::run_child(cmd, prompt, Duration::from_secs_f64(cfg.timeout_seconds.max(1.0)), o.abort, |e| {
        for step in steps.read(&e) {
            agents::tell(listener, &step);
        }
        match e["type"].as_str() {
            Some("result") => result = e,
            Some("assistant") => error = e["error"].as_str().unwrap_or_default().to_string(),
            Some("rate_limit_event") if e["rate_limit_info"]["status"] == "rejected" => resets_at = e["rate_limit_info"]["resetsAt"].as_i64().map(|s| s * 1000),
            _ => {}
        }
        true
    });
    let ms = now_ms() - t0;
    if o.abort.load(Ordering::SeqCst) {
        return Err(ModelError::new("aborted", "stopped while the model was running", ms));
    }
    if ran.timed_out {
        return Err(ModelError::new("timeout", format!("the model did not answer within {}s", crate::wiki::js_number(cfg.timeout_seconds)), ms));
    }
    let said = result["result"].as_str().unwrap_or_default();
    if ran.code != 0 || result["is_error"] == true || result.is_null() {
        let text = format!("{said}\n{}", ran.stderr);
        let kind = match (ran.code, result["api_error_status"].as_i64(), error.as_str()) {
            (-2, _, _) => "config",
            (_, Some(401), _) | (_, _, "authentication_failed") => "signed_out",
            (_, Some(429), _) | (_, _, "rate_limit" | "billing_error") => "rate_limited",
            (_, Some(404), _) | (_, _, "model_not_found") => "model_unavailable",
            _ if resets_at.is_some() => "rate_limited",
            _ => agents::classify(&text),
        };
        let last_line = ran.stderr.trim().split('\n').next_back().unwrap_or_default();
        let msg = [said, last_line].into_iter().find(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| format!("claude exited with code {}", ran.code));
        let mut e = ModelError::new(kind, clip_str(&msg, 300), ms);
        e.retry_at = resets_at.or_else(|| agents::retry_at(&text));
        return Err(e);
    }
    let output = Some(result["structured_output"].clone()).filter(|v| !v.is_null()).or_else(|| serde_json::from_str(said).ok());
    match output {
        Some(output) => Ok(ModelOut { output, usage: usage(&result["usage"]), ms }),
        None => Err(ModelError::new("bad_output", format!("the model did not return the structured output ({})", result["subtype"].as_str().unwrap_or("no reason given")), ms)),
    }
}

/// The counts the request log keeps, of a long list of others.
fn usage(u: &Value) -> Value {
    let mut o = serde_json::Map::new();
    for k in ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"] {
        if !u[k].is_null() {
            o.insert(k.into(), u[k].clone());
        }
    }
    Value::Object(o)
}

/// Turns Claude Code's messages into the steps agents.rs promises: a tool call as it starts and as
/// it ends, and what the model said between them.
#[derive(Default)]
struct Steps {
    calls: HashMap<String, Value>,
    said: usize,
}

impl Steps {
    fn read(&mut self, e: &Value) -> Vec<Value> {
        let mut out = vec![];
        for c in e["message"]["content"].as_array().into_iter().flatten() {
            match (e["type"].as_str(), c["type"].as_str()) {
                (Some("assistant"), Some("tool_use")) => {
                    let (Some(id), Some(tool)) = (c["id"].as_str(), c["name"].as_str().and_then(|n| n.strip_prefix("mcp__wiki__"))) else { continue };
                    let item = json!({ "id": id, "type": "mcp_tool_call", "tool": tool, "arguments": c["input"] });
                    out.push(json!({ "type": "item.started", "item": item }));
                    self.calls.insert(id.into(), item);
                }
                (Some("user"), Some("tool_result")) => {
                    let Some(mut item) = c["tool_use_id"].as_str().and_then(|id| self.calls.remove(id)) else { continue };
                    let content = if c["content"].is_string() { json!([{ "type": "text", "text": c["content"] }]) } else { c["content"].clone() };
                    item["result"] = json!({ "content": content, "isError": c["is_error"] == true });
                    out.push(json!({ "type": "item.completed", "item": item }));
                }
                (Some("assistant"), Some("text")) => {
                    self.said += 1;
                    out.push(json!({ "type": "item.completed", "item": { "id": format!("said-{}", self.said), "type": "agent_message", "text": c["text"] } }));
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agents;
    use std::path::PathBuf;

    fn cfg() -> ModelCfg {
        let c = AgentCfg { codex_path: "off".into(), codex_home: "h".into(), codex_user_home: "p".into(), claude_path: "claude".into(), claude_config_dir: None };
        ModelCfg { model: "claude-sonnet-5-6".into(), reasoning_effort: "low".into(), agents: Agents::new(c, None), timeout_seconds: 1.0 }
    }

    #[test]
    fn a_run_has_no_tools_but_the_wiki_ones() {
        let a = claude_args(&cfg(), &json!({ "type": "object" }), None);
        let after = |f: &str| a.iter().position(|x| x == f).map(|i| a[i + 1].clone());
        assert_eq!(after("--tools").as_deref(), Some(""));
        assert_eq!(after("--setting-sources").as_deref(), Some(""));
        assert_eq!(after("--model").as_deref(), Some("claude-sonnet-5-6"));
        assert_eq!(after("--effort").as_deref(), Some("low"));
        for f in ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
            assert!(a.iter().any(|x| x == f), "{f}");
        }
        assert!(!a.iter().any(|x| x == "--mcp-config" || x == "--allowedTools"));
        let t = WikiTools { server: PathBuf::from("/bin/xenolith"), env: vec![("XENOLITH_DIR".into(), "/w".into())] };
        let a = claude_args(&cfg(), &json!({}), Some(&t));
        let after = |f: &str| a.iter().position(|x| x == f).map(|i| a[i + 1].clone()).unwrap();
        let servers: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
        assert_eq!(servers["mcpServers"]["wiki"], json!({ "type": "stdio", "command": "/bin/xenolith", "args": ["serve", "--read-only"], "env": { "XENOLITH_DIR": "/w" } }));
        assert_eq!(servers["mcpServers"].as_object().unwrap().len(), 1);
        assert_eq!(after("--allowedTools"), "mcp__wiki__context_search,mcp__wiki__context_read");
    }

    #[test]
    fn its_messages_become_steps() {
        let mut s = Steps::default();
        let started = s.read(&json!({ "type": "assistant", "message": { "content": [
            { "type": "thinking", "thinking": "hm" },
            { "type": "text", "text": "Looking." },
            { "type": "tool_use", "id": "t1", "name": "mcp__wiki__context_read", "input": { "target": "harbor" } },
            { "type": "tool_use", "id": "t2", "name": "StructuredOutput", "input": {} },
        ] } }));
        assert_eq!(started.len(), 2, "{started:?}");
        assert_eq!(started[0]["item"]["text"], "Looking.");
        assert_eq!((started[1]["type"].as_str(), started[1]["item"]["tool"].as_str()), (Some("item.started"), Some("context_read")));
        for content in [json!("File: pages/harbor.md\n\n# Harbor"), json!([{ "type": "text", "text": "File: pages/harbor.md\n\n# Harbor" }])] {
            let mut s = Steps { calls: s.calls.clone(), said: 0 };
            let done = s.read(&json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": content }, { "type": "tool_result", "tool_use_id": "t2", "content": "ok" }] } }));
            assert_eq!(done.len(), 1);
            assert_eq!(done[0]["item"]["arguments"]["target"], "harbor");
            assert_eq!(done[0]["item"]["result"]["content"][0]["text"], "File: pages/harbor.md\n\n# Harbor");
        }
    }

    #[test]
    fn its_model_list_is_read_without_repeats() {
        let l = read_models(&[
            json!({ "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)" }),
            json!({ "value": "sonnet", "resolvedModel": "claude-sonnet-5-6", "displayName": "Sonnet 5.6", "supportedEffortLevels": ["low", "high"] }),
            json!({ "value": "sonnet[1m]", "resolvedModel": "claude-sonnet-5-6[1m]", "displayName": "Sonnet (1M)" }),
            json!({ "value": "claude-opus-5-5", "displayName": "Opus 5.5", "overflow": true }),
            json!({ "value": "bad model\"" }),
        ]);
        let slugs: Vec<&str> = l.iter().filter_map(|m| m["slug"].as_str()).collect();
        assert_eq!(slugs, ["claude-sonnet-5-6", "claude-opus-5-5"]);
        assert_eq!((l[0]["alias"].as_str(), l[0]["listed"].as_bool(), l[1]["alias"].as_str(), l[1]["listed"].as_bool()), (Some("sonnet"), Some(true), None, Some(false)));
    }
}
