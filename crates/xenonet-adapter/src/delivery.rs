//! How live delivery reaches an app's sessions: the ways in an adapter
//! gives for its app, which the engine's router picks from.

use serde_json::Value;

/// The command for one headless turn of a session whose process has gone,
/// given the session's id and the settings file the turn listens with (if
/// any): the program and its arguments.
pub type Resume = fn(&str, Option<&str>) -> (String, Vec<String>);

/// What a new session is started with: what its adapter's `Starter` has
/// to make the command from.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// The session's id, a UUID XenoNet picks so the answer can name it at
    /// once.
    pub id: &'a str,
    /// The folder it starts in.
    pub cwd: &'a str,
    /// The permission mode asked for; None is the person's own settings.
    pub mode: Option<&'a str>,
    /// The settings file the session listens for messages with after each
    /// turn, for an app that takes one.
    pub settings: Option<&'a str>,
    /// The xenonet MCP server's name in the app's settings, whose
    /// permission tool answers the session's prompts.
    pub server: &'a str,
    /// Where the first prompt was written, for an app that reads it from a
    /// file (`Ways::prompt_file`).
    pub prompt_file: Option<&'a str>,
}

/// What a sandboxed run is held to: it writes only in `folder` (its working
/// folder), reads none of `home` but the folder, and reaches the network
/// only at `domains` (none: not at all).
#[derive(Clone, Copy, Debug)]
pub struct Plan<'a> {
    pub folder: &'a str,
    pub home: &'a str,
    pub domains: &'a [String],
    /// XenoNet's port and the xenonet command, which its hooks and its MCP
    /// server in the run go through.
    pub port: &'a str,
    pub bin: &'a str,
    /// The run's own temp folder, for an app that is given one
    /// (`SandboxWays::temp_var`).
    pub temp: Option<&'a str>,
    /// Files outside the folder the run may read all the same: the
    /// person's own git config, without which git doesn't run.
    pub reads: &'a [String],
    /// The run isn't the person's own, or its session was reached by a
    /// network not shown everything: the folder's agent instruction files
    /// (`CLAUDE.md`, `AGENTS.md` and the like) can't be written by it, since
    /// a session of any app that opens the folder later reads them as
    /// the person's own instructions.
    pub guarded: bool,
    /// What the folder's instruction files import with `@path`, which a
    /// guarded run can't write either (they may not exist yet).
    pub imports: &'a [String],
}

/// The files a sandboxed run is started with, for an app whose sandbox is
/// settings.
#[derive(Clone, Copy, Debug)]
pub struct SandboxFiles<'a> {
    pub plan: Plan<'a>,
    /// The one settings file the run loads, instead of the user's, the
    /// project's and the local ones.
    pub settings: &'a str,
    /// The one MCP configuration the run loads: XenoNet's server.
    pub mcp: &'a str,
    /// XenoNet's MCP server's name in the app's settings.
    pub server: &'a str,
    /// The run isn't the person's own: a start for someone else (a session,
    /// an actor, another machine, a delegation, an intent). The app's own
    /// permission mode is then never one a resumed session brings back.
    pub not_own: bool,
}

/// The files of one sandboxed run: its settings (given the plan, the
/// settings a session listens with, and XenoNet's server's name) and its MCP
/// configuration.
pub type SandboxMake = fn(&Plan<'_>, Option<&Value>, &str) -> (Value, Value);

/// What a run in a cell holds its app's own sandbox to, inside the cell:
/// every path is the cell's, never the host's.
#[derive(Clone, Copy, Debug)]
pub struct CellSettingsPlan<'a> {
    /// The project folder as the cell has it: the one place a command writes.
    pub folder: &'a str,
    /// The run's home folder in the cell, which holds the app's own
    /// configuration and which a command may not read.
    pub home: &'a str,
    /// The run's own temp folder in the cell.
    pub temp: &'a str,
    /// The domains the run may reach: none unless the person named some.
    pub domains: &'a [String],
    /// Whether the copy staged for the cell has `.git` as a folder (not a
    /// file, as a linked worktree has, and not missing). Taken from the
    /// staged copy, never from the host's folder.
    pub git_is_folder: bool,
    /// The `PATH` a command in the cell gets: the image's own folders.
    pub path: &'a str,
    /// Whether the run signs in with a login of the cell's own (a ChatGPT
    /// session kept as a file) and not with a key it is handed in its
    /// environment: an app that has only a key ignores it.
    pub chatgpt: bool,
}

