//! The registry of apps XenoNet knows sessions of, and what's fixed about
//! each (its numbat names, vendor products, folder, context window, account
//! and plan limits, signing team, hook events, edit tools and capabilities),
//! as app/v1 describes an entry.
//!
//! The entries are src/apps.json, embedded here and read once into typed
//! entries. The page keeps the same list in src/shared/apps.js;
//! `node scripts/apps.mjs --check` fails when the two differ.

use serde_json::{Map, Value};
use std::sync::OnceLock;

/// An app, as its entry in core/apps.js has it. What an entry leaves out is
/// empty or None.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    /// The names numbat records its runs under.
    pub numbat: Vec<String>,
    /// Its vendor products, `<vendor>/<product>`.
    pub products: Vec<String>,
    pub roots: Option<Roots>,
    /// Its context window, until a transcript says otherwise.
    pub context: Option<f64>,
    /// The kind of account it runs under (identity/v1).
    pub identity: Option<String>,
    /// Its plan limits, as live/snapshot/v1's limits name them.
    pub limits: Option<String>,
    /// The developer team that signs it (codesign's TeamIdentifier).
    pub team: Option<String>,
    /// The version its readers were last checked against: what their golden
    /// files and parsers were written and tested for.
    pub checked: Option<String>,
    pub connect: Option<Connect>,
    /// For a native reader, the tools whose calls are edits.
    pub edit_tools: Vec<String>,
    /// What XenoNet can do with it at most: lines, sessions, native,
    /// connect, delivery, processes, caller, open.
    pub has: Vec<String>,
    /// The map's stats count its sessions, under its id.
    pub counted: bool,
    /// The arguments that run one turn with the prompt after them, for an
    /// agent an OpenShell sandbox runs.
    pub headless: Option<Vec<String>>,
    /// The command that runs it as an ACP v1 agent, for an app XenoNet
    /// starts sessions of over ACP (`Platform::acp` finds its program).
    pub acp: Option<Acp>,
    /// As a candidate for a routing suggestion: its place among the
    /// candidates and what it's good for.
    pub routing: Option<Routing>,
    /// Its own server lists the MCP servers it runs and their catalogs.
    pub mcp_status: bool,
    /// What no actor may pass for.
    pub reserved: Option<Reserved>,
    /// Its sessions report what they spent, which the spend view shows
    /// under its name.
    pub reports_spend: bool,
    /// XenoNet runs turns of its own with it (the narration, the sort of
    /// the projects folder), whose picks name it as theirs.
    pub sorts: bool,
    /// How a handoff carries a session of it or to it, where it isn't as
    /// for any other app.
    pub handoff: Handoff,
}

/// The command that runs an app as an ACP agent over its standard input
/// and output: the program by its name, and its arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Acp {
    pub command: String,
    pub args: Vec<String>,
}

/// How a handoff carries a session: the entries of its transcript read
/// for one of the app's sessions, and the characters of where the work
/// left off that a brief for the app keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handoff {
    pub entries: f64,
    pub clip: usize,
}

impl Default for Handoff {
    fn default() -> Self {
        Handoff { entries: 80.0, clip: 1500 }
    }
}

/// What no actor may pass for of an app: the names it goes by and its
/// makers, which no actor's name or product reads as, and the actor slugs
/// kept for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reserved {
    pub names: Vec<String>,
    pub makers: Vec<String>,
    pub slugs: Vec<String>,
}

/// An app as a candidate for a routing suggestion: where it goes among
/// the candidates (from 1), and what it's good for, as the decider reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Routing {
    pub order: u32,
    pub description: String,
}

/// The variable that moves an app's folder, and the folder otherwise (~
/// for the home folder); `elsewhere`, the files it moves too that are
/// elsewhere otherwise, each with its folder then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roots {
    pub env: String,
    pub default: String,
    pub elsewhere: Vec<(String, String)>,
}

impl Roots {
    /// The default folder, under the home folder `home`.
    pub fn under(&self, home: &str) -> String {
        match self.default.strip_prefix("~/") {
            Some(rest) => xenonet_os::nodepath::join(&[home, rest]),
            None if self.default == "~" => home.to_string(),
            None => self.default.clone(),
        }
    }
}

/// How XenoNet connects an app: its config format, the hook events it
/// adds, in order, each with its matcher when it takes one, and the events
/// whose answers the app passes over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connect {
    pub format: String,
    pub events: Vec<(String, Option<String>)>,
    pub unheard: Vec<String>,
}

