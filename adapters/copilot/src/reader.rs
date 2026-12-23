//! core/native/copilot-cli.js: GitHub Copilot CLI's session events. Each
//! session's event log (`~/.copilot/session-state/<id>/events.jsonl`, or
//! `<id>.jsonl` before 1.0.11) is a session on the map, "`copilot:<id>`", with
//! its edit tools' files and its shutdown's changed files as its edits, and
//! the name `workspace.yaml` beside it gives. integrations/copilot-cli has
//! the version these were checked with and a log the real CLI wrote.

use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use xenonet_adapter::formats::patch;
use xenonet_os::nodepath::NATIVE;
use xenonet_sources::native::files::Files;
use xenonet_sources::native::{
    by_num, edit_file, edits_out, fits_id, js_max, js_min, ms_of, push_edit, str_of, titled, Check, Checked, Edits, FileCache, NativeReader, Out, Threw, Vendor, DAY_MS,
    EDIT_KEEP_MS, SESSIONS_MAX, VENDOR_FAILED,
};
use xenonet_sources::session::{RunSession, Via};
use xenonet_text::json::{self, number_string};
use xenonet_text::ordered::OrderedMap;
use xenonet_text::text::{is_blank, truthy};
use xenonet_text::utf16::is_array_index;

pub const SOURCE: &str = "github/copilot-cli/session-event";
/// Copilot CLI's built-in file tools, as the app registry has them;
/// str_replace_editor's view isn't an edit.
pub fn edit_tools() -> &'static [String] {
    xenonet_adapter::apps::edit_tools("copilot")
}
const FILE_MAX: f64 = (32u64 << 20) as f64;
/// Far over what a workspace.yaml holds.
const ABOUT_MAX: f64 = 65536.0;
const CHECKS_PER_FILE: usize = 16;

pub fn session_id_of(id: &str) -> Option<String> {
    fits_id(id, 128).then(|| format!("copilot:{id}"))
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(k))
}

// Object.values: an object's values in JS's key order, array indexes first.
fn js_values(m: &Map<String, Value>) -> Vec<&Value> {
    let mut indexes: Vec<(u64, &Value)> = Vec::new();
    let mut rest = Vec::new();
    for (k, v) in m {
        if is_array_index(k) {
            indexes.push((k.parse().unwrap_or(0), v));
        } else {
            rest.push(v);
        }
    }
    indexes.sort_by_key(|x| x.0);
    indexes.into_iter().map(|x| x.1).chain(rest).collect()
}

/// The files a tool call names, if it's an edit.
pub fn edited_by(tool: Option<&Value>, args: Option<&Value>) -> Vec<String> {
    let Some(tool) = str_of(tool).filter(|t| edit_tools().iter().any(|e| e == t)) else { return Vec::new() };
    let args = match args {
        Some(Value::String(s)) => return if tool == "apply_patch" { patch::paths(s, true) } else { Vec::new() },
        Some(a @ (Value::Object(_) | Value::Array(_))) => a,
        _ => return Vec::new(),
    };
    if tool == "str_replace_editor" && field(args, "command").and_then(Value::as_str) == Some("view") {
        return Vec::new();
    }
    let mut out: Vec<String> = ["path", "file_path", "filePath"].iter().filter_map(|k| str_of(field(args, k)).filter(|p| !p.is_empty()).map(str::to_string)).collect();
    if tool == "apply_patch" {
        let values: Vec<&Value> = match args {
            Value::Object(m) => js_values(m),
            Value::Array(a) => a.iter().collect(),
            _ => Vec::new(),
        };
        for v in values {
            if let Value::String(s) = v {
                out.extend(patch::paths(s, true));
            }
        }
    }
    out
}

/// An edit as the log has it: the file as written, when, and the folder
/// the session was in then.
#[derive(Clone, Debug, PartialEq)]
pub struct LogEdit {
    pub path: String,
    pub at: Option<f64>,
    pub cwd: Option<String>,
}