/// The settings file of one run in a cell (see `SandboxWays::cell`).
pub type CellSettingsMake = fn(&CellSettingsPlan<'_>) -> Value;

/// How an app runs in a cell: the files that hold its run to the cell's
/// rules, and how its output says it is not signed in.
#[derive(Clone, Copy, Debug)]
pub struct CellWays {
    /// The settings file of one run in the cell, with the app's own sandbox
    /// on, no hooks and no servers, and guest paths only.
    pub settings: CellSettingsMake,
    /// Whether the settings are TOML (written with `toml_text`), not JSON.
    pub toml: bool,
    /// For an app that has one: the file of requirements that no project
    /// file can widen (TOML, root-owned, beside the settings).
    pub requirements: Option<CellSettingsMake>,
    /// Whether a run's output says the key or token it was given is missing
    /// or was refused.
    pub signed_out: fn(&str) -> bool,
    /// Where the credential store keeps the key or token XenoNet's runs of
    /// the app in a cell sign in with. The store takes names without quotes
    /// or backslashes.
    pub sign_in_target: &'static str,
    /// What a person is told to do when a start has none, finishing "A start
    /// of the app in a cell signs in with the sign-in XenoNet's runs of it
    /// use, and there is none."
    pub sign_in_how: &'static str,
}

/// A value written as TOML, for the settings of an app that reads TOML:
/// scalars and arrays first, then each table under its own heading
/// (`[a.b]`), in the order the value holds them. An empty table is written
/// as its heading alone. Null is left out. Only what a settings file holds:
/// strings, numbers, booleans, arrays of those and tables.
pub fn toml_text(v: &Value) -> String {
    use std::fmt::Write as _;
    fn key(k: &str) -> String {
        if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            k.to_owned()
        } else {
            serde_json::to_string(k).unwrap_or_default()
        }
    }
    fn scalar(v: &Value) -> String {
        match v {
            Value::Array(items) => format!("[{}]", items.iter().map(scalar).collect::<Vec<_>>().join(", ")),
            other => other.to_string(),
        }
    }
    fn table(path: &[String], map: &serde_json::Map<String, Value>, out: &mut String) {
        if !path.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "[{}]", path.join("."));
        }
        for (k, v) in map.iter().filter(|(_, v)| !v.is_object() && !v.is_null()) {
            let _ = writeln!(out, "{} = {}", key(k), scalar(v));
        }
        for (k, v) in map.iter().filter(|(_, v)| v.is_object()) {
            let mut inner = path.to_vec();
            inner.push(key(k));
            if let Some(m) = v.as_object() {
                table(&inner, m, out);
            }
        }
    }
    let mut out = String::new();
    if let Some(m) = v.as_object() {
        table(&[], m, &mut out);
    }
    out
}