impl App {
    /// Whether it has a capability.
    pub fn has(&self, capability: &str) -> bool {
        self.has.iter().any(|c| c == capability)
    }

    /// Whether a tool's calls are edits, for a native reader.
    pub fn edits_with(&self, tool: &str) -> bool {
        self.edit_tools.iter().any(|t| t == tool)
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

fn texts(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| text(Some(x))).collect()).unwrap_or_default()
}

fn roots(v: &Map<String, Value>) -> Roots {
    let elsewhere = v.get("elsewhere").and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, x)| Some((k.clone(), text(Some(x))?))).collect()).unwrap_or_default();
    Roots { env: text(v.get("env")).unwrap_or_default(), default: text(v.get("default")).unwrap_or_default(), elsewhere }
}

fn connect(v: &Map<String, Value>) -> Connect {
    let events = v.get("events").and_then(Value::as_array).map(|a| a.iter().filter_map(|e| Some((text(e.get(0))?, text(e.get(1))))).collect()).unwrap_or_default();
    Connect { format: text(v.get("format")).unwrap_or_default(), events, unheard: texts(v.get("unheard")) }
}

fn handoff(v: Option<&Value>) -> Handoff {
    let d = Handoff::default();
    let n = |k: &str| v.and_then(|h| h.get(k)).and_then(Value::as_f64);
    Handoff { entries: n("entries").unwrap_or(d.entries), clip: n("clip").map_or(d.clip, |c| c as usize) }
}

fn entry(v: &Value) -> Option<App> {
    let o = v.as_object()?;
    Some(App {
        id: text(o.get("id"))?,
        name: text(o.get("name"))?,
        numbat: texts(o.get("numbat")),
        products: texts(o.get("products")),
        roots: o.get("roots").and_then(Value::as_object).map(roots),
        context: o.get("context").and_then(Value::as_f64),
        identity: text(o.get("identity")),
        limits: text(o.get("limits")),
        team: text(o.get("team")),
        checked: text(o.get("checked")),
        connect: o.get("connect").and_then(Value::as_object).map(connect),
        edit_tools: texts(o.get("editTools")),
        has: texts(o.get("has")),
        counted: o.get("counted").and_then(Value::as_bool).unwrap_or(false),
        headless: o.get("headless").and_then(Value::as_array).map(|_| texts(o.get("headless"))),
        acp: o.get("acp").and_then(Value::as_object).and_then(|a| Some(Acp { command: text(a.get("command"))?, args: texts(a.get("args")) })),
        routing: o.get("routing").and_then(Value::as_object).map(|r| Routing {
            order: r.get("order").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            description: text(r.get("description")).unwrap_or_default(),
        }),
        mcp_status: o.get("mcpStatus").and_then(Value::as_bool).unwrap_or(false),
        reserved: o.get("reserved").and_then(Value::as_object).map(|r| Reserved { names: texts(r.get("names")), makers: texts(r.get("makers")), slugs: texts(r.get("slugs")) }),
        reports_spend: o.get("reportsSpend").and_then(Value::as_bool).unwrap_or(false),
        sorts: o.get("sorts").and_then(Value::as_bool).unwrap_or(false),
        handoff: handoff(o.get("handoff")),
    })
}

/// Every app, in core/apps.js's order.
pub fn apps() -> &'static [App] {
    static A: OnceLock<Vec<App>> = OnceLock::new();
    A.get_or_init(|| match serde_json::from_str::<Value>(include_str!("apps.json")) {
        Ok(Value::Array(list)) => list.iter().filter_map(entry).collect(),
        _ => Vec::new(),
    })
}

/// The app with this id.
pub fn app(id: &str) -> Option<&'static App> {
    apps().iter().find(|a| a.id == id)
}

/// The app XenoNet runs turns of its own with (the registry's `sorts`).
pub fn sorter() -> Option<&'static App> {
    apps().iter().find(|a| a.sorts)
}

/// The kinds of account the apps run under (the registry's `identity`),
/// each once, in order, each with the first app that runs under it.
pub fn identities() -> impl Iterator<Item = (&'static str, &'static App)> {
    apps().iter().enumerate().filter_map(|(i, a)| {
        let kind = a.identity.as_deref()?;
        (!apps()[..i].iter().any(|b| b.identity.as_deref() == Some(kind))).then_some((kind, a))
    })
}

/// The apps that have a capability, in order.
pub fn with(capability: &str) -> impl Iterator<Item = &'static App> + '_ {
    apps().iter().filter(move |a| a.has(capability))
}

