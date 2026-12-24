//! Codex: an isolated `codex exec`. It runs in a CODEX_HOME that may be the caller's own, with the
//! person's config, rules, plugins, hooks, apps, memories, shell and web search off, and returns
//! the final message parsed as JSON (--output-schema).
//!
//! A CODEX_HOME of the caller's needs a sign-in. Without one of its own (or when that one is refused)
//! it uses the person's: a symbolic link to their auth.json, so a new sign-in or a refreshed token
//! counts for both. Never a copy, whose refresh token would go stale with the first refresh on
//! either side, nor a hard link, which Codex refuses to write through. The file is never read here.

use crate::child::{self, End};
use crate::{retry_at, slashes, tell, Answer, Call, Event, Failure, Kind, McpServer, Place, Program, ToolCall};
use serde_json::Value;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct Codex;

/// What would have another account pay for a call, or send it elsewhere.
const TAKEN_OUT: [&str; 5] = ["CODEX_API_KEY", "OPENAI_API_KEY", "OPENAI_BASE_URL", "OPENAI_ORG_ID", "OPENAI_ORGANIZATION"];

/// How other makers' models are named. Codex takes any other name: OpenAI's follow no one pattern,
/// and a new one must work the day it is out.
const NOT_OPENAIS: [&str; 11] = ["claude", "grok", "xai", "gemini", "gemma", "llama", "mistral", "deepseek", "qwen", "kimi", "glm"];

const FEATURES_OFF: [&str; 16] = [
    "plugins",
    "apps",
    "hooks",
    "memories",
    "multi_agent",
    "goals",
    "shell_tool",
    "unified_exec",
    "view_image",
    "image_generation",
    "skill_search",
    "tool_suggest",
    "browser_use",
    "computer_use",
    "in_app_browser",
    "sleep_tool",
];

const SETTINGS: [&str; 12] = [
    "model_reasoning_summary=\"none\"",
    "model_verbosity=\"low\"",
    "web_search=\"disabled\"",
    "project_doc_max_bytes=0",
    "agents.enabled=false",
    "skills.include_instructions=false",
    "skills.bundled.enabled=false",
    "include_permissions_instructions=false",
    "include_collaboration_mode_instructions=false",
    "include_environment_context=false",
    "include_apps_instructions=false",
    "history.persistence=\"none\"",
];

fn home(place: &Place) -> PathBuf {
    place.config_dir.clone().unwrap_or_else(|| place.home.join(".codex"))
}