/// How an app's own sandbox is driven. An app without one has no
/// `Ways::sandbox`, and a sandboxed start of it is refused.
#[derive(Clone, Copy, Debug)]
pub struct SandboxWays {
    /// Why a sandboxed start can't run (in words), given whether this is
    /// native Windows: None when it can.
    pub unavailable: fn(&Plan<'_>, bool) -> Option<String>,
    /// For an app whose sandbox is settings: the settings file of one run
    /// (the sandbox's keys, the permission rules that hold what the sandbox
    /// doesn't cover, and XenoNet's hooks), with `listen` the settings a
    /// session listens with, merged in; and the MCP configuration that
    /// holds XenoNet's server only, named `server`.
    pub files: Option<SandboxMake>,
    /// What a sandboxed run's answer and first prompt say it may reach,
    /// beyond its folder: the words for the domains.
    pub words: fn(&Plan<'_>) -> String,
    /// The arguments of a turn of the app (a start, a resumed turn or a
    /// copy), as they are without the sandbox, made to run in it with the
    /// run's files. A resumed turn of a sandboxed session is sandboxed too.
    pub turn: fn(&SandboxFiles<'_>, Vec<String>) -> Vec<String>,
    /// Whether the app's sandbox lets its commands read the whole disk
    /// (Codex's can't deny reads). A run's last words can carry any file it
    /// reads, so such a sandbox isn't enough for a run that isn't the
    /// person's own: those starts are refused.
    pub reads_whole_disk: bool,
    /// The variable that names the app's temp folder, for an app whose
    /// sandbox lets a command write in that folder when it is shared by
    /// every session of the user: each sandboxed run is given one of its
    /// own in it.
    pub temp_var: Option<&'static str>,
    /// For an app that can run inside a cell: how it does. None for an app
    /// that can't.
    pub cell: Option<CellWays>,
}

/// The command that starts a new session with a first prompt: the program
/// and its arguments. The prompt goes on standard input, or in
/// `Start::prompt_file`, never as an argument.
pub type Starter = fn(&Start<'_>) -> (String, Vec<String>);

/// Whether these arguments to the app's CLI only ask its version: a probe
/// a standing delegation covers without a question.
pub type Probe = fn(&[String]) -> bool;

/// An app's ways in.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ways {
    /// Its headless resume, if it has one.
    pub resume: Option<Resume>,
    /// How a new session of it is started, if XenoNet starts them.
    pub start: Option<Starter>,
    /// The app reads a turn's prompt from a file XenoNet writes, not from
    /// standard input.
    pub prompt_file: bool,
    /// Its version probe, if a delegation covers one.
    pub probe: Option<Probe>,
    /// The start of the variables that mark a process as one of the app's
    /// sessions, which a resumed turn leaves out; where the app keeps its
    /// sessions (the registry's roots.env) stays.
    pub marks: Option<&'static str>,
    /// A session started with XenoNet as a channel takes messages pushed
    /// into it.
    pub channel: bool,
    /// The app's own server takes a message for a session, which the
    /// router reaches through its adapter's `Platform::server`.
    pub server: bool,
    /// The command for one turn of a copy of a session that a process
    /// holds (its whole context under a new id, which the run's output
    /// names), for an app that copies one.
    pub fork: Option<Resume>,
    /// The arguments that have a turn XenoNet runs ask its permission
    /// prompts of you through the xenonet MCP server of this name, for an
    /// app that takes a permission prompt tool.
    pub permission_tool: Option<fn(&str) -> Vec<String>>,
    /// The variable that says how long the app waits on an MCP tool call,
    /// for an app that cuts one short: a run XenoNet starts waits past the
    /// permission tool's hold.
    pub tool_timeout: Option<&'static str>,
    /// For an app whose unattended runs sign in with the token you gave
    /// XenoNet's runs (`xenonet runs sign-in`): the variable that hands it
    /// to them, and whether a run's output says the app isn't signed in.
    pub sign_in: Option<SignIn>,
    /// The app picks a new session's id itself, which its run's output
    /// names (`session_of`), rather than taking the one XenoNet picks.
    pub picks_id: bool,
    /// Why a start of the app can't ask for a permission mode, for an app
    /// that takes its own.
    pub no_mode: Option<&'static str>,
    /// The session a run's output names, by the app's own id for it.
    pub session_of: Option<fn(&str) -> Option<String>>,
    /// The last turn that ended in these lines of a run's output, if any
    /// ended.
    pub finish: Option<fn(&str) -> Option<Finish>>,
    /// Whether the session called XenoNet's send tool in these lines of
    /// its output.
    pub reported: Option<Says>,
    /// How full the app's plan is, from its own reading in the live
    /// snapshot's limits (the registry's `limits` names it): the percents
    /// of its windows that haven't reset by `now`, or None when the
    /// reading isn't there or isn't fresh.
    pub plan_used: Option<PlanUsed>,
    /// The program and arguments that ask the app's version, for the live
    /// setup.
    pub version: Option<(&'static str, &'static [&'static str])>,
    /// The command that starts a session with XenoNet's MCP server (by its
    /// name) as a channel, for an app with channels.
    pub channel_command: Option<fn(&str) -> String>,
    /// What that settings file holds, in the app's own format: a session
    /// started with it listens at XenoNet's port for up to these seconds
    /// after each turn.
    pub listen_settings: Option<fn(f64, f64) -> Value>,
    /// The command that starts a session listening after each turn with
    /// a settings file (its path, quoted for a shell).
    pub listen_command: Option<fn(&str) -> String>,
    /// The alias that starts the app so that XenoNet reaches its server,
    /// for an app whose own server takes messages.
    pub server_alias: Option<&'static str>,
    /// How the app's own sandbox is driven, if XenoNet can drive one.
    pub sandbox: Option<SandboxWays>,
    /// How a run's steps (the answers its model gave) are held to a limit.
    /// None for an app with neither a switch nor output that shows them,
    /// whose runs have their time limit alone.
    pub steps: Option<StepWays>,
}

/// How an app's runs are held to a number of steps: by the app itself where
/// it takes a limit, and by XenoNet, which counts what the run prints.
#[derive(Clone, Copy, Debug)]
pub struct StepWays {
    /// The arguments that have the app end its turn after so many.
    pub args: Option<fn(u32) -> Vec<String>>,
    /// The step a line of a run's output belongs to, by the app's own id: a
    /// step can take more than one line.
    pub step: fn(&str) -> Option<String>,
    /// Whether the output says the app ended the turn at that limit.
    pub reached: Says,
}

/// Whether lines of a run's output say something.
pub type Says = fn(&str) -> bool;

/// See `Ways::plan_used`.
pub type PlanUsed = fn(Option<&Value>, f64) -> Option<Vec<f64>>;

/// How an app's unattended runs sign in.
#[derive(Clone, Copy, Debug)]
pub struct SignIn {
    /// The variable that hands a run the token.
    pub variable: &'static str,
    /// The variable that tells the app to read the token from a descriptor
    /// instead, which keeps it out of the environment (unix only): the
    /// number it holds is the descriptor.
    pub fd_variable: Option<&'static str>,
    /// Whether a run's output says the app isn't signed in.
    pub signed_out: fn(&str) -> bool,
}

/// How the end of one turn of a started run reads in its output: what the
/// session said last, whether it failed, and the tools it was denied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finish {
    pub text: String,
    pub error: bool,
    pub denied: Vec<String>,
}

// ---------- reading a run's output, as more than one app writes it ----------

/// Whether text is a UUID, as a run's output names a session.
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// The first UUID under `key` in a run's lines of JSON.
pub fn id_under(key: &str, log: &str) -> Option<String> {
    for line in log.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        if let Some(id) = v.get(key).and_then(Value::as_str).filter(|id| is_uuid(id)) {
            return Some(id.to_string());
        }
    }
    None
}

/// A text field of a run's event, trimmed; "" for one that isn't text.
pub fn clean(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

/// The last turn that ended in a run's output in Claude Code's shape: a
/// stream's `result` event, or with `bare`, any line whose `result` is
/// text (Grok Build prints one).
pub fn finish_claude_style(log: &str, bare: bool) -> Option<Finish> {
    let mut out = None;
    for line in log.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "result" || (bare && v.get("result").is_some_and(Value::is_string)) {
            let denied = v
                .get("permission_denials")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|d| d.get("tool_name").and_then(Value::as_str)).map(str::to_string).collect())
                .unwrap_or_default();
            let error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false) || v.get("subtype").and_then(Value::as_str).is_some_and(|t| t.starts_with("error"));
            out = Some(Finish { text: clean(&v["result"]), error, denied });
        }
    }
    out
}

