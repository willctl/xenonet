//! core/native/cursor.js: Cursor's hook inputs, as XenoNet's Cursor hook
//! (scripts/cursor/hook.mjs) writes them. Each Cursor agent conversation is
//! a session on the map, "`cursor:<conversation id>`", with Cursor's
//! afterFileEdit files as its edits, ended at its sessionEnd.
//!
//! A subagent's edits come under a conversation of its own, which gets no
//! sessionStart or sessionEnd and names no parent. Only the parent's
//! subagentStop says whose it was (child_conversation_id), so that's what
//! puts it under its parent and ends it.

use serde_json::Value;
use std::borrow::Cow;
use xenonet_os::fs::FsError;
use xenonet_os::nodepath::{Style, NATIVE};
use xenonet_os::paths::path_style;
use xenonet_schema::drift::clean_version;
use xenonet_sources::native::files::Files;
use xenonet_sources::native::{
    by_num, edits_out, fits_id, js_max, js_min, older, prune_edits, push_edit, str_of, titled, Check, Checked, Edits, NativeReader, Out, Threw, Vendor, DAY_MS, SESSIONS_MAX,
    VENDOR_FAILED,
};
use xenonet_sources::session::{RunSession, Via};
use xenonet_text::json::{self, number_string};
use xenonet_text::ordered::OrderedMap;
use xenonet_text::text::{display, is_blank};

pub const SOURCE: &str = "anysphere/cursor/hook-input";
const READ_MAX: f64 = (4u64 << 20) as f64;
const CHECKS_MAX: usize = 32;
// Cursor runs its hooks side by side, so a subagent's last edit can be
// written this long after its stop.
const SETTLE_MS: f64 = 5000.0;

pub fn session_id_of(id: &str) -> Option<String> {
    fits_id(id, 128).then(|| format!("cursor:{id}"))
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(k))
}

// Date.parse(v ?? ""): a string as it is, anything else as String() has it.
fn date_of(v: Option<&Value>) -> Option<f64> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => xenonet_text::time::parse_iso(s),
        Some(other) => xenonet_text::time::parse_iso(&display(other)),
    }
}

/// A path as Cursor names it, as the system does: on Windows it can give a
/// folder as VS Code's URIs have it, `/c:/Users/nova/atlas`. The drive's
/// letter is upper case, as the other apps write it.
fn system_path(p: &str) -> Cow<'_, str> {
    let rest = p.strip_prefix('/').unwrap_or(p);
    let b = rest.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    if !drive {
        return Cow::Borrowed(p);
    }
    Cow::Owned(format!("{}{}", b[0].to_ascii_uppercase() as char, rest[1..].replace('/', "\\")))
}

/// An absolute path Cursor named, in the system's own way.
fn absolute(p: &str) -> Option<Cow<'_, str>> {
    let p = system_path(p);
    Style::from(path_style(&p)).is_absolute(&p).then_some(p)
}

/// A conversation's id: some text, since Cursor writes "" for one it
/// doesn't know.
fn named<'a>(e: &'a Value, k: &str) -> Option<&'a str> {
    str_of(field(e, k)).filter(|s| !s.is_empty())
}

/// The file the hook writes: XENONET_CURSOR_EVENTS, else
/// cursor-hooks.ndjson in XenoNet's state folder.
pub fn cursor_events_file(named: Option<&str>, state_dir: &str) -> String {
    match named.filter(|n| !n.is_empty()) {
        Some(n) => NATIVE.resolve(&[n]),
        None => NATIVE.join(&[state_dir, "cursor-hooks.ndjson"]),
    }
}

/// The last READ_MAX of a file, whole lines only, with its size and mtime.
pub fn tail(file: &str, files: &mut dyn Files) -> Result<(Vec<String>, f64, f64), FsError> {
    let st = files.stat(file)?;
    let from = js_max(0.0, st.size - READ_MAX);
    let len = st.size - from;
    if !(len >= 0.0 && len.is_finite()) {
        return Err(FsError { code: Some("ERR_OUT_OF_RANGE".into()), message: format!("The value of \"size\" is out of range. Received {}", number_string(len)) });
    }
    let bytes = files.read_at(file, from, len as usize)?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&bytes).split('\n').map(str::to_string).collect();
    if from > 0.0 {
        lines.remove(0);
    }
    Ok((lines, st.mtime_ms, st.size))
}

#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub raw_id: String,
    pub cwd: Option<String>,
    pub created_at: f64,
    pub updated_at: f64,
    pub ended_at: Option<f64>,
    /// The session it ran in as a subagent.
    pub parent_id: Option<String>,
    pub edits: Edits,
}

