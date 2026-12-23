//! Claude Code: an isolated `claude -p`. It uses the person's own sign-in, with none of their
//! settings, hooks, skills, memory, CLAUDE.md or MCP servers, no built-in tool, and nothing kept of
//! the conversation, and returns the answer checked against a JSON schema.

use crate::child::{self, End};
use crate::{retry_at, slashes, tell, valid_model, Answer, Call, Event, Failure, Kind, McpServer, Model, Place, Program, ToolCall};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub(crate) struct Claude;

/// In place of Claude Code's own system prompt; what to do is in the prompt itself, which every
/// program gets.
const SYSTEM_PROMPT: &str = "Follow the instructions in the message and answer with the structured output it asks for.";

/// What every run leaves out: the person's settings (and with them hooks and plugins), their MCP
/// servers, the built-in tools and the skills.
const ISOLATED: [&str; 9] = ["--setting-sources", "", "--strict-mcp-config", "--tools", "", "--no-session-persistence", "--disable-slash-commands", "--permission-mode", "dontAsk"];

/// What would have another account pay for a call, or send it elsewhere: a key, a gateway and its
/// headers, a cloud provider. And what tells Claude Code that it runs inside another one.
const TAKEN_OUT: [&str; 9] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
];

/// A sign-in in a variable (`claude setup-token`). It wins over the one Claude Code keeps, so it
/// goes too, but not where it is the only sign-in there is, as in a cloud container.
const TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

fn command(place: &Place, program: &Path, args: &[String], token: bool) -> Command {
    let mut cmd = child::command(place, program, args);
    environment(place, &mut cmd, token);
    cmd
}

fn environment(place: &Place, cmd: &mut Command, token: bool) {
    for k in TAKEN_OUT {
        cmd.env_remove(k);
    }
    if !token {
        cmd.env_remove(TOKEN);
    }
    if let Some(d) = &place.config_dir {
        cmd.env("CLAUDE_CONFIG_DIR", d);
    }
}

/// `claude auth status`: only whether it is signed in is looked at, not who as.
fn status(place: &Place, program: &Path, token: bool) -> bool {
    let (ok, text) = child::ask(command(place, program, &["auth".into(), "status".into()], token));
    let said = text.find('{').and_then(|i| serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>().next()?.ok()?["loggedIn"].as_bool());
    said.unwrap_or(ok)
}

/// Whether a run needs the token in the environment: there is one, and Claude Code has no sign-in
/// without it. It is asked, since on a Mac its sign-in is in the Keychain and not in a file.
fn needs_token(place: &Place, program: &Path) -> bool {
    place.has_var(TOKEN) && !status(place, program, false)
}

fn isolated(first: &[&str]) -> Vec<String> {
    first.iter().chain(ISOLATED.iter()).map(ToString::to_string).collect()
}

fn arguments(call: &Call<'_>) -> Vec<String> {
    let mut a = isolated(&["-p", "--output-format", "stream-json", "--verbose"]);
    a.extend(["--model", call.model, "--effort", call.effort, "--system-prompt", SYSTEM_PROMPT, "--json-schema", &call.schema.to_string()].map(String::from));
    if let Some(s) = call.server {
        a.extend(["--mcp-config".into(), mcp_config(s), "--allowedTools".into(), s.tools.iter().map(|t| format!("mcp__{}__{t}", s.name)).collect::<Vec<_>>().join(",")]);
    }
    a
}

fn mcp_config(s: &McpServer) -> String {
    let env: serde_json::Map<String, Value> = s.env.iter().map(|(k, v)| (k.clone(), json!(slashes(v)))).collect();
    let mut servers = serde_json::Map::new();
    servers.insert(s.name.clone(), json!({ "type": "stdio", "command": slashes(&s.command.to_string_lossy()), "args": s.args, "env": env }));
    json!({ "mcpServers": servers }).to_string()
}