/// One session's event log as XenoNet reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Log {
    pub id: String,
    /// session.start's version, as it's written (None: there's none).
    pub version: Option<Value>,
    pub started_at: Option<f64>,
    pub updated_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub edits: Vec<LogEdit>,
}

/// The kinds of event that are read. The rest (over a hundred, many never
/// written to the log) are passed over.
pub const EVENTS: [&str; 7] =
    ["session.start", "session.resume", "session.context_changed", "session.model_change", "session.shutdown", "tool.execution_start", "tool.execution_complete"];

/// A session's event log, or None when it has no session.start. `check`
/// sees the first few of the events that are read, and what it gives
/// back is read on (Threw when it threw, which ends the read).
///
/// A subagent's events are in its session's log too, with its `agentId`:
/// its edits are the session's, and its model and folder are its own.
///
/// A log that grew too long is put aside (`events.1.jsonl`), and the new
/// one begins with copies of what a resume needs (`checkpoint`), their
/// times kept. Among them is a shutdown that never happened, to carry the
/// totals, so a copied shutdown doesn't end the session.
pub fn read_events(text: &str, check: &mut dyn FnMut(&Value) -> Result<Checked, Threw>) -> Result<Option<Log>, Threw> {
    let mut start: Option<(String, Option<f64>, Option<Value>)> = None;
    let (mut cwd, mut branch, mut model): (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut ended_at = None;
    let mut last: Option<f64> = None;
    let mut edits: Vec<LogEdit> = Vec::new();
    // Where the edits of each call that hasn't finished begin and end.
    let mut open: HashMap<String, Range<usize>> = HashMap::new();
    let mut failed: HashSet<usize> = HashSet::new();
    // The files changed as of the last shutdown.
    let mut known: HashSet<String> = HashSet::new();
    let mut checked = 0;
    for line in text.split('\n') {
        if is_blank(line) {
            continue;
        }
        let Ok(mut e) = json::parse(line) else { continue };
        let Some(ty) = field(&e, "type").and_then(Value::as_str) else { continue };
        if checked < CHECKS_PER_FILE && EVENTS.contains(&ty) {
            if let Checked::Other(v) = check(&e)? {
                e = v;
            }
            checked += 1;
        }
        let at = ms_of(field(&e, "timestamp"));
        if let Some(a) = at {
            last = Some(js_max(last.unwrap_or(0.0), a));
        }
        let d = field(&e, "data").filter(|d| d.is_object() || d.is_array());
        let get = |k: &str| d.and_then(|d| field(d, k));
        let text_of = |k: &str| str_of(get(k)).map(str::to_string);
        let context = |k: &str| str_of(get("context").and_then(|c| field(c, k))).map(str::to_string);
        let ty = field(&e, "type").and_then(Value::as_str).unwrap_or_default();
        if ty.starts_with("session.") && str_of(field(&e, "agentId")).is_some() {
            continue;
        }
        match ty {
            "session.start" if str_of(get("sessionId")).is_some() => {
                start = Some((str_of(get("sessionId")).unwrap_or_default().to_string(), ms_of(get("startTime")).or(at), get("version").cloned()));
                cwd = context("cwd").or(cwd);
                branch = context("branch").or(branch);
                model = text_of("selectedModel").or(model);
            }
            "session.resume" => {
                ended_at = None;
                cwd = context("cwd").or(cwd);
                branch = context("branch").or(branch);
                model = text_of("selectedModel").or(model);
            }
            // The first event of a move has the folder alone and says the
            // rest is pending; the one that settles it has no branch when
            // the folder isn't in a repository.
            "session.context_changed" => {
                cwd = text_of("cwd").or(cwd);
                branch = text_of("branch").or(if truthy(get("pendingGitContext")) { branch } else { None });
            }
            "session.model_change" => model = text_of("newModel").or(model),
            // The files are those changed since the session began, however
            // many times it was resumed: one the log has an edit of keeps
            // that edit's time, and one a copied shutdown has was changed
            // before the log began, no one knows when.
            "session.shutdown" => {
                let copied = truthy(field(&e, "checkpoint"));
                if !copied {
                    ended_at = at;
                }
                let files = get("codeChanges").and_then(|c| field(c, "filesModified")).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                known.extend(edits.iter().enumerate().filter(|(i, _)| !failed.contains(i)).filter_map(|(_, x)| edit_file(x.cwd.as_deref(), &x.path)));
                for f in files.iter().filter_map(Value::as_str) {
                    if edit_file(cwd.as_deref(), f).is_none_or(|f| known.insert(f)) && !copied {
                        edits.push(LogEdit { path: f.to_string(), at, cwd: cwd.clone() });
                    }
                }
            }
            "tool.execution_start" if !truthy(field(&e, "ephemeral")) => {
                // A subagent's event is copied into the log after it
                // happened, and says when that was.
                let at = ms_of(field(&e, "occurredAt")).or(at);
                let from = edits.len();
                edits.extend(edited_by(get("toolName"), get("arguments")).into_iter().map(|path| LogEdit { path, at, cwd: cwd.clone() }));
                if let Some(call) = text_of("toolCallId").filter(|_| edits.len() > from) {
                    open.insert(call, from..edits.len());
                }
            }
            // An edit that was denied or didn't apply changed nothing, but a
            // patch that failed partway leaves what it had done, and says
            // which files those are.
            "tool.execution_complete" => {
                if let Some(range) = str_of(get("toolCallId")).and_then(|call| open.remove(call)) {
                    if get("success").and_then(Value::as_bool) == Some(false) {
                        let of = edits[range.start].clone();
                        let done = get("fileEdits").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                        edits.extend(done.iter().filter_map(|f| str_of(field(f, "path"))).map(|path| LogEdit { path: path.to_string(), ..of.clone() }));
                        failed.extend(range);
                    }
                }
            }
            _ => {}
        }
    }
    let Some((id, start_at, version)) = start else { return Ok(None) };
    let edits = edits.into_iter().enumerate().filter(|(i, _)| !failed.contains(i)).map(|(_, e)| e).collect();
    Ok(Some(Log { id, version, started_at: start_at.or(last), updated_at: last.or(start_at), ended_at, cwd, branch, model, edits }))
}

/// A session's name, from its folder's `workspace.yaml`: what the person
/// called it, or what Copilot CLI took from its first message. The log has
/// neither (`session.title_changed` is never written to it). The file is
/// flat, and its name a scalar on the key's line, or a block under it when
/// it has more than one line, whose first is the title here.
pub fn name_of(yaml: &str) -> Option<String> {
    let mut lines = yaml.lines();
    let value = lines.by_ref().find_map(|l| l.strip_prefix("name:"))?.trim();
    let name = match value.chars().next()? {
        '|' | '>' => lines.take_while(|l| l.is_empty() || l.starts_with(' ')).map(str::trim).find(|l| !l.is_empty())?.to_string(),
        '\'' => value.strip_prefix('\'')?.strip_suffix('\'')?.replace("''", "'"),
        // Its escapes are JSON's, as far as they're used.
        '"' => serde_json::from_str(value).ok()?,
        _ => value.to_string(),
    };
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// The folder of every session: `session-state` in Copilot CLI's own folder,
/// which is `$COPILOT_HOME`, or `~/.copilot`.
pub fn copilot_root(copilot_home: Option<&str>, home: &str) -> String {
    match copilot_home {
        Some(at) => NATIVE.join(&[at, "session-state"]),
        None => NATIVE.join(&[home, ".copilot", "session-state"]),
    }
}

#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub raw_id: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub created_at: f64,
    pub updated_at: f64,
    pub ended_at: Option<f64>,
    pub edits: Edits,
}

struct Found {
    file: String,
    /// The file with its name, where it has a folder.
    about: Option<String>,
    mtime_ms: f64,
    size: f64,
}

/// The CopilotCliSessions block's reading: its runs, the logs it read
/// (until they change), and whether it could read the folder.
pub struct CopilotCli {
    pub runs: OrderedMap<Run>,
    cache: FileCache<Option<Log>>,
    names: FileCache<Option<String>>,
    pub root_state: &'static str,
}

impl Default for CopilotCli {
    fn default() -> Self {
        CopilotCli { runs: OrderedMap::new(), cache: FileCache::default(), names: FileCache::default(), root_state: "unread" }
    }
}

impl CopilotCli {
    pub fn new() -> Self {
        Self::default()
    }

    // The logs changed in the last day, newest first.
    #[expect(clippy::case_sensitive_file_extension_comparisons, reason = "the JS's endsWith is case-sensitive, and so is this")]
    fn found(&mut self, root: Option<&str>, now: f64, files: &mut dyn Files) -> Vec<Found> {
        let Some(root) = root else {
            self.root_state = "unreadable";
            return Vec::new();
        };
        let entries = match files.read_dir(root) {
            Ok(e) => e,
            Err(err) => {
                self.root_state = if err.is("ENOENT") { "missing" } else { "unreadable" };
                return Vec::new();
            }
        };
        self.root_state = "ok";
        let mut out = Vec::new();
        for e in entries {
            let (file, about) = if e.is_dir {
                (NATIVE.join(&[root, &e.name, "events.jsonl"]), Some(NATIVE.join(&[root, &e.name, "workspace.yaml"])))
            } else if e.is_file && e.name.ends_with(".jsonl") {
                (NATIVE.join(&[root, &e.name]), None)
            } else {
                continue;
            };
            if let Ok(st) = files.stat(&file) {
                if now - st.mtime_ms <= DAY_MS && st.size <= FILE_MAX {
                    out.push(Found { file, about, mtime_ms: st.mtime_ms, size: st.size });
                }
            }
        }
        by_num(&mut out, |f| -f.mtime_ms);
        out.truncate(SESSIONS_MAX);
        out
    }

    /// Reads what changed. `check` is the vendor reader's, given the
    /// version session.start says.
    pub fn read(&mut self, root: Option<&str>, now: f64, files: &mut dyn Files, check: &mut Check<'_>) {
        let found = self.found(root, now, files);
        let mut runs = OrderedMap::new();
        let mut seen = HashSet::new();
        for f in found {
            seen.insert(f.file.clone());
            let log = self.cache.get(&f.file, f.mtime_ms, f.size, || {
                files.read_text(&f.file).ok().and_then(|text| {
                    let mut version: Option<String> = None;
                    let mut checking = |rec: &Value| {
                        if field(rec, "type").and_then(Value::as_str) == Some("session.start") {
                            if let Some(n) = field(rec, "data").and_then(|d| field(d, "version")).and_then(Value::as_f64) {
                                version = Some(number_string(n));
                            }
                        }
                        check(rec, version.as_deref())
                    };
                    read_events(&text, &mut checking).ok().flatten()
                })
            });
            let Some(l) = log else { continue };
            let Some(id) = session_id_of(&l.id) else { continue };
            let title = f.about.and_then(|about| {
                let st = files.stat(&about).ok().filter(|st| st.size <= ABOUT_MAX)?;
                let name = self.names.get(&about, st.mtime_ms, st.size, || files.read_text(&about).ok().as_deref().and_then(name_of)).clone();
                seen.insert(about);
                name
            });
            let mut run = Run {
                id: id.clone(),
                raw_id: l.id.clone(),
                cwd: l.cwd.clone(),
                branch: l.branch.clone(),
                title,
                model: l.model.clone(),
                created_at: l.started_at.unwrap_or(f.mtime_ms),
                updated_at: l.updated_at.unwrap_or(f.mtime_ms),
                ended_at: l.ended_at,
                edits: Edits::new(),
            };
            for e in &l.edits {
                let at = js_min(e.at.unwrap_or(run.updated_at), now);
                if now - at > EDIT_KEEP_MS {
                    continue;
                }
                let base = e.cwd.as_deref().or(run.cwd.as_deref());
                if let Some(file) = edit_file(base, &e.path) {
                    push_edit(&mut run.edits, &file, at);
                }
            }
            runs.insert(&id, run);
        }
        self.cache.keep(&seen);
        self.names.keep(&seen);
        self.runs = runs;
    }
}

impl NativeReader for CopilotCli {
    /// Reads the event logs in the folder at `at`. A vendor reader that
    /// couldn't be got is reported, before anything is read, as
    /// copilot-cli.js's read reports it; a log whose check threw is passed
    /// over.
    fn read(&mut self, at: &str, now: f64, files: &mut dyn Files, vendor: &mut dyn Vendor) -> Result<(), String> {
        vendor.ready().map_err(|Threw| VENDOR_FAILED.to_string())?;
        CopilotCli::read(self, Some(at), now, files, &mut |rec, version| vendor.check(rec, version));
        Ok(())
    }

    fn source_state(&self) -> &'static str {
        self.root_state
    }

    fn ids(&self) -> Vec<String> {
        self.runs.keys().map(str::to_string).collect()
    }

    fn sessions(&self) -> Vec<Out> {
        self.runs
            .iter()
            .map(|(_, r)| {
                RunSession {
                    id: &r.id,
                    app: "copilot",
                    raw_id: &r.raw_id,
                    title: r.title.clone().unwrap_or_else(|| titled("Copilot CLI", r.cwd.as_deref())),
                    cwd: r.cwd.as_deref(),
                    created_at: Out::Num(r.created_at),
                    updated_at: Out::Num(r.updated_at),
                    archived: false,
                    model: r.model.as_deref(),
                    branch: r.branch.as_deref(),
                    subagent_of: None,
                    usage: None,
                    via: Via::Reader,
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
                    ("rawId", Out::str(&r.raw_id)),
                    ("cwd", Out::opt_str(r.cwd.as_deref())),
                    ("branch", Out::opt_str(r.branch.as_deref())),
                    ("title", Out::opt_str(r.title.as_deref())),
                    ("model", Out::opt_str(r.model.as_deref())),
                    ("createdAt", Out::Num(r.created_at)),
                    ("updatedAt", Out::Num(r.updated_at)),
                    ("endedAt", Out::opt_num(r.ended_at)),
                    ("edits", edits_out(&r.edits)),
                ])
            })
            .collect()
    }
}

