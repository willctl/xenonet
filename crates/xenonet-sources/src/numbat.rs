//! core/numbat.js: numbat's event records. Each run numbat records, one per
//! numbat session id, is a session on the map, "`<app>:<id>`", with app the
//! agent that ran it, marked observed through numbat; its edits count in
//! the warnings other sessions get, marked observed. The file numbat writes
//! is tailed: new whole lines are read once, and a file rotated or cut short
//! is read again from the start.
//!
//! From each record only the agent, the session (and its parent), the event
//! type, the file edited, the project, branch, model and time are kept;
//! never the endpoint, commands, prompts, previews, tool input or results.

use crate::native::files::Files;
use crate::native::{by_num, edits_out, fits_id, js_max, js_min, older, prune_edits, push_edit, titled, Edits, NativeReader, Out, Vendor, DAY_MS, SESSIONS_MAX};
use crate::session::{RunSession, Via};
use serde_json::Value;
use sha2::{Digest, Sha256};
use xenonet_adapter::apps::{is_session_app, session_apps, with};
use xenonet_os::fs::FsError;
use xenonet_os::nodepath::Style;
use xenonet_os::paths::path_style;
use xenonet_text::json::{self, number_string};
use xenonet_text::ordered::OrderedMap;
use xenonet_text::text::{display, is_blank};
use xenonet_text::utf16;

pub const SCHEMA_VERSIONS: [&str; 4] = ["0.2.0", "0.3.0", "0.4.0", "0.5.0"];
/// numbat's names that aren't a run's app.
const NOT_RUNS: [&str; 2] = ["hermes", "unknown"];
const EDITS: [&str; 2] = ["file.write", "file.delete"];
// A first read takes at most the last MiB, and each read at most 4 MiB.
const START_BACK: f64 = (1u64 << 20) as f64;
const READ_MAX: f64 = (4u64 << 20) as f64;
const LINE_MAX: usize = 1 << 20;

/// A run's id as XenoNet's session ids take it: numbat's own when it fits,
/// else a stable digest of it.
pub fn run_id(sid: &str) -> String {
    if fits_id(sid, 128) {
        return sid.to_string();
    }
    let hex = crate::native::hex(&Sha256::digest(sid.as_bytes()));
    format!("n{}", &hex[..31])
}

/// A run's session id. A run of an app with a reader of its own takes the
/// id that reader gives it (`Native::run_id`: OpenCode's ses_… as ses-…)
/// when that fits, so a run both read is one session, and delivery finds
/// it.
pub fn session_id_of(app: &str, sid: &str) -> String {
    let own = xenonet_adapter::platforms().get(app).and_then(|p| p.native()).and_then(|n| n.run_id(sid));
    if let Some(own) = own.filter(|own| fits_id(own, 128)) {
        return format!("{app}:{own}");
    }
    format!("{app}:{}", run_id(sid))
}

/// Whether numbat's records under `name` are left out: those of an app
/// XenoNet reads itself (one whose lines it tails, by the registry's
/// numbat names), and of a name that isn't a run's app.
pub fn left_out(name: &str) -> bool {
    NOT_RUNS.contains(&name) || with("lines").any(|a| a.numbat.iter().any(|n| n == name)) || !is_session_app(name)
}

/// One event, as XenoNet keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub app: String,
    pub kind: String,
    pub session: String,
    pub parent: Option<String>,
    pub at: Option<f64>,
    pub project: Option<String>,
    pub file: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
}