/// The CursorSessions block's reading: its runs, the file's stamp when it
/// last parsed it, and whether it could read the file.
pub struct Cursor {
    pub runs: OrderedMap<Run>,
    pub file_state: &'static str,
    pub seen: Option<String>,
}

impl Default for Cursor {
    fn default() -> Self {
        Cursor { runs: OrderedMap::new(), file_state: "unread", seen: None }
    }
}

impl Cursor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the file when it changed (by size and mtime), else drops what
    /// went stale. Threw when the vendor check did: the runs stay as they
    /// were, and the stamp is taken.
    pub fn read(&mut self, file: Option<&str>, now: f64, files: &mut dyn Files, check: &mut Check<'_>) -> Result<(), Threw> {
        self.read_with(file, now, files, &mut Only(check))
    }

    /// As `read`, the records checked by `vendor`, whose reader is got
    /// before a changed file is parsed, as cursor.js's #parse gets it.
    /// Threw when getting it did too.
    pub fn read_with(&mut self, file: Option<&str>, now: f64, files: &mut dyn Files, vendor: &mut dyn Vendor) -> Result<(), Threw> {
        let got = match file {
            Some(f) => tail(f, files),
            None => Err(FsError { code: Some("ERR_INVALID_ARG_TYPE".into()), message: "no file".into() }),
        };
        let (lines, mtime_ms, size) = match got {
            Ok(t) => t,
            Err(err) => {
                self.file_state = if err.is("ENOENT") { "missing" } else { "unreadable" };
                self.runs.clear();
                return Ok(());
            }
        };
        self.file_state = "ok";
        let stamp = format!("{}:{}", number_string(size), number_string(mtime_ms));
        if self.seen.as_deref() != Some(stamp.as_str()) {
            self.seen = Some(stamp);
            vendor.ready()?;
            self.parse(&lines, now, &mut |rec, version| vendor.check(rec, version))?;
        } else {
            self.prune(now);
        }
        Ok(())
    }

    fn parse(&mut self, lines: &[String], now: f64, check: &mut Check<'_>) -> Result<(), Threw> {
        let mut runs: OrderedMap<Run> = OrderedMap::new();
        // The subagents that stopped: each one's parent, and when. Hooks run
        // on their own, so a subagent's last edit may be written after.
        let mut stopped: Vec<(String, String, f64)> = Vec::new();
        let mut checked = 0;
        for line in lines {
            if is_blank(line) {
                continue;
            }
            let Ok(mut e) = json::parse(line) else { continue };
            if !(e.is_object() || e.is_array()) {
                continue;
            }
            if checked < CHECKS_MAX {
                let version = str_of(field(&e, "cursor_version")).and_then(clean_version).map(str::to_string);
                if let Checked::Other(v) = check(&e, version.as_deref())? {
                    e = v;
                }
            }
            checked += 1;
            let Some(at) = date_of(field(&e, "at")) else { continue };
            if now - at > DAY_MS {
                continue;
            }
            let hook = str_of(field(&e, "hook_event_name"));
            let Some(raw) = named(&e, "conversation_id").or_else(|| named(&e, "session_id")) else { continue };
            let Some(id) = session_id_of(raw) else { continue };
            if runs.get(&id).is_none() {
                runs.insert(&id, Run { id: id.clone(), raw_id: raw.to_string(), cwd: None, created_at: at, updated_at: at, ended_at: None, parent_id: None, edits: Edits::new() });
            }
            let run = runs.get_mut(&id).expect("just added");
            run.created_at = js_min(run.created_at, at);
            run.updated_at = js_max(run.updated_at, at);
            let root = match field(&e, "workspace_roots") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).find_map(absolute),
                _ => None,
            };
            if let Some(root) = root {
                if run.cwd.as_deref().is_none_or(str::is_empty) {
                    run.cwd = Some(root.into_owned());
                }
            }
            if hook == Some("sessionEnd") {
                run.ended_at = Some(at);
            } else if hook == Some("subagentStop") {
                if let Some(child) = named(&e, "child_conversation_id").and_then(session_id_of) {
                    let parent = named(&e, "parent_conversation_id").and_then(session_id_of).unwrap_or(id);
                    if child != parent {
                        stopped.push((child, parent, at));
                    }
                }
            } else if hook != Some("stop") && run.ended_at.is_some_and(|end| at > end) {
                // A stop ends a turn and never starts one: a run that fails
                // has its stop after its sessionEnd.
                run.ended_at = None;
            }
            if hook == Some("afterFileEdit") {
                if let Some(p) = str_of(field(&e, "file_path")).and_then(absolute) {
                    let file = Style::from(path_style(&p)).resolve(&[&p]);
                    push_edit(&mut run.edits, &file, js_min(at, now));
                }
            }
        }
        // A subagent that changed no file has no run, and gets none here.
        for (child, parent, at) in stopped {
            if let Some(run) = runs.get_mut(&child) {
                // One that went on editing well after was resumed.
                if run.updated_at - at < SETTLE_MS {
                    run.ended_at = Some(js_max(run.updated_at, at));
                }
                run.parent_id = Some(parent);
            }
        }
        if runs.len() > SESSIONS_MAX {
            let mut by_age: Vec<(f64, String)> = runs.iter().map(|(k, r)| (r.updated_at, k.to_string())).collect();
            by_num(&mut by_age, |x| x.0);
            for (_, k) in by_age.into_iter().take(runs.len() - SESSIONS_MAX) {
                runs.remove(&k);
            }
        }
        self.runs = runs;
        self.prune(now);
        Ok(())
    }

    fn prune(&mut self, now: f64) {
        self.runs.retain(|_, r| !older(now, r.updated_at, DAY_MS));
        for (_, r) in self.runs.iter_mut() {
            prune_edits(&mut r.edits, now);
        }
    }
}

