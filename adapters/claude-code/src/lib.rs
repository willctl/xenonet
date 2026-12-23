//! Claude Code's adapter (docs/design/direction.md, "Adapters and
//! surfaces"): its processes, its ways in for live delivery, its connect
//! through Claude Code's settings, and what opens its sessions in Claude
//! desktop, and where its sessions are written, for the watcher.
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use xenonet_adapter::apps::{app, App};
use xenonet_adapter::connect::{Format, Shared};
use xenonet_adapter::delivery::{self, Finish, SignIn, Start, StepWays, Ways};
use xenonet_adapter::open::Opener;
use xenonet_adapter::processes::Rules;
use xenonet_adapter::reader::{Lister, ListerEnv, Tailed};
use xenonet_adapter::watch::{Cursor, SessionEvent, WatchSpec};
use xenonet_adapter::{Check, Platform};

/// A pattern compiled once.
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        R.get_or_init(|| regex::Regex::new($p).expect("a pattern that compiles"))
    }};
}

// Claude Code: the CLI, the native install under
// ~/.local/share/claude/versions, or the one Claude desktop runs from its
// claude.app; on Windows claude.exe, but for Claude desktop's own main
// executable, which is called that too: AnthropicClaude\app-<version>\
// claude.exe. The Claude Code Claude desktop runs, from elsewhere in that
// folder, is Claude Code.
fn program(p: &str, base: &str) -> bool {
    base == "claude" || (base == "claude.exe" && !claude_desktop(p)) || re!(r"/claude/versions/[^/]+$").is_match(p)
}

/// Whether a path (with / for \) is Claude desktop's own main executable
/// on Windows.
fn claude_desktop(p: &str) -> bool {
    re!(r"(?i)/AnthropicClaude/app-[^/]+/claude\.exe$").is_match(p)
}

fn script(args: &str) -> bool {
    args.contains("@anthropic-ai/claude-code/cli.js")
}

// claude -p --resume <id> [--settings <listen file>]
fn resume(id: &str, settings: Option<&str>) -> (String, Vec<String>) {
    let mut args = vec!["-p".to_string(), "--resume".to_string(), id.to_string()];
    if let Some(s) = settings {
        args.push("--settings".to_string());
        args.push(s.to_string());
    }
    ("claude".into(), args)
}

// claude -p --session-id <id> --output-format stream-json --verbose
//        [--settings <listen file>] [--permission-mode <m>]
//        --permission-prompt-tool mcp__<server>__permission
// The prompt goes on standard input.
fn start(s: &Start<'_>) -> (String, Vec<String>) {
    let mut args: Vec<String> = ["-p", "--session-id", s.id, "--output-format", "stream-json", "--verbose"].into_iter().map(str::to_string).collect();
    if let Some(f) = s.settings {
        args.extend(["--settings".to_string(), f.to_string()]);
    }
    if let Some(m) = s.mode {
        args.extend(["--permission-mode".to_string(), m.to_string()]);
    }
    args.extend(["--permission-prompt-tool".to_string(), format!("mcp__{}__permission", s.server)]);
    ("claude".into(), args)
}

// claude --version (or -v) only says which Claude Code is installed.
fn probe(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("--version" | "-v"))
}

// A copy of a session a process holds: its whole context under a new id,
// which the stream's first event names.
// claude -p --resume <id> --fork-session --output-format stream-json --verbose [--settings <listen file>]
fn fork(id: &str, settings: Option<&str>) -> (String, Vec<String>) {
    let mut args: Vec<String> = ["-p", "--resume", id, "--fork-session", "--output-format", "stream-json", "--verbose"].into_iter().map(str::to_string).collect();
    if let Some(s) = settings.filter(|s| !s.is_empty()) {
        args.push("--settings".into());
        args.push(s.to_string());
    }
    ("claude".into(), args)
}

// A turn XenoNet runs asks its permission prompts of you through the
// xenonet MCP server's permission tool, as a started session does.
fn permission_tool(server: &str) -> Vec<String> {
    vec!["--permission-prompt-tool".into(), format!("mcp__{server}__permission")]
}