fn nonempty(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn absolute(p: &str) -> bool {
    !p.is_empty() && Style::from(path_style(p)).is_absolute(p)
}

/// One NDJSON line: the event, or why it's passed over (malformed,
/// not-an-event, unsupported-version, left-out, no-session).
pub fn read_record(line: &str) -> Result<Event, &'static str> {
    let Ok(Value::Object(r)) = json::parse(line) else { return Err("malformed") };
    if r.get("record_type").and_then(Value::as_str) != Some("event") {
        return Err("not-an-event");
    }
    if !r.get("schema_version").and_then(Value::as_str).is_some_and(|v| SCHEMA_VERSIONS.contains(&v)) {
        return Err("unsupported-version");
    }
    let (Some(app), Some(kind)) = (nonempty(r.get("source_agent")), nonempty(r.get("event_type"))) else { return Err("malformed") };
    if left_out(&app) {
        return Err("left-out");
    }
    let Some(session) = nonempty(r.get("session_id")) else { return Err("no-session") };
    let at = match r.get("timestamp") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => xenonet_text::time::parse_iso(s),
        Some(other) => xenonet_text::time::parse_iso(&display(other)),
    };
    let project = nonempty(r.get("project_path"));
    let mut file = if EDITS.contains(&kind.as_str()) { nonempty(r.get("file_path")) } else { None };
    if let Some(f) = file.clone().filter(|f| !absolute(f)) {
        file = project.as_deref().filter(|p| absolute(p)).map(|p| Style::from(path_style(p)).join(&[p, &f]));
    }
    let file = file.map(|f| Style::from(path_style(&f)).resolve(&[&f]));
    Ok(Event {
        app,
        kind,
        session,
        parent: nonempty(r.get("parent_session_id")),
        at,
        project: project.filter(|p| absolute(p)),
        file,
        branch: nonempty(r.get("git_branch")),
        model: nonempty(r.get("model")),
    })
}

/// An event as readRecord gives it.
pub fn event_out(e: &Event) -> Out {
    Out::Obj(vec![
        ("app", Out::str(&e.app)),
        ("type", Out::str(&e.kind)),
        ("session", Out::str(&e.session)),
        ("parent", Out::opt_str(e.parent.as_deref())),
        ("at", Out::opt_num(e.at)),
        ("project", Out::opt_str(e.project.as_deref())),
        ("file", Out::opt_str(e.file.as_deref())),
        ("branch", Out::opt_str(e.branch.as_deref())),
        ("model", Out::opt_str(e.model.as_deref())),
    ])
}

#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub app: String,
    pub raw_id: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub parent_id: Option<String>,
    pub created_at: f64,
    pub updated_at: f64,
    pub ended_at: Option<f64>,
    pub edits: Edits,
}

/// The NumbatSessions block's reading: where it is in the file, the line
/// it has half of, its runs, and what it passed over.
pub struct Numbat {
    pub offset: Option<f64>,
    pub ino: Option<f64>,
    pub partial: String,
    pub runs: OrderedMap<Run>,
    pub file_state: &'static str,
    pub skipped: f64,
}

impl Default for Numbat {
    fn default() -> Self {
        Numbat { offset: None, ino: None, partial: String::new(), runs: OrderedMap::new(), file_state: "unread", skipped: 0.0 }
    }
}

impl Numbat {
    pub fn new() -> Self {
        Self::default()
    }

    // The new whole lines since the last read. Err when the read failed
    // (what it changed before then stays changed).
    fn lines(&mut self, file: Option<&str>, files: &mut dyn Files) -> Result<Vec<String>, FsError> {
        let Some(Ok(st)) = file.map(|f| files.stat(f)) else {
            self.file_state = "missing";
            return Ok(Vec::new());
        };
        let file = file.unwrap_or_default();
        let mut skip_first = false;
        let rotated = match (self.ino, st.ino) {
            (Some(was), now) => now != Some(was) || now.is_some_and(f64::is_nan),
            (None, _) => false,
        };
        if self.offset.is_none_or(|o| st.size < o) || rotated {
            let from = if self.offset.is_none() { js_max(0.0, st.size - START_BACK) } else { 0.0 };
            skip_first = from > 0.0;
            self.offset = Some(from);
            self.partial.clear();
        }
        self.ino = st.ino;
        self.file_state = "ok";
        let offset = self.offset.unwrap_or(0.0);
        let len = js_min(st.size - offset, READ_MAX);
        if len <= 0.0 {
            return Ok(Vec::new());
        }
        if !len.is_finite() {
            return Err(FsError { code: Some("ERR_OUT_OF_RANGE".into()), message: format!("The value of \"size\" is out of range. Received {}", number_string(len)) });
        }
        let buf = files.read_at(file, offset, len as usize)?;
        self.offset = Some(offset + len);
        let text = format!("{}{}", self.partial, String::from_utf8_lossy(&buf));
        let mut lines: Vec<&str> = text.split('\n').collect();
        self.partial = lines.pop().unwrap_or_default().to_string();
        if utf16::len(&self.partial) > LINE_MAX {
            self.partial.clear();
        }
        if skip_first && !lines.is_empty() {
            lines.remove(0);
        }
        Ok(lines.into_iter().filter(|l| !is_blank(l) && utf16::len(l) <= LINE_MAX).map(str::to_string).collect())
    }