/// The isolated invocation, with the caller's MCP server when there is one.
fn arguments(place: &Place, call: &Call<'_>, work_dir: &Path, schema_file: &Path, out_file: &Path) -> Vec<String> {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let mut a: Vec<String> =
        ["exec", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules", "--strict-config", "--sandbox", "read-only", "-C"].map(String::from).to_vec();
    a.extend([path(work_dir), "-m".into(), call.model.into()]);
    let mut settings = vec![format!("model_reasoning_effort=\"{}\"", call.effort)];
    settings.extend(SETTINGS.map(String::from));
    // A sign-in of the caller's own is to ChatGPT, never an API key. The person's is whatever they
    // use: this setting would sign them out of an API key.
    if place.config_dir.is_some() && !Codex.shares_sign_in(place) {
        settings.push("forced_login_method=\"chatgpt\"".into());
    }
    settings.extend(call.server.map(mcp_settings).unwrap_or_default());
    a.extend(settings.into_iter().flat_map(|kv| ["-c".into(), kv]));
    a.extend(FEATURES_OFF.iter().flat_map(|f| ["--disable".to_string(), f.to_string()]));
    a.extend(["--output-schema".into(), path(schema_file), "-o".into(), path(out_file), "--json".into(), "-".into()]);
    a
}

/// A TOML basic string: JSON's escapes are TOML's.
fn toml(s: &str) -> String {
    Value::from(s).to_string()
}

fn mcp_settings(s: &McpServer) -> [String; 5] {
    let list = |l: &[String]| l.iter().map(|t| toml(t)).collect::<Vec<_>>().join(", ");
    let env: Vec<String> = s.env.iter().map(|(k, v)| format!("{k}={}", toml(&slashes(v)))).collect();
    let at = format!("mcp_servers.{}", s.name);
    [
        format!("{at}.command={}", toml(&slashes(&s.command.to_string_lossy()))),
        format!("{at}.args=[{}]", list(&s.args)),
        format!("{at}.env={{{}}}", env.join(", ")),
        format!("{at}.enabled_tools=[{}]", list(&s.tools)),
        format!("{at}.default_tools_approval_mode=\"approve\""),
    ]
}

fn environment(cmd: &mut Command, home: &Path) {
    for k in TAKEN_OUT {
        cmd.env_remove(k);
    }
    cmd.env("CODEX_HOME", home);
}

fn command(place: &Place, program: &Path, args: &[String]) -> Command {
    let mut cmd = child::command(place, program, args);
    environment(&mut cmd, &home(place));
    cmd
}

fn link_file(to: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(to, at);
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(to, at); // refused without Developer Mode: the caller then needs its own sign-in
}

impl Program for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "Codex"
    }

    fn account(&self) -> &'static str {
        "ChatGPT"
    }

    fn runs(&self, model: &str) -> bool {
        let m = model.to_ascii_lowercase();
        !m.is_empty() && !NOT_OPENAIS.iter().any(|n| m.starts_with(n))
    }

    fn credentials(&self, place: &Place) -> Vec<PathBuf> {
        [Some(home(place)), place.persons_dir.clone()].into_iter().flatten().map(|d| d.join("auth.json")).collect()
    }

    /// `codex login status`. The exit code is the answer: the words differ between ChatGPT and an
    /// API key.
    fn signed_in(&self, place: &Place, program: &Path) -> bool {
        let _ = std::fs::create_dir_all(home(place));
        let (ok, text) = child::ask(command(place, program, &["login".into(), "status".into()]));
        ok && !text.to_ascii_lowercase().contains("not logged in")
    }

    /// The person's own Codex when its sign-in can be shared, else the caller's CODEX_HOME.
    fn sign_in(&self, place: &Place, program: &Path) -> std::io::Result<ExitStatus> {
        let share = cfg!(unix) || self.shares_sign_in(place);
        let home = place.persons_dir.clone().filter(|_| share).unwrap_or_else(|| home(place));
        std::fs::create_dir_all(&home)?;
        let mut cmd = child::on_this_terminal(place, program);
        cmd.arg("login");
        environment(&mut cmd, &home);
        cmd.status()
    }

    /// A refused sign-in that is replaced is kept beside the link.
    fn share_sign_in(&self, place: &Place, replace: bool) -> bool {
        let (Some(home), Some(persons)) = (&place.config_dir, &place.persons_dir) else { return false };
        let (own, theirs) = (home.join("auth.json"), persons.join("auth.json"));
        if home == persons || !theirs.is_file() {
            return false;
        }
        let aside = home.join("auth.json.refused");
        match std::fs::symlink_metadata(&own) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let _ = std::fs::create_dir_all(home);
                link_file(&theirs, &own).is_ok()
            }
            Ok(m) if m.file_type().is_symlink() => {
                let right = std::fs::read_link(&own).is_ok_and(|t| t == theirs);
                !right && std::fs::remove_file(&own).is_ok() && link_file(&theirs, &own).is_ok()
            }
            Ok(_) if replace => {
                if std::fs::rename(&own, &aside).is_err() {
                    return false;
                }
                let linked = link_file(&theirs, &own).is_ok();
                if !linked {
                    let _ = std::fs::rename(&aside, &own);
                }
                linked
            }
            _ => false,
        }
    }

    fn shares_sign_in(&self, place: &Place) -> bool {
        std::fs::symlink_metadata(home(place).join("auth.json")).is_ok_and(|m| m.file_type().is_symlink())
    }

    fn run(&self, place: &Place, program: &Path, call: &Call<'_>, on_event: &mut dyn FnMut(&Event)) -> Result<Answer, Failure> {
        let work = call.work_dir()?;
        let run_id = run_id();
        let schema_file = call.run_dir.join(format!("{}-{run_id}.schema.json", call.schema_name));
        let out_file = call.run_dir.join(format!("out-{run_id}.json"));
        // create_new: calls share the folder, and another one's schema is never written over.
        let written = std::fs::OpenOptions::new().write(true).create_new(true).open(&schema_file).and_then(|mut f| f.write_all(call.schema.to_string().as_bytes()));
        let r = match written {
            Ok(()) => {
                let mut cmd = command(place, program, &arguments(place, call, &work, &schema_file, &out_file));
                cmd.current_dir(&work);
                exec(cmd, call, &out_file, on_event)
            }
            Err(e) => Err(Failure::new(Kind::Other, e.to_string(), 0)),
        };
        let _ = std::fs::remove_file(&out_file);
        let _ = std::fs::remove_file(&schema_file);
        r
    }
}

/// A name no other call has: this process, this call of it, and the time, for processes that share
/// a folder and not their numbers (containers).
fn run_id() -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{}-{now:x}", std::process::id(), CALLS.fetch_add(1, Ordering::Relaxed))
}