/// The tailed app (one with `lines`: Claude Code, Codex or Grok Build) `app`
/// names, or `fallback` for any other. The live tailer and the normalizers
/// still read an app they don't tail as one they do, and `fallback` says
/// which.
pub fn tailed_app(app: &str, fallback: &'static str) -> &'static str {
    with("lines").find(|a| a.id == app).map_or(fallback, |a| a.id.as_str())
}

/// core/apps.js's tailedOr: the tailed app `app` names; `fallback` when it
/// names none (nothing, null or ""); or None for any other app, which a
/// command, a route, another host or a reader of transcripts refuses rather
/// than read it as one it tails.
pub fn tailed_or(app: Option<&Value>, fallback: Option<&'static str>) -> Option<&'static str> {
    match app {
        None | Some(Value::Null) => fallback,
        Some(Value::String(s)) => tailed_or_text(Some(s), fallback),
        Some(_) => None,
    }
}

/// tailed_or for an app given as text, or not given.
pub fn tailed_or_text(app: Option<&str>, fallback: Option<&'static str>) -> Option<&'static str> {
    match app {
        None | Some("") => fallback,
        Some(s) => with("lines").find(|a| a.id == s).map(|a| a.id.as_str()),
    }
}

/// The apps XenoNet asks a question of or hands a session to (xenonet
/// diagnose --ask, a handoff): Claude Code and Codex, whose commands and
/// links it knows.
pub const ASKED: [&str; 2] = ["claude", "codex"];

/// core/apps.js's askedOr: the asked app `app` names; `fallback` when it
/// names none; or None for any other app, which is refused.
pub fn asked_or(app: Option<&Value>, fallback: Option<&'static str>) -> Option<&'static str> {
    match app {
        None | Some(Value::Null) => fallback,
        Some(Value::String(s)) => asked_or_text(Some(s), fallback),
        Some(_) => None,
    }
}

/// asked_or for an app given as text, or not given.
pub fn asked_or_text(app: Option<&str>, fallback: Option<&'static str>) -> Option<&'static str> {
    match app {
        None | Some("") => fallback,
        Some(s) => ASKED.into_iter().find(|a| *a == s),
    }
}

/// Apps as a person reads a list of them: "claude, codex or grok".
fn or_list(ids: &[&str]) -> String {
    match ids.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => ids.join(""),
    }
}

/// A refused value as JSON writes it, for a refusal's words: a whole
/// number without a fraction, as every reader of XenoNet's answers writes
/// one.
fn shown(v: &Value) -> String {
    match v.as_f64() {
        Some(n) if n.fract() == 0.0 && n.abs() < 1e21 => format!("{}", n as i64),
        _ => v.to_string(),
    }
}

/// Why a command or a route refused `app` where `what` takes a tailed app:
/// `--app takes claude, codex or grok, not "gemini-cli"`.
pub fn app_refusal(what: &str, app: &Value) -> String {
    app_refusal_among(what, app, &with("lines").map(|a| a.id.as_str()).collect::<Vec<_>>())
}

/// The same, where `what` takes one of `apps`.
pub fn app_refusal_among(what: &str, app: &Value, apps: &[&str]) -> String {
    format!("{what} takes {}, not {}", or_list(apps), shown(app))
}

/// What a reader of transcripts says of an app XenoNet doesn't tail.
pub fn untailed(id: &str) -> String {
    let name = app(id).map_or_else(|| shown(&Value::String(id.to_string())), |a| a.name.clone());
    format!("XenoNet doesn't read {name}'s transcripts")
}

/// Cursor and Grok Build run Claude Code's hooks too (Cursor's
/// third-party configs, Grok's `[compat.claude]`), and Grok runs Cursor's,
/// each with a payload of its own: Cursor's names its `cursor_version`, and
/// Grok's keys are camelCase (`hookEventName`, and `sessionId` where Claude
/// Code has `session_id`). Which of the two wrote a hook's input, or None
/// for neither.
pub fn hook_written_by(body: &Value) -> Option<&'static str> {
    if body.get("cursor_version").is_some_and(Value::is_string) {
        return Some("cursor");
    }
    (body.get("hookEventName").is_some() || (body.get("sessionId").is_some() && body.get("session_id").is_none())).then_some("grok")
}

/// An app's hook events, with their matchers; none for an app XenoNet
/// doesn't connect.
pub fn hook_events(id: &str) -> &'static [(String, Option<String>)] {
    app(id).and_then(|a| a.connect.as_ref()).map_or(&[], |c| c.events.as_slice())
}

/// The tools whose calls are edits, for an app with a native reader; none
/// for another.
pub fn edit_tools(id: &str) -> &'static [String] {
    app(id).map_or(&[], |a| a.edit_tools.as_slice())
}

/// The developer team that signs an app, by its id.
pub fn team(id: &str) -> Option<&'static str> {
    app(id).and_then(|a| a.team.as_deref())
}