    /// Reads what's new. Err with the message of a read that failed; a
    /// missing file is said in `file_state`.
    pub fn read(&mut self, file: Option<&str>, now: f64, files: &mut dyn Files) -> Result<(), String> {
        for line in self.lines(file, files).map_err(|e| e.message)? {
            match read_record(&line) {
                Ok(e) => self.take(e, now),
                Err(_) => self.skipped += 1.0,
            }
        }
        self.prune(now);
        Ok(())
    }

    fn take(&mut self, e: Event, now: f64) {
        let when = js_min(e.at.unwrap_or(now), now);
        if now - when > DAY_MS {
            return;
        }
        let id = session_id_of(&e.app, &e.session);
        if self.runs.get(&id).is_none() {
            let run = Run {
                id: id.clone(),
                app: e.app.clone(),
                raw_id: e.session.clone(),
                cwd: None,
                branch: None,
                model: None,
                parent_id: None,
                created_at: when,
                updated_at: when,
                ended_at: None,
                edits: Edits::new(),
            };
            self.runs.insert(&id, run);
        }
        let run = self.runs.get_mut(&id).expect("just added");
        run.created_at = js_min(run.created_at, when);
        run.updated_at = js_max(run.updated_at, when);
        if let Some(p) = e.project {
            if run.cwd.as_deref().is_none_or(str::is_empty) {
                run.cwd = Some(p);
            }
        }
        if e.branch.is_some() {
            run.branch = e.branch;
        }
        if e.model.is_some() {
            run.model = e.model;
        }
        if let Some(p) = e.parent.filter(|p| *p != e.session) {
            run.parent_id = Some(session_id_of(&e.app, &p));
        }
        if e.kind == "session.end" {
            run.ended_at = Some(when);
        } else if run.ended_at.is_some_and(|end| when > end) {
            run.ended_at = None;
        }
        if let Some(f) = e.file {
            push_edit(&mut run.edits, &f, when);
        }
    }

    fn prune(&mut self, now: f64) {
        self.runs.retain(|_, r| !older(now, r.updated_at, DAY_MS));
        for (_, r) in self.runs.iter_mut() {
            prune_edits(&mut r.edits, now);
        }
        if self.runs.len() > SESSIONS_MAX {
            let mut by_age: Vec<(f64, String)> = self.runs.iter().map(|(k, r)| (r.updated_at, k.to_string())).collect();
            by_num(&mut by_age, |x| x.0);
            let extra = self.runs.len() - SESSIONS_MAX;
            for (_, k) in by_age.into_iter().take(extra) {
                self.runs.remove(&k);
            }
        }
    }
}

/// numbat's runs keep the native readers' contract, observed: XenoNet
/// inferred their edits.
impl NativeReader for Numbat {
    /// Reads what's new in the file at `at`. Its records aren't vendor data
    /// (numbat's schema versions are checked as they're read), so `vendor`
    /// isn't asked.
    fn read(&mut self, at: &str, now: f64, files: &mut dyn Files, _: &mut dyn Vendor) -> Result<(), String> {
        Numbat::read(self, Some(at), now, files)
    }

