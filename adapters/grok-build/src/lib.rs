//! Grok Build's adapter (docs/design/direction.md, "Adapters and
//! surfaces"): its processes, its ways in for live delivery, and its
//! connect through Grok Build's config and hooks files, and where its
//! sessions are written, for the watcher.
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use xenonet_adapter::apps::{app, App};
use xenonet_adapter::connect::{Format, Shared};
use xenonet_adapter::delivery::{self, Finish, Start, StepWays, Ways};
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

// Grok Build: the grok binary its installer puts in ~/.grok/downloads and
// links from ~/.grok/bin (as grok, and as agent, which Cursor's CLI is
// called too, so that name counts only there). npm's package runs its own
// copy, grok-native, beside its bin entry, and a global npm install puts
// grok-<version> in the bin folder of Grok's home, which GROK_HOME can move.
fn program(p: &str, base: &str) -> bool {
    base == "grok"
        || base == "grok.exe"
        || re!(r"^grok-native(\.exe)?$").is_match(base)
        || re!(r"^grok-\d+\.\d+\.\d+[A-Za-z0-9.-]*$").is_match(base)
        || re!(r"^grok-(macos|linux|windows)-(aarch64|arm64|x86_64|x64)(\.exe)?$").is_match(base)
        || re!(r"/\.grok/(bin|downloads)/[^/]+$").is_match(p)
}

// How a run prints what it does: a line of JSON for each event, in Claude
// Code's shapes. `json` prints one object spread over many lines, which a
// log read a line at a time never sees, and only as the run ends.
const OUTPUT: &str = "streaming-messages-json";

// grok -r <id> --output-format <OUTPUT> --prompt-file <file>: Grok Build reads
// a single turn's prompt from a file, which the deliverer writes and adds.
fn resume(id: &str, _: Option<&str>) -> (String, Vec<String>) {
    ("grok".into(), ["-r", id, "--output-format", OUTPUT, "--prompt-file"].into_iter().map(str::to_string).collect())
}

// grok --prompt-file <file> -s <id> --output-format <OUTPUT> [--permission-mode <m>]:
// the prompt comes from the file XenoNet wrote; Grok Build's word for the
// person's own settings is default.
fn start(s: &Start<'_>) -> (String, Vec<String>) {
    let mut args: Vec<String> = ["--prompt-file", s.prompt_file.unwrap_or(""), "-s", s.id, "--output-format", OUTPUT].into_iter().map(str::to_string).collect();
    if let Some(m) = s.mode {
        args.extend(["--permission-mode".to_string(), if m == "manual" { "default" } else { m }.to_string()]);
    }
    ("grok".into(), args)
}

// Its session_id, as Claude Code's stream names one.
fn session_of(log: &str) -> Option<String> {
    delivery::id_under("session_id", log)
}

// A result event, or a line with a result in text. A turn that failed has
// no `result`: Grok Build says why in `errors`. A run has nobody to ask, so
// the first tool that needs a yes ends its turn as cancelled, and that
// call's result is where the tool is named, where Claude Code lists
// `permission_denials` and goes on: such a turn was denied, not failed, and
// its last words are what the session said before it.
fn finish(log: &str) -> Option<Finish> {
    let mut f = delivery::finish_claude_style(log, true)?;
    if !f.error {
        return Some(f);
    }
    let lines: Vec<Value> = log.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect();
    let blocks = |kind: &'static str| lines.iter().filter_map(|v| v["message"]["content"].as_array()).flatten().filter(move |b| b["type"] == kind);
    if f.denied.is_empty() {
        let refused = re!(r"User cancelled the execution for tool `([^`]+)`");
        f.denied = blocks("tool_result").filter_map(|b| refused.captures(b["content"].as_str()?).map(|c| c[1].to_string())).collect();
        f.error = f.denied.is_empty();
    }
    if f.text.is_empty() {
        f.text = if f.error {
            let why = lines.iter().rfind(|v| v["type"] == "result").and_then(|v| v["errors"].as_array());
            why.map(|e| e.iter().map(delivery::clean).collect::<Vec<_>>().join("\n")).unwrap_or_default()
        } else {
            blocks("text").next_back().map(|b| delivery::clean(&b["text"])).unwrap_or_default()
        };
    }
    Some(f)
}