/// A check alone, as a vendor reader that's always there to get.
struct Only<'a, 'b>(&'a mut Check<'b>);

impl Vendor for Only<'_, '_> {
    fn missing(&mut self, _: &str, _: Option<&str>) -> Result<(), Threw> {
        Ok(())
    }
    fn check(&mut self, record: &Value, version: Option<&str>) -> Result<Checked, Threw> {
        (self.0)(record, version)
    }
}

impl NativeReader for Cursor {
    /// Reads the hook's file at `at`. A vendor reader that couldn't be got,
    /// or a check that threw, is reported, as cursor.js's read reports
    /// both.
    fn read(&mut self, at: &str, now: f64, files: &mut dyn Files, vendor: &mut dyn Vendor) -> Result<(), String> {
        self.read_with(Some(at), now, files, vendor).map_err(|Threw| VENDOR_FAILED.to_string())
    }

    fn source_state(&self) -> &'static str {
        self.file_state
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
                    app: "cursor",
                    raw_id: &r.raw_id,
                    title: titled("Cursor", r.cwd.as_deref()),
                    cwd: r.cwd.as_deref(),
                    created_at: Out::Num(r.created_at),
                    updated_at: Out::Num(r.updated_at),
                    archived: false,
                    model: None,
                    branch: None,
                    subagent_of: r.parent_id.as_deref(),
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
                    ("createdAt", Out::Num(r.created_at)),
                    ("updatedAt", Out::Num(r.updated_at)),
                    ("parentId", Out::opt_str(r.parent_id.as_deref())),
                    ("endedAt", Out::opt_num(r.ended_at)),
                    ("edits", edits_out(&r.edits)),
                ])
            })
            .collect()
    }
}

/// The reader's row on the map: the file XenoNet's Cursor hook writes,
/// XENONET_CURSOR_EVENTS when that names one, else the one in XenoNet's
/// state folder.
pub struct Row;