    fn source_state(&self) -> &'static str {
        self.file_state
    }

    fn ids(&self) -> Vec<String> {
        self.runs.keys().map(str::to_string).collect()
    }

    /// The runs as session/v1, for the map.
    fn sessions(&self) -> Vec<Out> {
        self.runs
            .iter()
            .map(|(_, r)| {
                let name = session_apps().iter().find(|(a, _)| *a == r.app).map_or("", |(_, n)| *n);
                RunSession {
                    id: &r.id,
                    app: &r.app,
                    raw_id: &r.raw_id,
                    title: titled(name, r.cwd.as_deref()),
                    cwd: r.cwd.as_deref(),
                    created_at: Out::Num(r.created_at),
                    updated_at: Out::Num(r.updated_at),
                    archived: false,
                    model: r.model.as_deref(),
                    branch: r.branch.as_deref(),
                    subagent_of: r.parent_id.as_deref(),
                    usage: None,
                    via: Via::Numbat,
                }
                .record()
            })
            .collect()
    }

    fn runs_out(&self) -> Vec<Out> {
        self.runs
            .iter()
            .map(|(_, r)| {
                Out::Obj(vec![
                    ("id", Out::str(&r.id)),
                    ("app", Out::str(&r.app)),
                    ("rawId", Out::str(&r.raw_id)),
                    ("cwd", Out::opt_str(r.cwd.as_deref())),
                    ("branch", Out::opt_str(r.branch.as_deref())),
                    ("model", Out::opt_str(r.model.as_deref())),
                    ("parentId", Out::opt_str(r.parent_id.as_deref())),
                    ("createdAt", Out::Num(r.created_at)),
                    ("updatedAt", Out::Num(r.updated_at)),
                    ("endedAt", Out::opt_num(r.ended_at)),
                    ("edits", edits_out(&r.edits)),
                ])
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::files::StdFiles;
    use serde_json::json;

    fn event(fields: Value) -> String {
        let mut e =
            json!({ "schema_version": "0.5.0", "record_type": "event", "endpoint": { "hostname": "made-up-host" }, "source_agent": "gemini-cli", "event_type": "tool.call" });
        for (k, v) in fields.as_object().unwrap() {
            e[k] = v.clone();
        }
        e.to_string()
    }

    #[test]
    fn records() {
        let ok = read_record(&event(json!({ "event_type": "file.write", "project_path": "/w/atlas", "file_path": "src/a.js", "session_id": "s-0000001" }))).unwrap();
        assert_eq!(ok.file.as_deref(), Some("/w/atlas/src/a.js"));
        assert_eq!(read_record("{not json"), Err("malformed"));
        assert_eq!(read_record(&json!({ "record_type": "finding", "schema_version": "0.5.0" }).to_string()), Err("not-an-event"));
        assert_eq!(read_record(&event(json!({ "schema_version": "1.0.0", "session_id": "s" }))), Err("unsupported-version"));
        assert_eq!(read_record(&event(json!({}))), Err("no-session"));
        for agent in ["claude-code", "codex", "hermes", "unknown", "toaster"] {
            assert_eq!(read_record(&event(json!({ "source_agent": agent, "session_id": "s" }))), Err("left-out"), "{agent}");
        }
        assert_eq!(read_record(&event(json!({ "event_type": "file.read", "file_path": "/x", "session_id": "s" }))).unwrap().file, None);
        let win = read_record(&event(json!({ "event_type": "file.write", "project_path": "C:\\w\\atlas", "file_path": "src\\a.js", "session_id": "s" }))).unwrap();
        assert_eq!(win.file.as_deref(), Some("C:\\w\\atlas\\src\\a.js"));
        let id = session_id_of("cursor", "has spaces/and slashes");
        assert!(id.starts_with("cursor:n") && id.len() == "cursor:n".len() + 31, "{id}");
        assert_eq!(run_id("g-0000001"), "g-0000001");
    }

    // What numbat itself wrote when its Gemini CLI hooks ran, and the schemas
    // its release carries (integrations/numbat/probe.mjs).
    #[test]
    fn reads_what_numbat_writes() {
        let events: Vec<Event> = include_str!("../../../integrations/numbat/contract/records.ndjson").lines().map(|l| read_record(l).expect(l)).collect();
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["session.start", "prompt.user", "file.write", "file.read", "session.end"]);
        assert!(events.iter().all(|e| e.app == "gemini-cli" && e.session == "g-0000001" && e.at.is_some() && e.project.is_some()), "{events:?}");
        let files: Vec<Option<&str>> = events.iter().map(|e| e.file.as_deref()).collect();
        assert_eq!(files, [None, None, Some("/work/atlas/src/a.js"), None, None], "what was written, not what was read");
    }

    #[test]
    fn knows_every_schema_agent_and_event_numbat_publishes() {
        let contract: Value = serde_json::from_str(include_str!("../../../integrations/numbat/contract/schemas.json")).unwrap();
        let schemas: Vec<&String> = contract["schemas"].as_object().unwrap().keys().collect();
        assert_eq!(schemas, SCHEMA_VERSIONS, "a new schema: read what changed in it, then add it to SCHEMA_VERSIONS");
        let known = |name: &str| NOT_RUNS.contains(&name) || xenonet_adapter::apps::apps().iter().any(|a| a.numbat.iter().any(|n| n == name));
        let unknown: Vec<&str> = contract["agents"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|a| !known(a)).collect();
        assert!(unknown.is_empty(), "agents with no entry in src/shared/apps.js: {unknown:?}");
        let events = contract["events"].as_array().unwrap();
        assert!(EDITS.iter().chain(&["session.end"]).all(|e| events.contains(&json!(e))));
    }

    #[test]
    fn an_opencode_run_has_the_id_its_reader_gives_it() {
        xenonet_platforms::install();
        for sid in ["ses_eb95b1836ffexD4vYDGuLeJDCy", "ses_ab_cd", "ses_ab-cd", "ses-abcdef"] {
            assert_eq!(session_id_of("opencode", sid), format!("opencode:{}", xenonet_adapter::formats::opencode::local_id(sid)), "{sid}");
        }
        assert_eq!(session_id_of("opencode", "ses_eb95b1836ffexD4vYDGuLeJDCy"), "opencode:ses-eb95b1836ffexD4vYDGuLeJDCy");
        assert_eq!(session_id_of("opencode", "abcdefg"), "opencode:abcdefg");
        let long = session_id_of("opencode", &format!("{} ", "x".repeat(65)));
        assert!(long.starts_with("opencode:n") && long.len() == "opencode:n".len() + 31, "{long}");
        let other = session_id_of("cursor", "ses_ab");
        assert!(other.starts_with("cursor:n") && other.len() == "cursor:n".len() + 31, "{other}");
    }

    #[test]
    fn the_file_is_tailed() {
        let dir = std::env::temp_dir().join(format!("xenonet-numbat-rs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("records.ndjson").to_string_lossy().into_owned();
        let now = xenonet_text::time::parse_iso("2026-10-16T12:00:00Z").unwrap();
        let line = |f: &str| {
            event(
                json!({ "event_type": "file.write", "session_id": "g-0000002", "project_path": "/w/atlas", "file_path": format!("/w/atlas/{f}"), "timestamp": "2026-10-16T12:00:00.000Z" }),
            )
        };
        std::fs::write(&file, "").unwrap();
        let mut n = Numbat::new();
        n.read(Some(&file), now, &mut StdFiles).unwrap();
        assert_eq!(n.file_state, "ok");
        let a = line("a.js");
        std::fs::write(&file, &a[..40]).unwrap();
        n.read(Some(&file), now, &mut StdFiles).unwrap();
        assert_eq!(n.runs.len(), 0, "half a line waits");
        std::fs::write(&file, format!("{a}\n")).unwrap();
        n.read(Some(&file), now, &mut StdFiles).unwrap();
        assert_eq!(n.runs.get("gemini-cli:g-0000002").unwrap().edits.keys().collect::<Vec<_>>(), ["/w/atlas/a.js"]);
        std::fs::rename(&file, format!("{file}.1")).unwrap();
        std::fs::write(&file, format!("{}\n", line("b.js"))).unwrap();
        n.read(Some(&file), now, &mut StdFiles).unwrap();
        assert_eq!(n.runs.get("gemini-cli:g-0000002").unwrap().edits.len(), 2);
        n.read(Some(&file), now + 25.0 * 3600e3, &mut StdFiles).unwrap();
        assert_eq!(n.runs.len(), 0, "a day later, gone");
        n.read(Some(&format!("{file}.none")), now, &mut StdFiles).unwrap();
        assert_eq!(n.file_state, "missing");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