fn exec(cmd: Command, call: &Call<'_>, out_file: &Path, on_event: &mut dyn FnMut(&Event)) -> Result<Answer, Failure> {
    let mut usage = Value::Null;
    let mut failures: Vec<String> = vec![];
    let mut last_said = String::new();
    let ran = child::run(cmd, call.prompt, call.timeout, call.abort, |line| {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            tell(on_event, &Event::Unknown { kind: "not JSON".into() });
            return true;
        };
        let step = event(&e);
        if let Event::Said { text, .. } = &step {
            last_said.clone_from(text);
        }
        tell(on_event, &step);
        match e["type"].as_str() {
            Some("turn.completed") if usage.is_null() => usage = e["usage"].clone(),
            Some("turn.failed" | "error") => failures.push(e["error"]["message"].as_str().or(e["message"].as_str()).unwrap_or_default().into()),
            _ => {}
        }
        true
    });
    if let Some(f) = ran.stopped(call.abort, call.timeout) {
        return Err(f);
    }
    if ran.end != End::Exit(0) {
        let text = format!("{}\n{}", failures.join("\n"), ran.stderr);
        let mut f = Failure::new(ran.kind(&text), ran.message(Codex.id(), failures.last().map_or("", String::as_str)), ran.ms);
        f.retry_at = retry_at(&text);
        return Err(f);
    }
    let out = std::fs::read_to_string(out_file).unwrap_or_default();
    let last = if out.trim().is_empty() { last_said.as_str() } else { out.trim() };
    let output =
        serde_json::from_str(last).map_err(|_| Failure::new(Kind::BadOutput, format!("the model did not return valid JSON ({} chars)", last.encode_utf16().count()), ran.ms))?;
    Ok(Answer { output, usage, ms: ran.ms })
}

