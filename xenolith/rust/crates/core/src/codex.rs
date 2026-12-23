//! Codex as the agent (agents.rs): the isolated `codex exec` for the curator (an edit plan) and Ask
//! (an answer found with the wiki's read-only tools). It runs as the user, in the curator's own
//! CODEX_HOME, with the user's config, rules, plugins, hooks, apps, memories, shell and web search
//! off, and returns the final message parsed as JSON (--output-schema).
//!
//! The curator's CODEX_HOME needs a sign-in. Without one of its own (or when that one is refused) it
//! uses the person's: a symbolic link to their auth.json, so a new sign-in or a refreshed token
//! counts for both. Never a copy, whose refresh token would go stale with the first refresh on
//! either side, nor a hard link, which Codex refuses to write through. The file is never read here.

use crate::agents::{self, AgentCfg, ModelCfg, ModelError, ModelOut, RunOpts, WIKI_TOOLS, WikiTools};
use crate::reqlog::clip_str;
use crate::text::{display_path, now_ms, random_hex};
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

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

/// The isolated invocation, with Ask's MCP server when there is one.
fn codex_args(cfg: &ModelCfg, work_dir: &Path, schema_file: &Path, out_file: &Path, tools: Option<&WikiTools>) -> Vec<String> {
    let mut a: Vec<String> =
        ["exec", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules", "--strict-config", "--sandbox", "read-only", "-C"].iter().map(|s| s.to_string()).collect();
    a.push(work_dir.to_string_lossy().into_owned());
    a.push("-m".into());
    a.push(cfg.model.clone());
    let mut c = |kv: String| {
        a.push("-c".into());
        a.push(kv);
    };
    c(format!("model_reasoning_effort=\"{}\"", cfg.reasoning_effort));
    for kv in [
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
    ] {
        c(kv.to_string());
    }
    // The curator's own sign-in is to ChatGPT, never an API key. The person's is whatever they
    // use: this setting would sign them out of an API key.
    if !shares_sign_in(&cfg.agents.cfg) {
        c("forced_login_method=\"chatgpt\"".into());
    }
    if let Some(t) = tools {
        a.extend(mcp_args(t));
    }
    for f in FEATURES_OFF {
        a.push("--disable".into());
        a.push(f.into());
    }
    a.extend(["--output-schema".to_string(), schema_file.to_string_lossy().into_owned(), "-o".into(), out_file.to_string_lossy().into_owned(), "--json".into(), "-".into()]);
    a
}

/// A TOML basic string: JSON's escapes are TOML's.
fn toml_str(s: &str) -> String {
    Value::String(display_path(s)).to_string()
}

/// Ask's one MCP server, as config overrides.
fn mcp_args(t: &WikiTools) -> Vec<String> {
    let env: Vec<String> = t.env.iter().map(|(k, v)| format!("{k}={}", toml_str(v))).collect();
    let tools: Vec<String> = WIKI_TOOLS.iter().map(|t| format!("\"{t}\"")).collect();
    [
        format!("mcp_servers.wiki.command={}", toml_str(&t.server.to_string_lossy())),
        "mcp_servers.wiki.args=[\"serve\", \"--read-only\"]".to_string(),
        format!("mcp_servers.wiki.env={{{}}}", env.join(", ")),
        format!("mcp_servers.wiki.enabled_tools=[{}]", tools.join(", ")),
        "mcp_servers.wiki.default_tools_approval_mode=\"approve\"".to_string(),
    ]
    .into_iter()
    .flat_map(|kv| ["-c".to_string(), kv])
    .collect()
}

fn command(cfg: &AgentCfg, program: &Path, args: &[String]) -> Command {
    let mut cmd = agents::command(program, args);
    cmd.env("CODEX_HOME", &cfg.codex_home).env_remove("CODEX_API_KEY").env_remove("OPENAI_API_KEY");
    cmd
}

// ---------------------------------------------------------------- the sign-in

/// Whether the curator's CODEX_HOME uses a sign-in that is not its own.
pub fn shares_sign_in(cfg: &AgentCfg) -> bool {
    std::fs::symlink_metadata(cfg.codex_home.join("auth.json")).is_ok_and(|m| m.file_type().is_symlink())
}

fn link_file(to: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(to, at);
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(to, at); // refused without Developer Mode: the curator then needs its own sign-in
}

/// Links the curator's CODEX_HOME to the person's sign-in when it has none; with `replace`, also in
/// place of its own one, which was refused and is kept beside it. Returns whether it did.
pub fn use_persons_sign_in(cfg: &AgentCfg, replace: bool) -> bool {
    let (own, theirs) = (cfg.codex_home.join("auth.json"), cfg.codex_user_home.join("auth.json"));
    if cfg.codex_home == cfg.codex_user_home || !theirs.is_file() {
        return false;
    }
    let aside = cfg.codex_home.join("auth.json.refused");
    match std::fs::symlink_metadata(&own) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::create_dir_all(&cfg.codex_home);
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

/// `codex login status` in the curator's CODEX_HOME. The exit code is the answer: the words differ
/// between ChatGPT and an API key.
pub fn signed_in(cfg: &AgentCfg, program: &Path) -> bool {
    let _ = std::fs::create_dir_all(&cfg.codex_home);
    let (code, text) = agents::ask_program(command(cfg, program, &["login".into(), "status".into()]));
    code == Some(0) && !text.to_ascii_lowercase().contains("not logged in")
}

/// Signs in, on this terminal: the person's own Codex when the curator can share its sign-in, else
/// the curator's CODEX_HOME.
pub fn sign_in(cfg: &AgentCfg, program: &Path) -> std::io::Result<std::process::ExitStatus> {
    let share = cfg!(unix) || shares_sign_in(cfg);
    let (program, lead) = agents::start_with(program);
    let home = if share { &cfg.codex_user_home } else { &cfg.codex_home };
    std::fs::create_dir_all(home)?;
    Command::new(program).args(lead).arg("login").env("CODEX_HOME", home).env_remove("CODEX_API_KEY").env_remove("OPENAI_API_KEY").status()
}

// ---------------------------------------------------------------- a run

pub(crate) fn run(cfg: &ModelCfg, program: &Path, prompt: &str, o: &mut RunOpts<'_>) -> Result<ModelOut, ModelError> {
    let work_dir = o.run_dir.join("work");
    // Concurrent Ask requests share run_dir. Never truncate a schema another child is reading.
    let run_id = format!("{}-{}", std::process::id(), random_hex(16));
    let schema_file = o.run_dir.join(format!("{}-{run_id}.schema.json", o.schema_name));
    crate::wiki::write_synced(&schema_file, &o.schema.to_string(), true).map_err(|e| ModelError::new("model_error", e.to_string(), 0))?;
    let out_file = o.run_dir.join(format!("out-{run_id}.json"));
    let r = exec(cfg, program, prompt, o, &work_dir, &schema_file, &out_file);
    let _ = std::fs::remove_file(&out_file);
    let _ = std::fs::remove_file(&schema_file);
    r
}

fn exec(cfg: &ModelCfg, program: &Path, prompt: &str, o: &mut RunOpts<'_>, work_dir: &Path, schema_file: &Path, out_file: &Path) -> Result<ModelOut, ModelError> {
    let t0 = now_ms();
    let mut cmd = command(&cfg.agents.cfg, program, &codex_args(cfg, work_dir, schema_file, out_file, o.tools));
    cmd.current_dir(work_dir);
    let mut events: Vec<Value> = vec![];
    let listener = &mut o.on_event;
    let ran = agents::run_child(cmd, prompt, Duration::from_secs_f64(cfg.timeout_seconds.max(1.0)), o.abort, |e| {
        agents::tell(listener, &e);
        events.push(e);
        true
    });
    let ms = now_ms() - t0;
    let usage = events.iter().find(|e| e["type"] == "turn.completed").map(|e| e["usage"].clone()).unwrap_or(Value::Null);
    if o.abort.load(Ordering::SeqCst) {
        return Err(ModelError::new("aborted", "stopped while the model was running", ms));
    }
    if ran.timed_out {
        return Err(ModelError::new("timeout", format!("the model did not answer within {}s", crate::wiki::js_number(cfg.timeout_seconds)), ms));
    }
    let failures: Vec<String> =
        events.iter().filter(|e| e["type"] == "turn.failed" || e["type"] == "error").map(|e| e["error"]["message"].as_str().or_else(|| e["message"].as_str()).unwrap_or("").to_string()).collect();
    if ran.code != 0 {
        let text = failures.iter().cloned().chain([ran.stderr.clone()]).collect::<Vec<_>>().join("\n");
        let kind = if ran.code == -2 { "config" } else { agents::classify(&text) };
        let last_line = ran.stderr.trim().split('\n').next_back().unwrap_or("").to_string();
        let msg = failures.last().filter(|s| !s.is_empty()).cloned().or_else(|| (!last_line.is_empty()).then_some(last_line)).unwrap_or_else(|| format!("codex exited with code {}", ran.code));
        let mut e = ModelError::new(kind, clip_str(&msg, 300), ms);
        e.retry_at = agents::retry_at(&text);
        return Err(e);
    }
    let out = std::fs::read_to_string(out_file).unwrap_or_default();
    let last = if out.trim().is_empty() {
        events.iter().rev().find(|e| e["item"]["type"] == "agent_message").and_then(|e| e["item"]["text"].as_str()).unwrap_or("").to_string()
    } else {
        out.trim().to_string()
    };
    match serde_json::from_str::<Value>(&last) {
        Ok(output) => Ok(ModelOut { output, usage, ms }),
        Err(_) => Err(ModelError::new("bad_output", format!("the model did not return valid JSON ({} chars)", last.encode_utf16().count()), ms)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agents;
    use std::path::PathBuf;

    fn agent_cfg(home: &Path) -> AgentCfg {
        AgentCfg { codex_path: "codex".into(), codex_home: home.join("curator"), codex_user_home: home.join("person"), claude_path: "off".into(), claude_config_dir: None }
    }

    #[test]
    fn isolated_args() {
        let cfg = ModelCfg { model: "m".into(), reasoning_effort: "low".into(), agents: Agents::new(agent_cfg(Path::new("nowhere")), None), timeout_seconds: 1.0 };
        let a = codex_args(&cfg, Path::new("w"), Path::new("s"), Path::new("o"), None).join(" ");
        for f in ["--ephemeral", "--ignore-user-config", "--strict-config", "--sandbox read-only", "-m m", "--disable plugins", "model_reasoning_effort=\"low\"", "forced_login_method=\"chatgpt\""] {
            assert!(a.contains(f), "{f}");
        }
        assert!(a.ends_with("--json -"));
    }

    #[test]
    fn mcp_args_name_this_program_read_only() {
        let t = WikiTools { server: PathBuf::from("/bin/xenolith"), env: vec![("XENOLITH_DIR".into(), "/w".into()), ("XENOLITH_ASK".into(), "id1".into())] };
        let a = mcp_args(&t).join(" ");
        assert!(a.contains("mcp_servers.wiki.command=\"/bin/xenolith\""), "{a}");
        assert!(a.contains("mcp_servers.wiki.args=[\"serve\", \"--read-only\"]"));
        assert!(a.contains("mcp_servers.wiki.env={XENOLITH_DIR=\"/w\", XENOLITH_ASK=\"id1\"}"));
        assert!(a.contains("enabled_tools=[\"context_search\", \"context_read\"]"));
    }

    #[cfg(unix)]
    #[test]
    fn the_persons_sign_in_is_linked_and_never_copied() {
        let home = std::env::temp_dir().join(format!("xenolith-codex-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let cfg = agent_cfg(&home);
        let (own, theirs) = (cfg.codex_home.join("auth.json"), cfg.codex_user_home.join("auth.json"));
        assert!(!use_persons_sign_in(&cfg, true), "the person has none");
        std::fs::create_dir_all(&cfg.codex_user_home).unwrap();
        std::fs::write(&theirs, "theirs").unwrap();
        // None of its own: linked, so a later sign-in counts at once.
        assert!(use_persons_sign_in(&cfg, false));
        assert!(shares_sign_in(&cfg));
        assert_eq!(std::fs::read_link(&own).unwrap(), theirs);
        assert!(!use_persons_sign_in(&cfg, true), "already");
        // One of its own is left alone until it is refused, and then kept beside the link.
        std::fs::remove_file(&own).unwrap();
        std::fs::write(&own, "own").unwrap();
        assert!(!use_persons_sign_in(&cfg, false));
        assert!(!shares_sign_in(&cfg));
        assert!(use_persons_sign_in(&cfg, true));
        assert_eq!(std::fs::read_link(&own).unwrap(), theirs);
        assert_eq!(std::fs::read_to_string(cfg.codex_home.join("auth.json.refused")).unwrap(), "own");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs", "the person's file is never touched");
        let _ = std::fs::remove_dir_all(&home);
    }
}