impl xenonet_adapter::reader::Native for Row {
    fn source(&self) -> &'static str {
        "cursor"
    }
    fn block(&self) -> &'static str {
        "cursor-sessions"
    }
    fn what(&self) -> &'static str {
        "the Cursor hook's file"
    }
    fn schema(&self) -> &'static str {
        SOURCE
    }
    fn at(&self, paths: &xenonet_adapter::reader::Paths<'_>) -> String {
        let named = paths.var("XENONET_CURSOR_EVENTS");
        cursor_events_file(named.as_deref(), if named.is_some() { "" } else { paths.state_dir })
    }
    fn make(&self) -> Box<dyn NativeReader> {
        Box::new(Cursor::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_sources::native::files::StdFiles;
    use xenonet_sources::native::no_check;

    #[test]
    fn a_conversation_is_a_session_until_it_goes_stale() {
        let dir = std::env::temp_dir().join(format!("xenonet-cursor-rs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cursor-hooks.ndjson").to_string_lossy().into_owned();
        let at = "2026-10-16T12:00:00.000Z";
        let now = xenonet_text::time::parse_iso(at).unwrap();
        let line = |hook: &str, extra: &str| {
            format!("{{\"hook_event_name\":\"{hook}\",\"conversation_id\":\"6b0e5f1c-1111\",\"workspace_roots\":[\"/w/atlas\"],\"at\":\"{at}\"{extra}}}\n")
        };
        std::fs::write(&file, line("afterFileEdit", ",\"file_path\":\"/w/atlas/notes.txt\"")).unwrap();
        let mut c = Cursor::new();
        c.read(Some(&file), now, &mut StdFiles, &mut no_check).unwrap();
        let r = c.runs.get("cursor:6b0e5f1c-1111").unwrap();
        assert_eq!((r.cwd.as_deref(), r.ended_at), (Some("/w/atlas"), None));
        assert_eq!(r.edits.keys().collect::<Vec<_>>(), ["/w/atlas/notes.txt"]);
        std::fs::write(&file, line("afterFileEdit", "") + &line("sessionEnd", "")).unwrap();
        c.read(Some(&file), now, &mut StdFiles, &mut no_check).unwrap();
        assert_eq!(c.runs.get("cursor:6b0e5f1c-1111").unwrap().ended_at, Some(now));
        c.read(Some(&file), now + DAY_MS + 1.0, &mut StdFiles, &mut no_check).unwrap();
        assert_eq!(c.runs.len(), 0, "a day later, gone");
        c.read(Some(&format!("{file}.none")), now, &mut StdFiles, &mut no_check).unwrap();
        assert_eq!(c.file_state, "missing");
        std::fs::remove_dir_all(&dir).unwrap();
        // Spelled as on a unix host; Windows writes the same file with backslashes.
        if cfg!(unix) {
            assert_eq!(cursor_events_file(None, "/s"), "/s/cursor-hooks.ndjson");
        }
    }

    /// The runs of `lines`, read as the hook's file a second after the last.
    fn read_lines(name: &str, lines: &str) -> Cursor {
        let dir = std::env::temp_dir().join(format!("xenonet-cursor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cursor-hooks.ndjson").to_string_lossy().into_owned();
        std::fs::write(&file, lines).unwrap();
        let mut c = Cursor::new();
        let now = xenonet_text::time::parse_iso("2026-10-16T12:01:00.000Z").unwrap();
        c.read(Some(&file), now, &mut StdFiles, &mut no_check).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        c
    }

    fn contract(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/cursor/contract").join(name)).unwrap()
    }

    const PARENT: &str = "cursor:6b0e5f1c-0000-4000-8000-000000000001";
    const CHILD: &str = "cursor:6b0e5f1c-0000-4000-8000-000000000002";

    /// What XenoNet's hook wrote of a turn Cursor's own agent ran
    /// (integrations/cursor/probe.mjs).
    #[test]
    fn a_turn_cursors_agent_ran_is_its_session_and_its_subagents() {
        let c = read_lines("contract", &contract("hook-lines.ndjson"));
        assert_eq!(c.runs.keys().collect::<Vec<_>>(), [PARENT, CHILD]);
        let at = |t: &str| xenonet_text::time::parse_iso(t);
        let (parent, child) = (c.runs.get(PARENT).unwrap(), c.runs.get(CHILD).unwrap());
        assert_eq!((parent.cwd.as_deref(), parent.parent_id.as_deref(), parent.ended_at), (Some("/w/atlas"), None, at("2026-10-16T12:00:05.000Z")));
        assert_eq!(parent.edits.keys().collect::<Vec<_>>(), ["/w/atlas/parent.txt"]);
        assert_eq!((child.cwd.as_deref(), child.parent_id.as_deref(), child.ended_at), (Some("/w/atlas"), Some(PARENT), at("2026-10-16T12:00:03.000Z")));
        assert_eq!(child.edits.keys().collect::<Vec<_>>(), ["/w/atlas/child.txt"]);
    }

    /// The events and fields the reader goes by are ones Cursor has.
    #[test]
    fn the_events_and_fields_read_are_cursors() {
        let events: Vec<String> = serde_json::from_str(&contract("hook-events.json")).unwrap();
        for e in ["sessionStart", "afterFileEdit", "subagentStop", "stop", "sessionEnd"] {
            assert!(events.iter().any(|x| x == e), "Cursor has no {e}");
        }
        let input: Value = serde_json::from_str(&contract("hook-input.json")).unwrap();
        let common = [("conversation_id", "string"), ("session_id", "string"), ("cursor_version", "string"), ("workspace_roots", "array")];
        for (event, own) in [
            ("sessionStart", vec![]),
            ("afterFileEdit", vec![("file_path", "string")]),
            ("subagentStop", vec![("parent_conversation_id", "string"), ("child_conversation_id", "string"), ("status", "string")]),
            ("stop", vec![("status", "string")]),
            ("sessionEnd", vec![("reason", "string")]),
        ] {
            for (field, kind) in common.iter().copied().chain(own) {
                assert_eq!(input[event][field], kind, "{event}'s {field}");
            }
        }
    }

    fn line(at: u32, hook: &str, id: &str, extra: &str) -> String {
        format!("{{\"at\":\"2026-10-16T12:00:{at:02}.000Z\",\"hook_event_name\":\"{hook}\",\"conversation_id\":\"{id}\"{extra}}}\n")
    }

    #[test]
    fn a_stop_after_the_end_starts_nothing_and_another_turn_does() {
        // As Cursor's agent writes them when a run fails.
        let failed = line(1, "sessionStart", "6b0e5f1c", "") + &line(2, "sessionEnd", "6b0e5f1c", ",\"reason\":\"error\"") + &line(3, "stop", "6b0e5f1c", ",\"status\":\"error\"");
        assert_eq!(read_lines("failed", &failed).runs.get("cursor:6b0e5f1c").unwrap().ended_at, xenonet_text::time::parse_iso("2026-10-16T12:00:02.000Z"));
        let again = failed + &line(4, "sessionStart", "6b0e5f1c", "");
        assert_eq!(read_lines("again", &again).runs.get("cursor:6b0e5f1c").unwrap().ended_at, None);
    }

    #[test]
    fn a_subagent_goes_by_its_parents_word() {
        let edit = |at: u32, id: &str| line(at, "afterFileEdit", id, ",\"file_path\":\"/w/a.txt\"");
        let stop = |at: u32| line(at, "subagentStop", "aaaaaaa1", ",\"parent_conversation_id\":\"aaaaaaa1\",\"child_conversation_id\":\"bbbbbbb2\"");
        // Its last edit's hook wrote after its stop's.
        let c = read_lines("late", &(edit(1, "aaaaaaa1") + &stop(2) + &edit(3, "bbbbbbb2")));
        let child = c.runs.get("cursor:bbbbbbb2").unwrap();
        assert_eq!((child.parent_id.as_deref(), child.ended_at), (Some("cursor:aaaaaaa1"), Some(child.updated_at)));
        // Resumed, it's running until it stops again.
        let c = read_lines("resumed", &(edit(1, "bbbbbbb2") + &stop(2) + &edit(30, "bbbbbbb2")));
        assert_eq!(c.runs.get("cursor:bbbbbbb2").unwrap().ended_at, None);
        // An end of its own, long after the stop, still ends it.
        let c = read_lines("own-end", &(edit(1, "bbbbbbb2") + &stop(2) + &line(30, "sessionEnd", "bbbbbbb2", "")));
        let child = c.runs.get("cursor:bbbbbbb2").unwrap();
        assert_eq!(child.ended_at, Some(child.updated_at));
        // One that changed no file adds no session.
        assert_eq!(read_lines("quiet", &(edit(1, "aaaaaaa1") + &stop(2))).runs.keys().collect::<Vec<_>>(), ["cursor:aaaaaaa1"]);
    }

    #[test]
    fn a_windows_folder_as_a_uri_has_it_is_the_folder() {
        let extra = r#","workspace_roots":["/c:/Users/nova/atlas"],"file_path":"/c:/Users/nova/atlas/notes.txt""#;
        let c = read_lines("windows", &line(1, "afterFileEdit", "6b0e5f1c", extra));
        let run = c.runs.get("cursor:6b0e5f1c").unwrap();
        assert_eq!(run.cwd.as_deref(), Some(r"C:\Users\nova\atlas"));
        assert_eq!(run.edits.keys().collect::<Vec<_>>(), [r"C:\Users\nova\atlas\notes.txt"]);
        assert_eq!((system_path("/w/atlas").as_ref(), system_path("/c:x").as_ref(), system_path(r"\\srv\share").as_ref()), ("/w/atlas", "/c:x", r"\\srv\share"));
    }

    #[test]
    fn a_conversation_with_no_id_goes_by_its_sessions() {
        let c = read_lines("blank", &line(1, "sessionEnd", "", ",\"session_id\":\"6b0e5f1c\""));
        assert_eq!(c.runs.keys().collect::<Vec<_>>(), ["cursor:6b0e5f1c"]);
    }
}