// ---------- sessions ----------

/// The apps XenoNet knows sessions of, and what each is called, in the
/// registry's order.
pub fn session_apps() -> &'static [(&'static str, &'static str)] {
    static A: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    A.get_or_init(|| apps().iter().map(|a| (a.id.as_str(), a.name.as_str())).collect())
}

pub fn is_session_app(app: &str) -> bool {
    session_apps().iter().any(|(a, _)| *a == app)
}

/// The app a session id begins with, when it's one XenoNet knows.
pub fn app_of_session(id: &str) -> Option<&'static str> {
    let (app, _) = id.split_once(':')?;
    session_apps().iter().find(|(a, _)| *a == app).map(|(a, _)| *a)
}

/// A session's id, unqualified: the app, then the run's own id (a letter or
/// digit, then six or more letters, digits and dashes).
pub fn is_session_id(id: &str) -> bool {
    let Some(app) = app_of_session(id) else { return false };
    let run = &id.as_bytes()[app.len() + 1..];
    run.len() >= 7 && run[0].is_ascii_alphanumeric() && run.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_name_an_app_of_the_registry() {
        assert!(is_session_id("claude:0190d3e0-0000") && is_session_id("devin-cli:abcdefg") && !is_session_id("claude:abc") && !is_session_id("nope:abcdefgh"));
        assert_eq!(app_of_session("codex:0199abcdef"), Some("codex"));
        assert!(is_session_app("grok") && !is_session_app("actor"));
    }

    #[test]
    fn the_registry_reads_whole() {
        let ids: Vec<&str> = apps().iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids.len(), 27, "every entry reads");
        assert_eq!(&ids[..4], ["claude", "codex", "grok", "gemini-cli"]);
        assert_eq!(team("grok"), Some("5Y6N3AJ54S"));
        assert_eq!(app("grok").and_then(|a| a.connect.as_ref()).map(|c| (c.format.as_str(), c.unheard.len())), Some(("grok-hooks", 2)));
        assert!(app("codex").and_then(|a| a.connect.as_ref()).is_some_and(|c| c.unheard.is_empty()));
        assert_eq!(app("grok").and_then(|a| a.roots.as_ref()).map(|r| r.env.as_str()), Some("GROK_HOME"));
        let claude = app("claude").unwrap();
        assert_eq!(claude.name, "Claude Code");
        assert_eq!(claude.numbat, ["claude-code"]);
        assert_eq!(claude.context, Some(200000.0));
        assert_eq!(claude.roots.as_ref().unwrap().elsewhere, [(".claude.json".to_string(), "~".to_string())]);
        assert_eq!(app("codex").unwrap().context, Some(258400.0));
        assert_eq!(team("codex"), Some("2DC432GLL2"));
        assert_eq!(team("opencode"), None);
        assert_eq!(hook_events("codex")[2], ("PreToolUse".to_string(), Some("apply_patch|Edit|Write".to_string())));
        assert_eq!(hook_events("gemini-cli"), []);
        assert!(app("opencode").unwrap().edits_with("multiedit"));
        assert_eq!(edit_tools("gemini-cli"), ["write_file", "replace"]);
        assert_eq!((edit_tools("claude"), edit_tools("nope")), (&[][..], &[][..]));
        let sid = "0190d3e0-0000-7000-8000-0000000000aa";
        for (body, by) in [
            (serde_json::json!({ "session_id": sid, "hook_event_name": "Stop", "stop_hook_active": false }), None),
            (serde_json::json!({ "session_id": sid, "hook_event_name": "SessionStart", "cursor_version": "3.19.7", "conversation_id": "c1" }), Some("cursor")),
            (serde_json::json!({ "conversation_id": "c1", "hook_event_name": "sessionStart", "cursor_version": "3.19.7" }), Some("cursor")),
            (serde_json::json!({ "sessionId": sid, "hookEventName": "stop", "hook_event_name": "Stop" }), Some("grok")),
            (serde_json::json!({ "sessionId": sid, "hook_event_name": "Stop" }), Some("grok")),
            (serde_json::json!({ "session_id": sid, "sessionId": sid, "hook_event_name": "Stop" }), None),
            (serde_json::json!({ "session_id": sid, "cursor_version": 3 }), None),
            (Value::Null, None),
            (serde_json::json!({}), None),
        ] {
            assert_eq!(hook_written_by(&body), by, "{body}");
        }
        assert_eq!(edit_tools("grok"), ["search_replace", "write", "edit", "hashline_edit", "apply_patch"]);
        let observed = app("amp").unwrap();
        assert_eq!((observed.numbat.as_slice(), observed.has.is_empty()), (["amp".to_string()].as_slice(), true));
        let counted: Vec<&str> = apps().iter().filter(|a| a.counted).map(|a| a.id.as_str()).collect();
        assert_eq!(counted, ["claude", "codex"]);
        assert_eq!((app("pi").unwrap().headless.as_deref(), app("grok").unwrap().headless.as_deref()), (Some(&["--print".to_string()][..]), None));
        let acp: Vec<(&str, &Acp)> = apps().iter().filter_map(|a| Some((a.id.as_str(), a.acp.as_ref()?))).collect();
        assert_eq!(acp, [("grok", &Acp { command: "grok".into(), args: vec!["agent".into(), "--no-leader".into(), "stdio".into()] })], "Codex stays headless");
        assert_eq!(app("codex").unwrap().routing.as_ref().map(|r| r.order), Some(1));
        assert!(app("codex").unwrap().mcp_status && !claude.mcp_status);
        assert_eq!(claude.reserved.as_ref().map(|r| (r.names.len(), r.makers.as_slice(), r.slugs.len())), Some((2, &["Anthropic".to_string()][..], 2)));
        let spends: Vec<&str> = apps().iter().filter(|a| a.reports_spend).map(|a| a.id.as_str()).collect();
        assert_eq!(spends, ["opencode"]);
    }

    #[test]
    fn an_app_xenonet_doesnt_tail_is_refused_where_one_is_asked_for() {
        use serde_json::json;
        for (given, fallback, read) in [
            (None, Some("codex"), Some("codex")),
            (Some(json!(null)), Some("codex"), Some("codex")),
            (Some(json!("")), Some("claude"), Some("claude")),
            (Some(json!("claude")), Some("codex"), Some("claude")),
            (Some(json!("codex")), None, Some("codex")),
            (Some(json!("grok")), Some("codex"), Some("grok")),
            (Some(json!("gemini-cli")), Some("codex"), None),
            (Some(json!("Codex")), Some("codex"), None),
            (Some(json!("toString")), Some("codex"), None),
            (Some(json!(5)), Some("codex"), None),
            (Some(json!({})), Some("codex"), None),
            (None, None, None),
        ] {
            assert_eq!(tailed_or(given.as_ref(), fallback), read, "{given:?}");
        }
        assert_eq!((tailed_or_text(None, Some("codex")), tailed_or_text(Some("opencode"), Some("codex"))), (Some("codex"), None));
        assert_eq!(app_refusal("--app", &json!("gemini-cli")), r#"--app takes claude, codex or grok, not "gemini-cli""#);
        assert_eq!(app_refusal("app", &json!(5)), "app takes claude, codex or grok, not 5");
        assert_eq!(untailed("opencode"), "XenoNet doesn't read OpenCode's transcripts");
        assert_eq!(untailed("nobody"), r#"XenoNet doesn't read "nobody"'s transcripts"#);
        // Asking and handing off take Claude Code and Codex alone.
        for (given, fallback, read) in [
            (None, Some("codex"), Some("codex")),
            (Some(json!("claude")), Some("codex"), Some("claude")),
            (Some(json!("grok")), Some("codex"), None),
            (Some(json!(5)), Some("claude"), None),
        ] {
            assert_eq!(asked_or(given.as_ref(), fallback), read, "{given:?}");
        }
        assert_eq!(app_refusal_among("target", &json!("grok"), &ASKED), r#"target takes claude or codex, not "grok""#);
        assert_eq!(or_list(&["claude"]), "claude");
    }

    #[test]
    fn the_fallbacks_read_any_other_app_as_one_they_know() {
        assert_eq!(with("lines").map(|a| a.id.as_str()).collect::<Vec<_>>(), ["claude", "codex", "grok"]);
        for (app, fallback, read) in [
            ("claude", "codex", "claude"),
            ("codex", "claude", "codex"),
            ("grok", "claude", "grok"),
            ("gemini-cli", "claude", "claude"),
            ("opencode", "codex", "codex"),
            ("", "claude", "claude"),
            ("Codex", "claude", "claude"),
        ] {
            assert_eq!(tailed_app(app, fallback), read, "{app}");
        }
    }
}