// Whether a run's output says Claude Code isn't signed in, in Claude Code's
// own words alone: a plain line, a result that is an error, or the error an
// event carries. A session can say or read the same words (a file that
// holds them, say), and that is not a refusal. A call tried again (a system
// event) isn't one yet, and a line cut short of its JSON is nobody's word.
fn signed_out(log: &str) -> bool {
    let refused = |s: &str| {
        re!(r"(?i)not logged in|oauth (session|token) (has )?expired|please run /login|invalid api key|authentication_(error|failed)|token has expired|login required").is_match(s)
    };
    log.lines().map(str::trim).any(|line| {
        if !line.starts_with('{') {
            return refused(line);
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return false };
        let kind = v.get("type").and_then(Value::as_str);
        let error = v.get("is_error").and_then(Value::as_bool) == Some(true) || v.get("subtype").and_then(Value::as_str).is_some_and(|s| s.starts_with("error"));
        let said: &[&str] = match kind {
            Some("result") if error => &["error", "errors", "result"],
            Some("system") => &[],
            _ => &["error"],
        };
        said.iter().filter_map(|k| v.get(k)).any(|w| refused(&w.to_string()))
    })
}

// claude --max-turns <n>, which --help doesn't list (2.1.357 takes it): Claude
// Code ends its turn after so many answers of its model, with a result
// `error_max_turns`, or in text "Error: Reached max turns (n)". It counts its
// own answers; a subagent's are counted by XenoNet alone (`step`).
fn max_steps(n: u32) -> Vec<String> {
    vec!["--max-turns".into(), n.to_string()]
}

// An answer of the model, by its message's id: the stream has a line for each
// block of one, all with the same id.
fn step(line: &str) -> Option<String> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    (v["type"] == "assistant").then(|| v["message"]["id"].as_str().map(str::to_string))?
}

// Its session_id: the stream's first event, or its result.
fn session_of(log: &str) -> Option<String> {
    delivery::id_under("session_id", log)
}

// A stream's result event.
fn finish(log: &str) -> Option<Finish> {
    delivery::finish_claude_style(log, false)
}

// Claude Code's limits reading: its five-hour and seven-day percents, each
// with its reset; none while the reading is stale.
fn plan_used(c: Option<&Value>, now: f64) -> Option<Vec<f64>> {
    if !xenonet_text::text::truthy(c) || xenonet_text::text::truthy(c.and_then(|c| c.get("stale"))) {
        return None;
    }
    let mut pcts = Vec::new();
    for k in ["fiveHour", "sevenDay"] {
        if let Some(p) = delivery::finite(c.and_then(|c| c.get(k))) {
            if !delivery::reset_passed(c.and_then(|c| c.get("resets")).and_then(|r| r.get(k)), now) {
                pcts.push(p);
            }
        }
    }
    Some(pcts)
}

// claude --dangerously-load-development-channels server:<name>
fn channel_command(server: &str) -> String {
    format!("claude --dangerously-load-development-channels server:{server}")
}

// Listening after each turn: a session started with these settings has a
// Stop hook that waits for a message for up to `seconds` once a turn ends,
// and hands it over. Claude Code ends a turn its Stop hooks have carried on
// eight times in a row without a tool call, and drops what the hook answered
// then, a message XenoNet counts as handed over: the cap is raised past what
// the wake budget lets through in an hour.
fn listen_settings(port: f64, seconds: f64) -> Value {
    let text = xenonet_text::json::number_string;
    let url = format!("http://127.0.0.1:{}/api/hook/claude/listen?seconds={}", text(port), text(seconds));
    serde_json::json!({
        "env": { "CLAUDE_CODE_STOP_HOOK_BLOCK_CAP": "100" },
        "hooks": { "Stop": [{ "hooks": [{ "type": "http", "url": url, "timeout": xenonet_text::json::number(seconds + 30.0) }] }] },
    })
}

// claude --settings <listen file>
fn listen_command(file: &str) -> String {
    format!("claude --settings {file}")
}

/// The variable XenoNet's runs sign in with (`claude setup-token`), which a
/// sandboxed run's commands must not be given.
pub(crate) const SIGN_IN_VARIABLE: &str = "CLAUDE_CODE_OAUTH_TOKEN";

/// The variable that makes Claude Code read that token from a descriptor
/// (up to a newline) and delete the variable, as of 2.1.357.
pub(crate) const SIGN_IN_FD_VARIABLE: &str = "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR";

mod asked;
pub mod checks;
pub mod connect;
mod connectors;
pub mod map;
mod open;
pub mod reader;
pub mod sandbox;
pub mod usage;
pub mod watch;