fn event(e: &Value) -> Event {
    let item = &e["item"];
    let id = || item["id"].as_str().unwrap_or_default().to_string();
    match (e["type"].as_str().unwrap_or("no type"), item["type"].as_str()) {
        (at @ ("item.started" | "item.completed"), Some("mcp_tool_call")) => {
            let call = ToolCall {
                id: id(),
                server: item["server"].as_str().map(String::from),
                tool: item["tool"].as_str().unwrap_or_default().into(),
                arguments: item["arguments"].clone(),
            };
            if at == "item.started" {
                return Event::ToolStarted(call);
            }
            let words = item["error"]["message"].as_str().or(item["error"].as_str()).unwrap_or_default();
            let failed = !words.is_empty() || item["error"].is_object() || item["result"]["isError"] == true || item["status"] == "failed";
            Event::ToolDone { call, content: item["result"]["content"].clone(), error: failed.then(|| words.to_string()) }
        }
        ("item.completed", Some("agent_message")) => Event::Said { id: id(), text: item["text"].as_str().unwrap_or_default().into() },
        (at, Some(kind)) => Event::Unknown { kind: format!("{at}/{kind}") },
        (at, None) => Event::Unknown { kind: at.into() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    fn place(home: &Path) -> Place {
        Place { home: home.into(), config_dir: Some(home.join("own")), persons_dir: Some(home.join("person")), ..Place::default() }
    }

    fn with_call<T>(run_dir: &Path, server: Option<&McpServer>, f: impl FnOnce(&Call<'_>) -> T) -> T {
        let (schema, abort) = (json!({}), AtomicBool::new(false));
        f(&Call { model: "m", effort: "low", prompt: "hi", schema: &schema, schema_name: "s", run_dir, server, timeout: Duration::from_secs(20), abort: &abort })
    }

    #[test]
    fn a_run_is_isolated() {
        let args = |p: &Place, s: Option<&McpServer>| with_call(Path::new("r"), s, |c| arguments(p, c, Path::new("w"), Path::new("s"), Path::new("o")).join(" "));
        let mut p = place(Path::new("nowhere"));
        let a = args(&p, None);
        for f in [
            "--ephemeral",
            "--ignore-user-config",
            "--strict-config",
            "--sandbox read-only",
            "-m m",
            "--disable plugins",
            "model_reasoning_effort=\"low\"",
            "forced_login_method=\"chatgpt\"",
        ] {
            assert!(a.contains(f), "{f}");
        }
        assert!(a.ends_with("--json -") && !a.contains("mcp_servers"));
        p.config_dir = None;
        assert!(!args(&p, None).contains("forced_login_method"), "the person's own sign-in is as they made it");
        let s = McpServer {
            name: "wiki".into(),
            command: "/bin/x".into(),
            args: vec!["serve".into(), "--read-only".into()],
            env: vec![("DIR".into(), "/w".into()), ("ID".into(), "id1".into())],
            tools: vec!["search".into(), "read".into()],
        };
        let a = args(&p, Some(&s));
        for f in [
            "command=\"/bin/x\"",
            "args=[\"serve\", \"--read-only\"]",
            "env={DIR=\"/w\", ID=\"id1\"}",
            "enabled_tools=[\"search\", \"read\"]",
            "default_tools_approval_mode=\"approve\"",
        ] {
            assert!(a.contains(&format!("-c mcp_servers.wiki.{f}")), "{f} in {a}");
        }
    }

    #[test]
    fn its_messages_become_events() {
        let item = |kind: &str, item: Value| event(&json!({ "type": kind, "item": item }));
        let call = ToolCall { id: "i".into(), server: Some("wiki".into()), tool: "read".into(), arguments: json!({ "a": 1 }) };
        let of = |error: Value, status: &str| json!({ "id": "i", "type": "mcp_tool_call", "server": "wiki", "tool": "read", "arguments": { "a": 1 }, "result": { "content": [] }, "error": error, "status": status });
        assert_eq!(item("item.started", of(Value::Null, "in_progress")), Event::ToolStarted(call.clone()));
        let done = |error: Option<&str>| Event::ToolDone { call: call.clone(), content: json!([]), error: error.map(String::from) };
        assert_eq!(item("item.completed", of(Value::Null, "completed")), done(None));
        assert_eq!(item("item.completed", of(json!({ "message": "no" }), "failed")), done(Some("no")));
        assert_eq!(item("item.completed", of(Value::Null, "failed")), done(Some("")));
        assert_eq!(item("item.completed", json!({ "id": "i", "type": "agent_message", "text": "hi" })), Event::Said { id: "i".into(), text: "hi".into() });
        assert_eq!(item("item.updated", json!({ "type": "todo_list" })), Event::Unknown { kind: "item.updated/todo_list".into() });
        assert_eq!(event(&json!({ "type": "thread.started" })), Event::Unknown { kind: "thread.started".into() });
    }

    #[cfg(unix)]
    #[test]
    fn a_call_is_paid_by_codexs_own_sign_in() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("xenonet-harness-codex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("codex");
        // Answers with its message alone, as a Codex that wrote no file; `fail` beside it: a crash.
        let script = r#"#!/bin/sh
cat >/dev/null
[ -f "$(dirname "$0")/fail" ] && exit 9
seen=$(env | sed -n 's/^\(OPENAI_[A-Z_]*\|CODEX_API_KEY\|KEPT\)=.*/\\"\1\\"/p' | sort | paste -sd, -)
echo "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"[$seen]\"}}"
echo '{"type":"turn.completed","usage":{"output_tokens":1}}'
"#;
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut p = place(&dir);
        p.env = TAKEN_OUT.iter().chain([&"KEPT"]).map(|k| (k.to_string(), "1".to_string())).collect();
        let runs = dir.join("runs");
        let run = || with_call(&runs, None, |c| Codex.run(&p, &program, c, &mut |_| {}));
        let a = run().unwrap();
        assert_eq!((a.output, a.usage), (json!(["KEPT"]), json!({ "output_tokens": 1 })));
        std::fs::write(dir.join("fail"), "").unwrap();
        let f = run().unwrap_err();
        assert_eq!((f.kind, f.message.as_str()), (Kind::Crashed, "codex exited with code 9"));
        let left: Vec<_> = std::fs::read_dir(&runs).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["work"], "the call's files are gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_persons_sign_in_is_linked_and_never_copied() {
        let home = std::env::temp_dir().join(format!("xenonet-harness-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = place(&home);
        let (own, theirs) = (home.join("own/auth.json"), home.join("person/auth.json"));
        assert!(!Codex.share_sign_in(&p, true), "the person has none");
        std::fs::create_dir_all(home.join("person")).unwrap();
        std::fs::write(&theirs, "theirs").unwrap();
        // None of its own: linked, so a later sign-in counts at once.
        assert!(Codex.share_sign_in(&p, false));
        assert!(Codex.shares_sign_in(&p));
        assert_eq!(std::fs::read_link(&own).unwrap(), theirs);
        assert!(!Codex.share_sign_in(&p, true), "already");
        // One of its own is left alone until it is refused, and then kept beside the link.
        std::fs::remove_file(&own).unwrap();
        std::fs::write(&own, "own").unwrap();
        assert!(!Codex.share_sign_in(&p, false));
        assert!(!Codex.shares_sign_in(&p));
        assert!(Codex.share_sign_in(&p, true));
        assert_eq!(std::fs::read_link(&own).unwrap(), theirs);
        assert_eq!(std::fs::read_to_string(home.join("own/auth.json.refused")).unwrap(), "own");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs", "the person's file is never touched");
        let _ = std::fs::remove_dir_all(&home);
    }
}