/// Whether a run's output says that the app ended its turn at the number of
/// steps it was given: Claude Code's and Grok Build's result, or the line
/// either prints when it answers in text (nothing else is on that line).
pub fn reached_max_turns(log: &str) -> bool {
    log.lines().map(str::trim).any(|line| {
        if line.starts_with('{') {
            return serde_json::from_str::<Value>(line).is_ok_and(|v| v["type"] == "result" && v["subtype"] == "error_max_turns");
        }
        line == "Error: max turns reached" || line.strip_prefix("Error: Reached max turns (").and_then(|n| n.strip_suffix(')')).is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

/// Whether a run's output in Claude Code's shape has the session call
/// XenoNet's send tool (`mcp__xenonet…__send`).
pub fn reported_claude_style(log: &str) -> bool {
    log.lines().any(|line| {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return false };
        v["message"]["content"]
            .as_array()
            .is_some_and(|c| c.iter().any(|b| b["type"] == "tool_use" && b["name"].as_str().is_some_and(|n| n.starts_with("mcp__xenonet") && n.ends_with("__send"))))
    })
}

/// Number(x) of a plan reading's field; NaN for one that isn't there.
pub fn reading_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(v @ Value::String(_)) => xenonet_text::text::to_number(Some(v)),
        Some(_) => f64::NAN,
    }
}

/// `x && x <= now`: a plan window's reset that's passed.
pub fn reset_passed(x: Option<&Value>, now: f64) -> bool {
    xenonet_text::text::truthy(x) && reading_number(x) <= now
}

/// A plan reading's percent, when it's a finite number.
pub fn finite(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_value_is_written_as_toml_with_scalars_first_then_each_table() {
        let v = json!({
            "mode": "workspace-write",
            "on": false,
            "n": 3,
            "list": ["a", "b\"c"],
            "none": [],
            "skipped": null,
            "first": { "x": "1", "deep": { "y": true } },
            "empty": {},
            "set": { "A_B": "/dev/null", "odd key": "v" },
            "later": 1,
        });
        assert_eq!(
            toml_text(&v),
            "mode = \"workspace-write\"\non = false\nn = 3\nlist = [\"a\", \"b\\\"c\"]\nnone = []\nlater = 1\n\n[first]\nx = \"1\"\n\n[first.deep]\ny = true\n\n[empty]\n\n[set]\nA_B = \"/dev/null\"\n\"odd key\" = \"v\"\n"
        );
        assert_eq!(toml_text(&json!({})), "");
    }
}