/// The adapter.
pub struct Adapter(&'static App);

impl Adapter {
    /// The adapter, as the registry holds one.
    pub fn platform() -> Arc<dyn Platform> {
        Arc::new(Adapter(app("claude").expect("the registry has claude")))
    }
}

impl Platform for Adapter {
    fn app(&self) -> &App {
        self.0
    }

    fn checks(&self) -> Vec<Box<dyn Check>> {
        checks::all()
    }

    fn plan_usage(&self) -> Option<Box<dyn xenonet_adapter::plan_usage::PlanUsage>> {
        Some(Box::new(usage::Anthropic))
    }

    fn connectors(&self, desktop_dir: &str) -> Vec<(String, String)> {
        connectors::declared(desktop_dir)
    }

    fn command(&self) -> Option<Box<dyn xenonet_adapter::platform::Command>> {
        Some(Box::new(checks::COMMAND))
    }

    fn processes(&self) -> Option<Rules> {
        Some(Rules { program, script: Some(script), pins_by_hook: true, ..Rules::NONE })
    }

    fn opener(&self) -> Option<Opener> {
        Some(open::opener())
    }

    fn delivery(&self) -> Option<Ways> {
        Some(Ways {
            resume: Some(resume),
            start: Some(start),
            probe: Some(probe),
            marks: Some("CLAUDE"),
            channel: true,
            fork: Some(fork),
            permission_tool: Some(permission_tool),
            tool_timeout: Some("MCP_TOOL_TIMEOUT"),
            sign_in: Some(SignIn { variable: SIGN_IN_VARIABLE, fd_variable: Some(SIGN_IN_FD_VARIABLE), signed_out }),
            session_of: Some(session_of),
            finish: Some(finish),
            reported: Some(delivery::reported_claude_style),
            plan_used: Some(plan_used),
            version: Some(("claude", &["--version"])),
            channel_command: Some(channel_command),
            listen_settings: Some(listen_settings),
            listen_command: Some(listen_command),
            sandbox: Some(sandbox::ways()),
            steps: Some(StepWays { args: Some(max_steps), step, reached: delivery::reached_max_turns }),
            ..Ways::default()
        })
    }

    fn connect(&self, app: &App, shared: &Shared) -> Option<Box<dyn Format>> {
        Some(connect::format(app, shared))
    }

    fn tailed(&self) -> Option<Box<dyn Tailed>> {
        Some(Box::new(reader::Reader::new()))
    }

    fn lister(&self, env: &ListerEnv<'_>) -> Option<Box<dyn Lister>> {
        Some(Box::new(reader::listing::Claude::new(env.root, env.desktop_dir)))
    }

    fn watch(&self, env: &ListerEnv<'_>) -> Vec<WatchSpec> {
        watch::specs(env)
    }

    fn changed(&self, paths: &[PathBuf], cursor: &mut Cursor) -> Vec<SessionEvent> {
        watch::changed(paths, cursor)
    }

    fn ask(&self, a: &xenonet_adapter::platform::Ask<'_>) -> Option<(String, Vec<String>)> {
        Some(asked::ask(a))
    }

    fn counted_words(&self, count: &Value) -> Option<String> {
        asked::counted(count)
    }

    fn scratch(&self) -> Option<xenonet_adapter::platform::Scratch> {
        Some(asked::scratch())
    }

    // The map's folder, transcripts, renames and sign-in.

    fn folder_setting(&self) -> Option<&'static str> {
        Some("claudeProjectsDir")
    }

    fn transcript_dirs(&self, folder: &str) -> Vec<String> {
        vec![folder.to_string()]
    }

    fn sign_in_vars(&self) -> Vec<&'static str> {
        // `claude auth status` names each USE_ provider and the API key rather
        // than its folder's sign-in when they're set (2.1.357).
        [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_CUSTOM_HEADERS",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_USE_MANTLE",
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
        ]
        .to_vec()
    }

    fn refuse_args(&self) -> Vec<String> {
        // Claude Code's own switch for permission deny rules, which join
        // those of its settings.
        ["--disallowedTools", "Bash(git commit:*)", "Bash(git push:*)", "Bash(gh:*)"].map(String::from).to_vec()
    }

    fn root_paths(&self, root: &str) -> Option<xenonet_adapter::platform::RootPaths> {
        Some(xenonet_adapter::platform::RootPaths { folder: xenonet_os::paths::join(root, "projects"), signin: xenonet_os::paths::join(root, ".claude.json") })
    }

    fn root_candidates(&self, home: &str, look: &mut dyn xenonet_adapter::dirs::Look) -> Vec<String> {
        xenonet_adapter::platform::sibling_roots(home, ".claude", &["projects", ".claude.json", ".credentials.json"], look)
    }

    fn session_files(&self) -> Option<Box<dyn xenonet_adapter::platform::SessionFiles>> {
        Some(Box::new(map::Files))
    }

    fn renames(&self) -> bool {
        true
    }

    fn signin(&self) -> Option<xenonet_adapter::platform::Signin> {
        Some(map::signin())
    }
}