impl Program for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn account(&self) -> &'static str {
        "Claude"
    }

    fn runs(&self, model: &str) -> bool {
        let m = model.to_ascii_lowercase();
        m.starts_with("claude") || ["opus", "sonnet", "haiku", "fable"].contains(&m.as_str())
    }

    fn own_dirs(&self, home: &Path) -> Vec<PathBuf> {
        if cfg!(windows) {
            return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs\\claude")).into_iter().collect();
        }
        vec![home.join(".claude/local")]
    }

    fn credentials(&self, place: &Place) -> Vec<PathBuf> {
        let dir = place.config_dir.clone().unwrap_or_else(|| place.home.join(".claude"));
        vec![dir.join(".credentials.json")]
    }

    fn signed_in(&self, place: &Place, program: &Path) -> bool {
        status(place, program, false) || (place.has_var(TOKEN) && status(place, program, true))
    }

    fn sign_in(&self, place: &Place, program: &Path) -> std::io::Result<ExitStatus> {
        let mut cmd = child::on_this_terminal(place, program);
        cmd.args(["auth", "login"]);
        environment(place, &mut cmd, false);
        cmd.status()
    }

    /// As Claude Code lists them for its own picker, asked without running one. The rest of its
    /// answer, the account among it, is dropped.
    fn models(&self, place: &Place, program: &Path) -> Option<Vec<Model>> {
        let args = isolated(&["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
        let mut cmd = command(place, program, &args, needs_token(place, program));
        cmd.current_dir(std::env::temp_dir());
        let mut list = None;
        let ask = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
        child::run(cmd, &format!("{ask}\n"), Duration::from_secs(30), &AtomicBool::new(false), |line| {
            let e: Value = serde_json::from_str(line).unwrap_or_default();
            if e["type"] == "control_response" {
                list = e["response"]["response"]["models"].as_array().map(|l| read_models(l));
            }
            list.is_none()
        });
        list.filter(|l| !l.is_empty())
    }

    fn run(&self, place: &Place, program: &Path, call: &Call<'_>, on_event: &mut dyn FnMut(&Event)) -> Result<Answer, Failure> {
        let work = call.work_dir()?;
        let mut cmd = command(place, program, &arguments(call), needs_token(place, program));
        cmd.current_dir(work);
        let mut steps = Steps::default();
        let mut result = Value::Null;
        let mut error = String::new();
        let mut resets_at = None;
        let ran = child::run(cmd, call.prompt, call.timeout, call.abort, |line| {
            let Ok(e) = serde_json::from_str::<Value>(line) else {
                tell(on_event, &Event::Unknown { kind: "not JSON".into() });
                return true;
            };
            for step in steps.read(&e) {
                tell(on_event, &step);
            }
            match e["type"].as_str() {
                Some("result") => result = e,
                Some("assistant") => error = e["error"].as_str().unwrap_or_default().to_string(),
                Some("rate_limit_event") if e["rate_limit_info"]["status"] == "rejected" => resets_at = e["rate_limit_info"]["resetsAt"].as_i64().map(|s| s * 1000),
                _ => {}
            }
            true
        });
        if let Some(f) = ran.stopped(call.abort, call.timeout) {
            return Err(f);
        }
        let said = result["result"].as_str().unwrap_or_default();
        if ran.end != End::Exit(0) || result["is_error"] == true || result.is_null() {
            let text = format!("{said}\n{}", ran.stderr);
            let kind = match (ran.end, result["api_error_status"].as_i64(), error.as_str()) {
                (End::NotFound, _, _) => Kind::NotInstalled,
                (_, Some(401), _) | (_, _, "authentication_failed") => Kind::SignedOut,
                (_, Some(429), _) | (_, _, "rate_limit" | "billing_error") => Kind::RateLimited,
                (_, Some(404), _) | (_, _, "model_not_found") => Kind::ModelNotFound,
                _ if resets_at.is_some() => Kind::RateLimited,
                _ => ran.kind(&text),
            };
            let mut f = Failure::new(kind, ran.message(self.id(), said), ran.ms);
            f.retry_at = resets_at.or_else(|| retry_at(&text));
            return Err(f);
        }
        let output = Some(result["structured_output"].clone()).filter(|v| !v.is_null()).or_else(|| serde_json::from_str(said).ok());
        let why = result["subtype"].as_str().unwrap_or("no reason given");
        let output = output.ok_or_else(|| Failure::new(Kind::BadOutput, format!("the model did not return the structured output ({why})"), ran.ms))?;
        Ok(Answer { output, usage: usage(&result["usage"]), ms: ran.ms })
    }
}

/// The counts worth keeping, of a long list of others.
fn usage(u: &Value) -> Value {
    let counts = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"];
    Value::Object(counts.into_iter().filter(|k| !u[*k].is_null()).map(|k| (k.to_string(), u[k].clone())).collect())
}

fn read_models(list: &[Value]) -> Vec<Model> {
    let mut out: Vec<Model> = vec![];
    for m in list {
        let value = m["value"].as_str().unwrap_or_default();
        // "[1m]" asks for a long context; the model is the same.
        let slug = m["resolvedModel"].as_str().unwrap_or(value).split('[').next().unwrap_or_default();
        if value == "default" || !valid_model(slug) || out.iter().any(|o| o.slug == slug) {
            continue;
        }
        out.push(Model {
            slug: slug.into(),
            alias: (value != slug && valid_model(value)).then(|| value.to_string()),
            name: m["displayName"].as_str().unwrap_or(slug).into(),
            description: m["description"].as_str().unwrap_or_default().into(),
            efforts: m["supportedEffortLevels"].as_array().cloned().unwrap_or_default(),
            listed: m["overflow"] != true,
        });
    }
    out
}

/// Reads Claude Code's messages as events: a tool call as it starts and as it ends, and what the
/// model said between them.
#[derive(Default)]
struct Steps {
    calls: HashMap<String, ToolCall>,
    said: usize,
}

impl Steps {
    fn read(&mut self, e: &Value) -> Vec<Event> {
        let kind = |v: &Value| v["type"].as_str().unwrap_or("no type").to_string();
        let whole = kind(e);
        let Some(parts) = e["message"]["content"].as_array() else {
            return vec![Event::Unknown { kind: whole }];
        };
        let unknown = |part: &Value| Event::Unknown { kind: format!("{whole}/{}", kind(part)) };
        parts.iter().map(|c| self.part(&whole, c).unwrap_or_else(|| unknown(c))).collect()
    }

    fn part(&mut self, whole: &str, c: &Value) -> Option<Event> {
        match (whole, c["type"].as_str()?) {
            ("assistant", "tool_use") => {
                let (id, name) = (c["id"].as_str()?, c["name"].as_str()?);
                let (server, tool) = name.strip_prefix("mcp__").and_then(|n| n.split_once("__")).map_or((None, name), |(s, t)| (Some(s.to_string()), t));
                let call = ToolCall { id: id.into(), server, tool: tool.into(), arguments: c["input"].clone() };
                self.calls.insert(id.into(), call.clone());
                Some(Event::ToolStarted(call))
            }
            ("user", "tool_result") => {
                let call = self.calls.remove(c["tool_use_id"].as_str()?)?;
                let content = if c["content"].is_string() { json!([{ "type": "text", "text": c["content"] }]) } else { c["content"].clone() };
                Some(Event::ToolDone { call, content, error: (c["is_error"] == true).then(String::new) })
            }
            ("assistant", "text") => {
                self.said += 1;
                Some(Event::Said { id: format!("said-{}", self.said), text: c["text"].as_str()?.into() })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments_with(server: Option<&McpServer>) -> Vec<String> {
        let (schema, abort) = (json!({ "type": "object" }), AtomicBool::new(false));
        arguments(&Call {
            model: "claude-sonnet-5-6",
            effort: "low",
            prompt: "",
            schema: &schema,
            schema_name: "s",
            run_dir: Path::new("r"),
            server,
            timeout: Duration::from_secs(1),
            abort: &abort,
        })
    }

    #[test]
    fn a_run_has_no_tools_but_the_ones_it_is_given() {
        let a = arguments_with(None);
        let after = |a: &[String], f: &str| a.iter().position(|x| x == f).map(|i| a[i + 1].clone());
        assert_eq!(after(&a, "--tools").as_deref(), Some(""));
        assert_eq!(after(&a, "--setting-sources").as_deref(), Some(""));
        assert_eq!(after(&a, "--model").as_deref(), Some("claude-sonnet-5-6"));
        assert_eq!(after(&a, "--effort").as_deref(), Some("low"));
        for f in ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
            assert!(a.iter().any(|x| x == f), "{f}");
        }
        assert!(!a.iter().any(|x| x == "--mcp-config" || x == "--allowedTools"));
        let s = McpServer {
            name: "wiki".into(),
            command: "/bin/x".into(),
            args: vec!["serve".into()],
            env: vec![("DIR".into(), "/w".into())],
            tools: vec!["search".into(), "read".into()],
        };
        let a = arguments_with(Some(&s));
        let servers: Value = serde_json::from_str(&after(&a, "--mcp-config").unwrap()).unwrap();
        assert_eq!(servers, json!({ "mcpServers": { "wiki": { "type": "stdio", "command": "/bin/x", "args": ["serve"], "env": { "DIR": "/w" } } } }));
        assert_eq!(after(&a, "--allowedTools").as_deref(), Some("mcp__wiki__search,mcp__wiki__read"));
    }

    #[test]
    fn its_messages_become_events() {
        let mut s = Steps::default();
        let started = s.read(&json!({ "type": "assistant", "message": { "content": [
            { "type": "thinking", "thinking": "hm" },
            { "type": "text", "text": "Looking." },
            { "type": "tool_use", "id": "t1", "name": "mcp__wiki__context_read", "input": { "target": "harbor" } },
            { "type": "tool_use", "id": "t2", "name": "StructuredOutput", "input": {} },
        ] } }));
        let call = ToolCall { id: "t1".into(), server: Some("wiki".into()), tool: "context_read".into(), arguments: json!({ "target": "harbor" }) };
        let own = ToolCall { id: "t2".into(), server: None, tool: "StructuredOutput".into(), arguments: json!({}) };
        assert_eq!(
            started,
            [
                Event::Unknown { kind: "assistant/thinking".into() },
                Event::Said { id: "said-1".into(), text: "Looking.".into() },
                Event::ToolStarted(call.clone()),
                Event::ToolStarted(own),
            ]
        );
        let page = json!([{ "type": "text", "text": "# Harbor" }]);
        for content in [json!("# Harbor"), page.clone()] {
            let mut s = Steps { calls: s.calls.clone(), said: 0 };
            let result = json!({ "type": "tool_result", "tool_use_id": "t1", "content": content });
            let done = s.read(&json!({ "type": "user", "message": { "content": [result, result] } }));
            assert_eq!(
                done,
                [Event::ToolDone { call: call.clone(), content: page.clone(), error: None }, Event::Unknown { kind: "user/tool_result".into() }],
                "the second answers no call"
            );
        }
        assert_eq!(s.read(&json!({ "type": "a_new_one" })), [Event::Unknown { kind: "a_new_one".into() }]);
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
        let slugs: Vec<&str> = l.iter().map(|m| m.slug.as_str()).collect();
        assert_eq!(slugs, ["claude-sonnet-5-6", "claude-opus-5-5"]);
        assert_eq!((l[0].alias.as_deref(), l[0].listed, l[1].alias.as_deref(), l[1].listed), (Some("sonnet"), true, None, false));
    }

    /// A stand-in that is signed in by the token, or by the file `own` beside it, and answers a run
    /// with the names of the variables it saw.
    #[cfg(unix)]
    fn stand_in(name: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("xenonet-harness-claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("claude");
        let script = r#"#!/bin/sh
in=false; [ -f "$(dirname "$0")/own" ] && in=true; [ -n "$CLAUDE_CODE_OAUTH_TOKEN" ] && in=true
if [ "$1" = auth ]; then echo "{\"loggedIn\": $in}"; [ $in = true ]; exit; fi
cat >/dev/null
seen=$(env | sed -n 's/^\(ANTHROPIC_[A-Z_]*\|CLAUDE[A-Z_]*\|KEPT\)=.*/"\1"/p' | sort | paste -sd, -)
echo '{"type":"system"}'
echo "{\"type\":\"result\",\"is_error\":false,\"structured_output\":[$seen],\"usage\":{\"output_tokens\":1,\"other\":2}}"
"#;
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, program)
    }

    #[cfg(unix)]
    #[test]
    fn a_call_is_paid_by_claude_codes_own_sign_in() {
        let (dir, program) = stand_in("env");
        let mut place = Place { home: dir.clone(), config_dir: Some(dir.clone()), ..Place::default() };
        place.env = TAKEN_OUT.iter().chain([&"KEPT"]).map(|k| (k.to_string(), "1".to_string())).collect();
        let seen = |place: &Place| {
            let (schema, abort) = (json!({}), AtomicBool::new(false));
            let call = Call {
                model: "sonnet",
                effort: "low",
                prompt: "hi",
                schema: &schema,
                schema_name: "s",
                run_dir: &dir,
                server: None,
                timeout: Duration::from_secs(20),
                abort: &abort,
            };
            let mut events = vec![];
            let a = Claude.run(place, &program, &call, &mut |e| events.push(e.clone())).unwrap();
            assert_eq!(a.usage, json!({ "output_tokens": 1 }));
            assert_eq!(events, ["system", "result"].map(|k| Event::Unknown { kind: k.into() }));
            a.read::<Vec<String>>().unwrap().into_iter().filter(|k| k == TOKEN || k == "KEPT" || TAKEN_OUT.contains(&k.as_str())).collect::<Vec<_>>()
        };
        // Neither a sign-in of its own nor a token.
        if std::env::var_os(TOKEN).is_none() {
            assert!(!Claude.signed_in(&place, &program));
            assert_eq!(seen(&place), ["KEPT"], "what changes who pays is gone, the rest stays");
        }
        // The token is all there is: it stays, and works.
        place.env.push((TOKEN.into(), "t".into()));
        assert!(Claude.signed_in(&place, &program));
        assert_eq!(seen(&place), [TOKEN, "KEPT"]);
        // Claude Code's own sign-in comes first.
        std::fs::write(dir.join("own"), "").unwrap();
        assert!(Claude.signed_in(&place, &program));
        assert_eq!(seen(&place), ["KEPT"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