/// A log as readEvents gives it.
pub fn log_out(l: &Log) -> Out {
    Out::Obj(vec![
        ("id", Out::str(&l.id)),
        ("version", l.version.clone().map_or(Out::Undef, Out::Json)),
        ("startedAt", Out::opt_num(l.started_at)),
        ("updatedAt", Out::opt_num(l.updated_at)),
        ("endedAt", Out::opt_num(l.ended_at)),
        ("cwd", Out::opt_str(l.cwd.as_deref())),
        ("branch", Out::opt_str(l.branch.as_deref())),
        ("model", Out::opt_str(l.model.as_deref())),
        ("edits", Out::Arr(l.edits.iter().map(|e| Out::Obj(vec![("path", Out::str(&e.path)), ("at", Out::opt_num(e.at)), ("cwd", Out::opt_str(e.cwd.as_deref()))])).collect())),
    ])
}

/// The reader's row on the map: Copilot CLI's folder under the home
/// folder.
pub struct Row;

impl xenonet_adapter::reader::Native for Row {
    fn source(&self) -> &'static str {
        "copilot"
    }
    fn block(&self) -> &'static str {
        "copilot-sessions"
    }
    fn what(&self) -> &'static str {
        "Copilot CLI's folder"
    }
    fn schema(&self) -> &'static str {
        SOURCE
    }
    fn at(&self, paths: &xenonet_adapter::reader::Paths<'_>) -> String {
        copilot_root(paths.var("COPILOT_HOME").as_deref(), paths.home_dir)
    }
    fn make(&self) -> Box<dyn NativeReader> {
        Box::new(CopilotCli::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_sources::native::files::StdFiles;
    use xenonet_sources::native::no_check;

    fn lines(rs: &[Value]) -> String {
        rs.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n") + "\n"
    }

    #[test]
    fn edits_are_edit_tools_files() {
        let j = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(edited_by(Some(&j("\"create\"")), Some(&j(r#"{"path":"/a"}"#))), ["/a"]);
        assert_eq!(edited_by(Some(&j("\"apply_patch\"")), Some(&j("\"*** Begin Patch\\n*** Update File: b.ts\\n*** End Patch\""))), ["b.ts"]);
        assert_eq!(edited_by(Some(&j("\"view\"")), Some(&j(r#"{"path":"/a"}"#))), Vec::<String>::new());
        assert_eq!(edited_by(Some(&j("\"str_replace_editor\"")), Some(&j(r#"{"command":"view","path":"/a"}"#))), Vec::<String>::new());
        assert_eq!(edited_by(Some(&j("\"apply_patch\"")), Some(&j(r#"{"b":"*** Add File: x","1":"*** Add File: y","path":"/p"}"#))), ["/p", "y", "x"]);
    }

    // What the real CLI wrote (integrations/copilot-cli/probe.mjs), so a
    // format that changed fails here once it's recorded.
    fn contract(file: &str) -> String {
        std::fs::read_to_string(format!("{}/../../integrations/copilot-cli/contract/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn read_log(text: &str) -> Log {
        read_events(text, &mut |_| Ok(Checked::Same)).unwrap().unwrap()
    }

    fn at(t: &str) -> Option<f64> {
        xenonet_text::time::parse_iso(&format!("2026-10-16T12:00:{t}Z"))
    }

    #[test]
    fn a_real_log_is_its_start_model_and_the_edits_that_were_made() {
        let text = contract("edited/events.jsonl");
        let l = read_log(&text);
        assert_eq!(l.id, "0f3c2b1a-0000-4000-8000-000000000001");
        assert_eq!(l.version, Some(serde_json::json!(1)));
        assert_eq!((l.cwd.as_deref(), l.branch.as_deref(), l.model.as_deref()), (Some("/Users/ada/atlas"), Some("main"), Some("gpt-5.2-codex")));
        assert_eq!((l.started_at, l.ended_at), (at("00.000"), at("21.000")));
        // Not missed.txt, whose edit didn't apply, and partly.txt alone of a
        // patch that failed at its second file. A subagent's edit is as old
        // as when it was made, and a shutdown brings nothing back as new.
        let edits: Vec<_> = l.edits.iter().map(|e| (e.path.as_str(), e.at)).collect();
        assert_eq!(
            edits,
            [
                ("/Users/ada/atlas/notes.txt", at("03.000")),
                ("/Users/ada/atlas/src/refund.ts", at("05.000")),
                ("/Users/ada/atlas/sub.txt", at("10.500")),
                ("notes.txt", at("17.000")),
                ("moved.txt", at("17.000")),
                ("added.txt", at("17.000")),
                ("/Users/ada/atlas/partly.txt", at("19.000")),
            ]
        );
        // Resumed, it hasn't ended.
        let resumed: Vec<&str> = text.lines().take_while(|l| !l.contains("gpt-5.2-codex")).collect();
        let l = read_log(&resumed.join("\n"));
        assert_eq!((l.ended_at, l.model.as_deref()), (None, Some("gpt-5.2")));
    }

    #[test]
    fn a_log_put_aside_goes_on_in_a_new_one() {
        let text = contract("rotated/events.jsonl");
        let l = read_log(&text);
        assert_eq!((l.id.as_str(), l.branch.as_deref()), ("0f3c2b1a-0000-4000-8000-000000000002", Some("main")));
        assert_eq!(l.edits.iter().map(|e| (e.path.as_str(), e.at)).collect::<Vec<_>>(), [("/Users/ada/atlas/f0.txt", at("03.000")), ("/Users/ada/atlas/f1.txt", at("05.000"))]);
        assert_eq!(l.ended_at, at("08.000"));
        // The shutdown among the copies isn't the session's end.
        let head: Vec<&str> = text.lines().filter(|l| l.contains(r#""checkpoint":true"#)).collect();
        assert!(head.last().unwrap().contains("session.shutdown"));
        assert_eq!(read_log(&head.join("\n")).ended_at, None);
        // A file only it has was changed before the log began.
        let bare: Vec<&str> = text.lines().filter(|l| !l.contains("tool.execution")).collect();
        assert_eq!(read_log(&bare.join("\n")).edits, []);
    }

    #[test]
    fn the_fields_read_are_the_ones_the_package_has() {
        let events: Value = serde_json::from_str(&contract("session-events.json")).unwrap();
        for ty in EVENTS {
            let e = &events[ty];
            assert_eq!(e["logged"], true, "{ty}");
            assert!(e["data"].as_object().unwrap().values().all(|t| t != "gone"), "{ty}: {e}");
        }
        assert_eq!(events["session.title_changed"]["logged"], false, "a title is only in workspace.yaml");
        // Every tool that edits is one the registry has.
        let tools: Value = serde_json::from_str(&contract("tools.json")).unwrap();
        for (model, t) in tools.as_object().unwrap() {
            assert!(!t["edits"].as_object().unwrap().is_empty(), "{model}");
            for (tool, args) in t["edits"].as_object().unwrap() {
                assert!(edit_tools().contains(tool), "{tool}");
                assert!(tool == "apply_patch" || args.as_array().unwrap().contains(&"path".into()), "{tool}: {args}");
            }
        }
    }

    #[test]
    fn a_real_log_fits_the_vendor_schema() {
        let schema = std::fs::read_to_string(format!("{}/../../schemas/vendor/{SOURCE}/v1.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let schema = xenonet_schema::lenient::compile(&serde_json::from_str(&schema).unwrap());
        for log in ["edited", "rotated"] {
            for line in contract(&format!("{log}/events.jsonl")).lines() {
                let found = schema.inspect(&serde_json::from_str(line).unwrap());
                assert_eq!((found.findings, found.drop), (Vec::new(), false), "{line}");
            }
        }
    }

    #[test]
    fn a_folder_out_of_a_repository_has_no_branch() {
        let moved = |data: Value| {
            let start = serde_json::json!({ "type": "session.start", "data": { "sessionId": "0f3c2b1a-1111", "context": { "cwd": "/w/atlas", "branch": "main" } } });
            let l = read_log(&lines(&[start, serde_json::json!({ "type": "session.context_changed", "data": data })]));
            (l.cwd, l.branch)
        };
        assert_eq!(moved(serde_json::json!({ "cwd": "/w/b", "branch": "fix" })), (Some("/w/b".into()), Some("fix".into())));
        assert_eq!(moved(serde_json::json!({ "cwd": "/w/b", "pendingGitContext": true })), (Some("/w/b".into()), Some("main".into())));
        assert_eq!(moved(serde_json::json!({ "cwd": "/tmp" })), (Some("/tmp".into()), None));
    }

    #[test]
    fn a_shutdown_adds_the_files_no_edit_named() {
        let l = read_log(&lines(&[
            serde_json::json!({ "type": "session.start", "timestamp": "2026-10-16T12:00:00Z", "data": { "sessionId": "0f3c2b1a-1111", "context": { "cwd": "/w/atlas" } } }),
            serde_json::json!({ "type": "tool.execution_start", "timestamp": "2026-10-16T12:00:01Z", "data": { "toolName": "edit", "arguments": { "path": "src/app.ts" } } }),
            serde_json::json!({ "type": "tool.execution_start", "ephemeral": true, "data": { "toolName": "edit", "arguments": { "path": "eph.ts" } } }),
            serde_json::json!({ "type": "session.shutdown", "timestamp": "2026-10-16T12:00:02Z", "data": { "codeChanges": { "filesModified": ["/w/atlas/src/app.ts", "/w/atlas/notes.txt"] } } }),
        ]));
        assert_eq!(l.edits.iter().map(|e| (e.path.as_str(), e.at)).collect::<Vec<_>>(), [("src/app.ts", at("01")), ("/w/atlas/notes.txt", at("02"))]);
        assert_eq!(read_events("{\"type\":\"user.message\"}\n", &mut |_| Ok(Checked::Same)).unwrap(), None);
        assert_eq!(read_events(&contract("edited/events.jsonl"), &mut |_| Err(Threw)), Err(Threw));
    }

    #[test]
    fn a_name_reads_as_copilot_writes_it() {
        assert_eq!(name_of(&contract("edited/workspace.yaml")).as_deref(), Some("Add partial refunds"));
        assert_eq!(name_of(&contract("rotated/workspace.yaml")).as_deref(), Some("It's: long"));
        // As 1.0.129 writes other names.
        for (yaml, name) in [
            ("name: it's 'quoted'\n", Some("it's 'quoted'")),
            ("name: 'a # b'\nuser_named: true\n", Some("a # b")),
            ("id: x\nname: |-\n  Say \"hi\": a\\b\n  second line\nuser_named: false\n", Some("Say \"hi\": a\\b")),
            ("name: \"a\\tb\"\n", Some("a\tb")),
            ("name: ''\n", None),
            ("name:\nuser_named: false\n", None),
            ("name: |-\nuser_named: false\n", None),
            ("client_name: github/cli\n", None),
        ] {
            assert_eq!(name_of(yaml).as_deref(), name, "{yaml}");
        }
    }

    #[test]
    fn the_folder_is_read() {
        let home = std::env::temp_dir().join(format!("xenonet-copilot-rs-{}", std::process::id()));
        let root = copilot_root(None, &home.to_string_lossy());
        let id = "0f3c2b1a-0000-4000-8000-000000000001";
        let write = |file: &str| {
            std::fs::create_dir_all(format!("{root}/{id}")).unwrap();
            std::fs::write(format!("{root}/{id}/{file}"), contract(&format!("edited/{file}"))).unwrap();
        };
        write("events.jsonl");
        let now = xenonet_os::fs::mtime_ms_of(&std::fs::metadata(format!("{root}/{id}/events.jsonl")).unwrap()).unwrap();
        let mut c = CopilotCli::new();
        let titled = |c: &mut CopilotCli| {
            c.read(Some(&root), now, &mut StdFiles, &mut no_check);
            let run = c.runs.get(&format!("copilot:{id}")).unwrap();
            (run.title.clone(), run.model.clone())
        };
        assert_eq!(titled(&mut c), (None, Some("gpt-5.2-codex".into())));
        // Its name comes, and changes, with no change to its log.
        write("workspace.yaml");
        assert_eq!(titled(&mut c).0.as_deref(), Some("Add partial refunds"));
        std::fs::write(format!("{root}/{id}/workspace.yaml"), "name: Refunds\n").unwrap();
        assert_eq!(titled(&mut c).0.as_deref(), Some("Refunds"));
        assert_eq!(c.root_state, "ok");
        let mut gone = CopilotCli::new();
        gone.read(Some(&format!("{root}/none")), now, &mut StdFiles, &mut no_check);
        assert_eq!(gone.root_state, "missing");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn its_folder_can_be_moved() {
        assert_eq!(copilot_root(None, "/h"), NATIVE.join(&["/h", ".copilot", "session-state"]));
        assert_eq!(copilot_root(Some("/state/copilot"), "/h"), NATIVE.join(&["/state/copilot", "session-state"]));
    }
}