// Whether the session called XenoNet's send tool: by its own name for it,
// xenonet__send, or through use_tool, which is how a model reaches an MCP
// tool its instructions don't list.
fn reported(log: &str) -> bool {
    let send = |n: &Value| n.as_str().is_some_and(|n| n.starts_with("xenonet") && n.ends_with("__send"));
    log.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).any(|v| {
        let blocks = v["message"]["content"].as_array();
        blocks.into_iter().flatten().any(|b| b["type"] == "tool_use" && (send(&b["name"]) || (b["name"] == "use_tool" && send(&b["input"]["tool_name"]))))
    })
}

// grok --max-turns <n>: Grok Build ends its turn after so many answers of its
// model. Its json output is one object at the end, so no step shows sooner.
fn max_steps(n: u32) -> Vec<String> {
    vec!["--max-turns".into(), n.to_string()]
}

mod asked;
pub mod checks;
pub mod connect;
pub mod map;
pub mod reader;
pub mod watch;

/// The adapter.
pub struct Adapter(&'static App);

impl Adapter {
    /// The adapter, as the registry holds one.
    pub fn platform() -> Arc<dyn Platform> {
        Arc::new(Adapter(app("grok").expect("the registry has grok")))
    }
}

impl Platform for Adapter {
    fn app(&self) -> &App {
        self.0
    }

    fn checks(&self) -> Vec<Box<dyn Check>> {
        checks::all()
    }

    fn command(&self) -> Option<Box<dyn xenonet_adapter::platform::Command>> {
        Some(Box::new(checks::Command))
    }

    fn processes(&self) -> Option<Rules> {
        Some(Rules { program, ..Rules::NONE })
    }

    fn delivery(&self) -> Option<Ways> {
        Some(Ways {
            resume: Some(resume),
            start: Some(start),
            prompt_file: true,
            marks: Some("GROK_"),
            session_of: Some(session_of),
            finish: Some(finish),
            reported: Some(reported),
            steps: Some(StepWays { args: Some(max_steps), step: |_| None, reached: delivery::reached_max_turns }),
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
        Some(Box::new(reader::listing::Grok::new(env.root)))
    }

    fn watch(&self, env: &ListerEnv<'_>) -> Vec<WatchSpec> {
        watch::specs(env)
    }

    fn changed(&self, paths: &[PathBuf], cursor: &mut Cursor) -> Vec<SessionEvent> {
        watch::changed(paths, cursor)
    }

    fn counted_words(&self, count: &Value) -> Option<String> {
        asked::counted(count)
    }

    // The map's folder and transcripts.

    fn folder_setting(&self) -> Option<&'static str> {
        Some("grokHome")
    }

    fn transcript_dirs(&self, folder: &str) -> Vec<String> {
        vec![std::path::Path::new(folder).join("sessions").to_string_lossy().into_owned()]
    }

    fn session_files(&self) -> Option<Box<dyn xenonet_adapter::platform::SessionFiles>> {
        Some(Box::new(map::Files))
    }

    // Where its installer links it, ~/.grok/bin, for a service whose PATH
    // doesn't have it (one started at login).
    fn program(&self, _env: &xenonet_adapter::dirs::Env, platform: &str, home: &str, look: &mut dyn xenonet_adapter::dirs::Look) -> Option<String> {
        let file = if platform == "win32" { "grok.exe" } else { "grok" };
        let at = xenonet_os::paths::join_all(&[home, ".grok", "bin", file]);
        look.exists(&at).then_some(at)
    }
}