#[cfg(test)]
mod tests {
    use super::{delivery, listen_settings, max_steps, signed_out, step};
    use serde_json::json;

    #[test]
    fn a_listening_sessions_stop_hook_outlasts_its_wait() {
        let listen = listen_settings(47840.0, 300.0);
        assert_eq!(listen["hooks"]["Stop"][0]["hooks"][0]["timeout"], json!(330));
        // Without it, Claude Code drops the ninth message in a row.
        assert_eq!(listen["env"], json!({ "CLAUDE_CODE_STOP_HOOK_BLOCK_CAP": "100" }));
    }

    #[test]
    fn a_run_is_signed_out_by_what_claude_code_says_and_never_by_what_its_session_reads_or_says() {
        let read = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"Not logged in. Please run /login: invalid api key, authentication_error"}]},"tool_use_result":{"stdout":"OAuth token expired"}}"#;
        let said = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"It prints Not logged in when the token has expired."}]}}"#;
        let done = r#"{"type":"result","subtype":"success","is_error":false,"result":"The words are: Not logged in"}"#;
        assert!(!signed_out(&[read, said, done].join("\n")));
        // A line cut at the log's limit is still the session's, not Claude Code's.
        assert!(!signed_out(&read[..read.len() - 60]));
        let retry = r#"{"type":"system","subtype":"api_retry","attempt":1,"error":"authentication_failed"}"#;
        assert!(!signed_out(retry), "it is tried again");

        for refused in [
            "Not logged in \u{b7} Please run /login",
            "Error: OAuth session expired. Please run /login",
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in \u00b7 Please run /login"}"#,
            r#"{"type":"result","subtype":"error_during_execution","errors":["Invalid API key"]}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Please sign in"}]},"error":"authentication_failed"}"#,
            r#"{"type":"error","error":{"type":"authentication_error","message":"no"}}"#,
        ] {
            assert!(signed_out(&format!("{read}\n{refused}\n")), "{refused}");
        }
    }

    #[test]
    fn a_runs_steps_are_the_answers_of_its_model_and_its_end_at_the_limit_is_its_own_word() {
        // Claude Code 2.1.357's stream with --max-turns 2, cut to what is read.
        let run = r#"{"type":"system","subtype":"init","session_id":"0190d3e0-0000-7000-8000-00000000ab01"}
{"type":"assistant","message":{"id":"msg_1","content":[{"type":"text","text":"Reading."}]},"parent_tool_use_id":null}
{"type":"assistant","message":{"id":"msg_1","content":[{"type":"tool_use","name":"Read"}]},"parent_tool_use_id":null}
{"type":"user","message":{"content":[{"type":"tool_result"}]},"parent_tool_use_id":null}
{"type":"assistant","message":{"id":"msg_2","content":[{"type":"tool_use","name":"Read"}]},"parent_tool_use_id":"toolu_1"}
{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":3,"errors":["Reached maximum number of turns (2)"]}"#;
        assert_eq!(run.lines().filter_map(step).collect::<Vec<_>>(), ["msg_1", "msg_1", "msg_2"], "one answer in two lines has one id, and a subagent's counts");
        assert!(delivery::reached_max_turns(run) && delivery::finish_claude_style(run, false).unwrap().error);
        assert!(delivery::reached_max_turns("Error: Reached max turns (2)"), "in text, as a resumed turn answers");
        for other in [
            "It said: Error: Reached max turns (2)",
            "Error: Reached max turns (many)",
            r#"{"type":"result","subtype":"success","result":"error_max_turns"}"#,
            r#"{"type":"user","subtype":"error_max_turns"}"#,
        ] {
            assert!(!delivery::reached_max_turns(other), "{other}");
        }
        assert_eq!(max_steps(40), ["--max-turns", "40"]);
    }
}
