//! What the Agent SDK (@anthropic-ai/claude-agent-sdk) reads and writes of
//! Claude Code's own files, as its listSessions(), getSessionMessages(id)
//! and renameSession(id, title) do without options. Each session is a
//! transcript, `<projects>/<folder>/<session>.jsonl`. The listing reads only
//! the first and last 64 KB of each, and finds what it shows in their
//! lines; a session's messages are a branch of its entries (`messages`).
//!
//! `integrations/claude-agent-sdk` holds what the SDK itself answers over
//! transcripts of many shapes, and `tests/agent_sdk.rs` holds this to it.
//!
//! What this leaves out of the SDK: its session stores (unused without
//! options), the calls a host program made through a tool of its own
//! (`hostHiddenToolUseIds`, which the SDK shows in place of that tool), the
//! fields of a message XenoNet doesn't show, and the skip over what
//! precedes the last compaction in files over 5 MiB. The branch stops at
//! the compaction anyway, but for one that goes back to before it (a
//! rewind, a late result): there XenoNet shows the earlier messages too,
//! which the SDK has skipped.

mod messages;

pub use messages::{messages, session_messages, Messages};

use super::desktop::is_uuid;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use xenonet_text::text::{trim, truthy};

/// The Agent SDK release whose readings these are, as the lenient
/// readers pick their schema by it.
pub const VERSION: &str = "0.3.357";

const CHUNK: u64 = 65536;
const SCAN_MAX: u64 = 16 * 1024 * 1024;

fn sorted_names(dir: &Path) -> Vec<std::fs::DirEntry> {
    xenonet_os::paths::read_dir_sorted(dir).unwrap_or_default()
}

// ---------- the head and tail of a file ----------

struct HeadTail {
    mtime: f64,
    size: u64,
    stamp: Stamp,
    head: String,
    /// None for a file the head has all of.
    tail: Option<String>,
}

impl HeadTail {
    fn tail(&self) -> &str {
        self.tail.as_deref().unwrap_or(&self.head)
    }
}

/// A file as it stood: its size, when it was last written and which file
/// it is. A transcript that still has the same one hasn't changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    ino: u64,
}

impl Stamp {
    fn of(meta: &std::fs::Metadata) -> Stamp {
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(meta);
        #[cfg(not(unix))]
        let ino = 0;
        Stamp { len: meta.len(), modified: meta.modified().ok(), ino }
    }
}

fn open_plain(file: &Path) -> std::io::Result<std::fs::File> {
    // A link to a transcript isn't one (O_NOFOLLOW in the SDK).
    let meta = std::fs::symlink_metadata(file)?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    std::fs::File::open(file)
}

fn read_at(f: &mut std::fs::File, at: u64, n: u64) -> std::io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut buf = Vec::with_capacity(n as usize);
    f.take(n).read_to_end(&mut buf)?;
    Ok(buf)
}

fn head_tail(file: &Path) -> Option<HeadTail> {
    let mut f = open_plain(file).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let head = read_at(&mut f, 0, CHUNK).ok()?;
    if head.is_empty() {
        return None;
    }
    // To the nearest millisecond, as Node makes a Date of a file's time.
    let mtime = xenonet_os::fs::mtime_ms_of(&meta).map_or(0.0, f64::round);
    let head = String::from_utf8_lossy(&head).into_owned();
    let tail = if size > CHUNK { Some(String::from_utf8_lossy(&read_at(&mut f, size - CHUNK, CHUNK).ok()?).into_owned()) } else { None };
    Some(HeadTail { mtime, size, stamp: Stamp::of(&meta), head, tail })
}

// ---------- finding values in the text ----------

// The value after a key's opening quote: to the next quote no backslash
// escapes; None when it never closes.
fn value_at(text: &str, from: usize) -> Option<String> {
    let b = text.as_bytes();
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(unescaped(&text[from..i])),
            _ => i += 1,
        }
    }
    None
}

// A JSON string's text without its quotes, as it is when it isn't one.
fn unescaped(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    xenonet_text::json::parse(&format!("\"{raw}\"")).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| raw.to_string())
}

fn starts(text: &str, pat: &str) -> Vec<usize> {
    text.match_indices(pat).map(|(i, _)| i + pat.len()).collect()
}

// How much of the text, back from the end, last_value looks at first.
const STRETCH: usize = 8192;

/// The last `"key":"…"` (or `"key": "…"`) in the text that closes. It's
/// looked for a stretch of whole lines at a time from the end, where it
/// usually is: a key never spans a line break, so the matches in a
/// stretch that starts a line are those a search of the whole text finds
/// there.
fn last_value(text: &str, key: &str) -> Option<String> {
    last_value_by(text, key, STRETCH)
}

fn last_value_by(text: &str, key: &str, stretch: usize) -> Option<String> {
    let (tight, spaced) = (format!("\"{key}\":\""), format!("\"{key}\": \""));
    let mut end = text.len();
    while end > 0 {
        let from = text.as_bytes()[..end.saturating_sub(stretch)].iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
        let part = &text[from..end];
        let mut at: Vec<usize> = starts(part, &tight).into_iter().chain(starts(part, &spaced)).map(|i| from + i).collect();
        at.sort_unstable();
        if let Some(v) = at.into_iter().rev().find_map(|i| value_at(text, i)) {
            return Some(v);
        }
        end = from;
    }
    None
}

/// The first `"key":"…"`, or, only when none of those closes, the first
/// `"key": "…"`.
fn first_value(text: &str, key: &str) -> Option<String> {
    let first = |pat: String| text.find(&pat).and_then(|i| value_at(text, i + pat.len()));
    first(format!("\"{key}\":\"")).or_else(|| first(format!("\"{key}\": \"")))
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.is_empty())
}

// What a line says a key is.
enum Said {
    Text(String),
    // The line is JSON, and doesn't give the key a text.
    Nothing,
    // The line isn't JSON.
    Broken,
}

fn said(line: &str, key: &str, kind: Option<&str>) -> Said {
    let Ok(v) = xenonet_text::json::parse(line) else { return Said::Broken };
    if kind.is_some_and(|k| v.get("type").and_then(Value::as_str) != Some(k)) {
        return Said::Nothing;
    }
    v.get(key).and_then(Value::as_str).map_or(Said::Nothing, |t| Said::Text(t.to_string()))
}

/// What the last line that says it says `key` is: a line's own field, so
/// the same words quoted in a prompt or a tool's result don't count. Only
/// lines with one of `marks` in their text, and of the type `kind`, count,
/// when there are any.
fn last_said(text: &str, key: &str, marks: &[&str], kind: Option<&str>) -> Option<String> {
    last_said_by(text, key, marks, &|line| said(line, key, kind))
}

/// The same for a line Claude Code adds to the end of a transcript (a
/// title, a tag). One that was cut short and written on after is read from
/// where the new line's object starts.
fn last_noted(text: &str, key: &str, kind: &str) -> Option<String> {
    let (tight, spaced) = (format!("\"type\":\"{kind}\""), format!("\"type\": \"{kind}\""));
    let object = format!("{{{tight}");
    last_said_by(text, key, &[&tight, &spaced], &|line| match said(line, key, Some(kind)) {
        Said::Broken => match line.rfind(&object) {
            Some(at) if at > 0 && !matches!(line.as_bytes()[at - 1], b':' | b',' | b'[') => said(&line[at..], key, Some(kind)),
            _ => Said::Broken,
        },
        s => s,
    })
}

fn last_said_by(text: &str, key: &str, marks: &[&str], read: &dyn Fn(&str) -> Said) -> Option<String> {
    let pat = format!("\"{key}\":");
    let mut end = text.len();
    while let Some(at) = text[..end].rfind(&pat) {
        let from = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let line = &text[from..text[at..].find('\n').map_or(text.len(), |n| at + n)];
        if marks.is_empty() || marks.iter().any(|m| line.contains(m)) {
            if let Said::Text(t) = read(line) {
                return Some(t);
            }
        }
        end = from;
    }
    None
}

fn is_user_line(line: &str) -> bool {
    line.contains("\"type\":\"user\"") || line.contains("\"type\": \"user\"")
}

// The user lines that may hold a prompt: not a tool's result, nor what
// Claude Code wrote itself.
fn typed_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').filter(|l| is_user_line(l) && !l.contains("\"tool_result\"") && !l.contains("\"isMeta\":true") && !l.contains("\"isMeta\": true"))
}

/// A title as Claude Code keeps it: trimmed, 200 characters at most, and
/// each run of control or invisible characters a space, but for the joiner
/// that holds an emoji or a word together.
fn clean_title(raw: &str) -> String {
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\x{2028}\x{2029}]+").expect("a fixed pattern"));
    let joiner = |c: char| matches!(c, '\u{200c}' | '\u{200d}');
    let cut: String = trim(raw).chars().take(200).collect();
    let mut out = String::new();
    let mut from = 0;
    for m in HIDDEN.find_iter(&cut) {
        out.push_str(&cut[from..m.start()]);
        from = m.end();
        let run = m.as_str();
        let beside = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !xenonet_text::text::is_space(c));
        let holds =
            (beside(cut[..m.start()].chars().next_back()) || beside(cut[from..].chars().next())) && !run.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'));
        out.push(run.chars().find(|c| holds && joiner(*c)).unwrap_or(' '));
    }
    out.push_str(&cut[from..]);
    trim(&out).to_string()
}

// ---------- the first prompt ----------

// <pasted_content id="hhhh">\nBODY\n</pasted_content id="hhhh">, each
// replaced by its body, with up to two newlines before and after the tags.
fn unwrap_pastes(text: &str) -> String {
    const OPEN: &str = "<pasted_content id=\"";
    let b = text.as_bytes();
    let mut out = String::new();
    // What's been taken so far, and where to look on from.
    let (mut taken, mut from) = (0, 0);
    while let Some(at) = text[from..].find(OPEN).map(|i| i + from) {
        // Compared as bytes: what follows the tag is anyone's text, and a
        // character there can straddle the four hex digits' end.
        let id = at + OPEN.len();
        let tagged = b.len() >= id + 7 && b[id..id + 4].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c)) && &b[id + 4..id + 7] == b"\">\n";
        if !tagged {
            from = id;
            continue;
        }
        let body = id + 7;
        let close = format!("\n</pasted_content id=\"{}\">", &text[id..id + 4]);
        // The newline that ends the opening tag may be the one before the
        // closing tag: an empty paste.
        let Some(end) = text[body - 1..].find(&close).map(|e| e + body - 1) else { break };
        let mut before = at;
        while before > taken && at - before < 2 && b[before - 1] == b'\n' {
            before -= 1;
        }
        out.push_str(&text[taken..before]);
        out.push_str(text.get(body..end).unwrap_or(""));
        taken = end + close.len();
        for _ in 0..2 {
            if b.get(taken) == Some(&b'\n') {
                taken += 1;
            }
        }
        from = taken;
    }
    out.push_str(&text[taken..]);
    out
}

// What's between two tags, on one line when `line` says so.
fn between<'a>(text: &'a str, open: &str, close: &str, line: bool) -> Option<&'a str> {
    let mut from = 0;
    while let Some(s) = text[from..].find(open).map(|i| from + i + open.len()) {
        let e = text[s..].find(close)? + s;
        if !line || !text[s..e].contains(xenonet_text::text::is_line_terminator) {
            return Some(&text[s..e]);
        }
        from = s;
    }
    None
}

// Text that starts with a tag, or an interrupt marker.
fn is_markup(text: &str) -> bool {
    if text.starts_with("[Request interrupted by user") && text.contains(']') {
        return true;
    }
    let Some(tag) = xenonet_text::text::trim_start(text).strip_prefix('<') else { return false };
    if !tag.starts_with(|c: char| c.is_ascii_lowercase()) {
        return false;
    }
    let after = tag.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    after.starts_with(|c: char| c == '>' || xenonet_text::text::is_space(c))
}

fn cut_200(text: &str) -> String {
    if xenonet_text::utf16::len(text) <= 200 {
        return text.to_string();
    }
    format!("{}…", trim(xenonet_text::utf16::whole_head(text, 200)))
}

// What someone typed in a user line. What to show when no line has a
// prompt (the command it ran) goes to `instead`, the first of those.
fn prompt_of(obj: &Value, instead: &mut String) -> Option<String> {
    let on = |k: &str| obj.get(k) == Some(&Value::Bool(true));
    if obj.get("type").and_then(Value::as_str) != Some("user") || on("isMeta") || on("isCompactSummary") {
        return None;
    }
    let texts: Vec<&str> = match obj.get("message")?.get("content")? {
        Value::String(s) => vec![s],
        Value::Array(blocks) => {
            let kind = |b: &Value| b.get("type").and_then(Value::as_str).map(str::to_string);
            if blocks.iter().any(|b| kind(b).as_deref() == Some("tool_result")) {
                return None;
            }
            blocks.iter().filter(|b| kind(b).as_deref() == Some("text")).filter_map(|b| b.get("text").and_then(Value::as_str)).collect()
        }
        _ => return None,
    };
    let last = texts.len().saturating_sub(1);
    for (i, t) in texts.iter().enumerate() {
        let text = unwrap_pastes(t).replace('\n', " ");
        let text = trim(&text);
        if text.is_empty() {
            continue;
        }
        if let Some(name) = between(text, "<command-name>", "</command-name>", true) {
            if instead.is_empty() {
                *instead = name.to_string();
            }
            continue;
        }
        if let Some(input) = between(text, "<bash-input>", "</bash-input>", false) {
            return Some(format!("! {}", trim(input)));
        }
        if is_markup(text) {
            // What a person typed in VS Code after what it added.
            let typed =
                obj.get("entrypoint").and_then(Value::as_str) == Some("claude-vscode") && obj.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str) == Some("human");
            if typed && texts[i] == texts[last] && instead.is_empty() {
                *instead = cut_200(text);
            }
            continue;
        }
        return Some(cut_200(text));
    }
    None
}

fn first_prompt(head: &str) -> String {
    let mut instead = String::new();
    for line in typed_lines(head) {
        if line.contains("\"isCompactSummary\":true") || line.contains("\"isCompactSummary\": true") {
            continue;
        }
        let Ok(obj) = xenonet_text::json::parse(line) else { continue };
        if let Some(p) = prompt_of(&obj, &mut instead) {
            return p;
        }
    }
    instead
}

// "Image" or "Document", for a session that began with one.
fn attached(head: &str) -> Option<String> {
    typed_lines(head).find_map(|l| {
        let has = |kind: &str| l.contains(&format!("\"type\":\"{kind}\"")) || l.contains(&format!("\"type\": \"{kind}\""));
        [("image", "Image"), ("document", "Document")].into_iter().find(|(k, _)| has(k)).map(|(_, name)| name.to_string())
    })
}

// What another session's message said, for a session one began.
fn sent_by_another(head: &str) -> Option<String> {
    static MESSAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<cross-session-message\b[^>]*>(?:\\n)+((?:[^"\\]|\\[^n])+)"#).expect("a fixed pattern"));
    head.split('\n').filter(|l| is_user_line(l)).find_map(|l| {
        let m = MESSAGE.captures_iter(l).filter_map(|c| c.get(1)).find(|m| !m.as_str().starts_with("</"))?;
        (!l.contains("\"tool_result\"")).then(|| clean_title(&unescaped(m.as_str())))
    })
}

fn voice_call(text: &str) -> bool {
    text.contains("\"subtype\":\"voice_call_talk\"") || text.contains("\"subtype\": \"voice_call_talk\"")
}

// ---------- continued in another session ----------

fn continued_in(tail: &str) -> Option<String> {
    if !tail.contains("\"type\":\"continued-in\"") {
        return None;
    }
    for line in tail.split('\n').rev() {
        if !(line.contains("\"type\":\"continued-in\"") || line.contains("\"type\":\"user\"") || line.contains("\"type\":\"assistant\"")) {
            continue;
        }
        let Ok(v) = xenonet_text::json::parse(line) else { continue };
        match v.get("type").and_then(Value::as_str) {
            Some("continued-in") => return v.get("continuedInSessionId").and_then(Value::as_str).filter(|i| is_uuid(i)).map(str::to_string),
            Some("assistant") if !truthy(v.get("isApiErrorMessage")) && v.get("message").and_then(|m| m.get("stop_reason")).is_some_and(Value::is_string) => return None,
            Some("user") if prompt_of(&v, &mut String::new()).is_some() => return None,
            _ => {}
        }
    }
    None
}

// Whether the session it continued in has a conversation of its own.
fn continued_elsewhere(file: &Path, id: &str) -> bool {
    let target = file.with_file_name(format!("{id}.jsonl"));
    let Some(t) = head_tail(&target) else { return false };
    let mark = "\"parentUuid\":";
    if t.head.contains(mark) || t.tail().contains(mark) {
        return true;
    }
    if t.size <= CHUNK {
        return false;
    }
    let Ok(mut f) = open_plain(&target) else { return false };
    let mut at = 0u64;
    let mut carry = Vec::new();
    while at < t.size {
        if at >= SCAN_MAX {
            return true;
        }
        let Ok(chunk) = read_at(&mut f, at, 1 << 20) else { return false };
        if chunk.is_empty() {
            return false;
        }
        at += chunk.len() as u64;
        carry.extend_from_slice(&chunk);
        if carry.windows(mark.len()).any(|w| w == mark.as_bytes()) {
            return true;
        }
        let keep = carry.len().saturating_sub(mark.len());
        carry.drain(..keep);
    }
    false
}

// ---------- a session's sidecars ----------

// A file Claude Code keeps beside the transcript, in the session's own
// folder.
fn sidecar(file: &Path, id: &str, name: &str) -> Option<Value> {
    let bytes = xenonet_os::fs::read_capped(&file.parent()?.join(id).join(name), SIDECAR_MAX).ok()?;
    xenonet_text::json::parse(&String::from_utf8_lossy(&bytes)).ok()
}

// The most of one that's read: they're a few hundred bytes.
const SIDECAR_MAX: u64 = 64 * 1024;

// A name you gave a session.
fn sidecar_title(file: &Path, id: &str) -> Option<String> {
    nonempty(sidecar(file, id, "custom-title.json")?.get("customTitle")?.as_str().map(clean_title))
}

// Whether the session was archived (or unarchived), and when.
fn archived_at(file: &Path, id: &str) -> Option<(bool, f64)> {
    let v = sidecar(file, id, "archived.json")?;
    let at = v.get("at").and_then(Value::as_str).filter(|a| a.contains('T') && (a.ends_with('Z') || a.contains('+') || a.rfind('-') > a.find('T')))?;
    Some((v.get("archived")?.as_bool()?, xenonet_text::time::parse_iso(at)?))
}

// When the last prompt in the text was sent: one unarchives a session.
fn last_prompted(text: &str) -> Option<f64> {
    text.split('\n')
        .filter(|l| (l.contains("\"user\"") || l.contains("\"queued_command\"")) && !l.contains("\"tool_result\""))
        .filter_map(|l| prompted_at(&xenonet_text::json::parse(l).ok()?))
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))))
}

// When a person sent this line, if one did: a prompt, or one typed while a
// turn ran, and not what Claude Code or another agent wrote.
fn prompted_at(e: &Value) -> Option<f64> {
    let on = |o: &Value, k: &str| o.get(k).is_some_and(|v| v != &Value::Bool(false));
    let (content, origin) = match e.get("type").and_then(Value::as_str)? {
        "user" => {
            const NOT_TYPED: [&str; 11] = [
                "isCompactSummary",
                "isSidechain",
                "isVirtual",
                "isVisibleInTranscriptOnly",
                "isMeta",
                "textNotTyped",
                "handedOff",
                "queueSkipAttachments",
                "persist",
                "wakeupSource",
                "scheduledTaskId",
            ];
            if NOT_TYPED.iter().any(|k| on(e, k))
                || e.get("toolUseResult").is_some_and(|v| !v.is_null())
                || e.get("turnOrigin").is_some_and(|t| !matches!(t.as_str(), Some("human" | "sdk" | "unknown")))
            {
                return None;
            }
            (e.get("message")?.get("content")?, e.get("origin"))
        }
        "attachment" => {
            let a = e.get("attachment").filter(|a| a.get("type").and_then(Value::as_str) == Some("queued_command"))?;
            if on(e, "isSidechain") || on(a, "isMeta") || a.get("commandMode").is_some_and(|m| !matches!(m.as_str(), Some("prompt" | "bash"))) {
                return None;
            }
            (a.get("prompt")?, a.get("origin"))
        }
        _ => return None,
    };
    if origin.is_some_and(|o| o.get("kind").and_then(Value::as_str) != Some("human")) {
        return None;
    }
    let blocks = match content {
        Value::String(s) => vec![json!({ "type": "text", "text": s })],
        Value::Array(b) => b.clone(),
        _ => Vec::new(),
    };
    let is = |b: &Value, k: &str| b.get("type").and_then(Value::as_str) == Some(k);
    if blocks.iter().any(|b| is(b, "tool_result")) {
        return None;
    }
    let texts: Vec<&str> = blocks.iter().map(|b| xenonet_text::text::trim_start(b.get("text").and_then(Value::as_str).unwrap_or(""))).collect();
    let typed = if origin.is_some() {
        texts.iter().any(|t| !t.is_empty()) && !texts.iter().any(|t| t.starts_with("<command-name>"))
    } else {
        prompt_of(&json!({ "type": "user", "message": { "content": content } }), &mut String::new()).is_some() || texts.iter().any(|t| t.starts_with("<command-message>"))
    };
    if !typed && !blocks.iter().any(|b| is(b, "image") || is(b, "document")) {
        return None;
    }
    xenonet_text::time::parse_iso(e.get("timestamp").and_then(Value::as_str)?)
}

// ---------- listSessions ----------

/// What a listing takes from a transcript's head and tail: all of it but
/// what's in other files (the sidecar's name, whether it was archived, and
/// whether a session it continued in has begun). Kept from one listing to
/// the next while the transcript stays as it was, so an unchanged one
/// isn't read again.
#[derive(Clone, Debug)]
struct Seen {
    stamp: Stamp,
    mtime: f64,
    size: u64,
    /// The session this one continued in, by its tail.
    continued: Option<String>,
    /// A subagent's transcript, which isn't a session of its own.
    sidechain: bool,
    /// The name in the tail, even an empty one: only when there's none at
    /// all is the sidecar's looked at.
    tail_title: Option<String>,
    /// The name when neither the tail nor the sidecar has one.
    later_title: Option<String>,
    first: Option<String>,
    created: Option<f64>,
    /// What it's called without a name.
    later_summary: Option<String>,
    branch: Option<String>,
    cwd: Option<String>,
    tag: Option<String>,
    /// When it was last sent a prompt, as its head and tail have it.
    prompted: Option<f64>,
    /// What started the session, as its lines say (`cli`, `t3-code`…).
    entrypoint: Option<String>,
}

impl Seen {
    fn of(t: &HeadTail) -> Seen {
        let (head, tail) = (&t.head, t.tail());
        let first_line = head.split('\n').next().unwrap_or("");
        let first = nonempty(Some(first_prompt(head)));
        let title = |text: &str| last_noted(text, "customTitle", "custom-title");
        let named = |text: &str| nonempty(last_noted(text, "aiTitle", "ai-title"));
        Seen {
            stamp: t.stamp,
            mtime: t.mtime,
            size: t.size,
            continued: continued_in(tail),
            sidechain: first_line.contains("\"isSidechain\":true") || first_line.contains("\"isSidechain\": true"),
            tail_title: title(tail),
            later_title: nonempty(title(head)).or_else(|| named(tail)).or_else(|| named(head)),
            created: first_value(head, "timestamp").and_then(|s| xenonet_text::time::parse_iso(&s)),
            later_summary: nonempty(last_said(tail, "lastPrompt", &[], None))
                .or_else(|| nonempty(last_said(tail, "summary", &[], None)))
                .or_else(|| first.clone())
                .or_else(|| attached(head))
                .or_else(|| nonempty(sent_by_another(head)))
                .or_else(|| (voice_call(head) || voice_call(tail)).then(|| "Voice call".to_string())),
            first,
            branch: nonempty(last_value(tail, "gitBranch")).or_else(|| nonempty(first_value(head, "gitBranch"))),
            cwd: nonempty(last_said(tail, "relocatedCwd", &["\"type\":\"relocated\""], Some("relocated"))).or_else(|| nonempty(first_value(head, "cwd"))),
            tag: nonempty(last_noted(tail, "tag", "tag")),
            prompted: last_prompted(tail).into_iter().chain(t.tail.as_ref().and_then(|_| last_prompted(head))).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))),
            entrypoint: nonempty(first_value(head, "entrypoint")),
        }
    }
}

fn listing(id: &str, file: &Path, t: &Seen) -> Option<Value> {
    if t.sidechain {
        return None;
    }
    let sidecar = if t.tail_title.is_none() { sidecar_title(file, id) } else { None };
    let custom = nonempty(t.tail_title.clone()).or(sidecar).or_else(|| t.later_title.clone());
    let summary = custom.clone().or_else(|| t.later_summary.clone())?;
    // A prompt sent since unarchives it.
    let archived = archived_at(file, id).map(|(on, at)| on && t.prompted.is_none_or(|p| p <= at));
    let mut m = Map::new();
    m.insert("sessionId".into(), json!(id));
    m.insert("summary".into(), json!(summary));
    m.insert("lastModified".into(), xenonet_text::json::number(t.mtime));
    m.insert("fileSize".into(), json!(t.size));
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            m.insert(k.into(), v);
        }
    };
    let text = |v: &Option<String>| v.clone().map(Value::String);
    put("customTitle", custom.map(Value::String));
    put("firstPrompt", text(&t.first));
    put("gitBranch", text(&t.branch));
    put("cwd", text(&t.cwd));
    put("tag", text(&t.tag));
    // Not the SDK's own field: the reader adds what the transcript says
    // started the session.
    put("entrypoint", text(&t.entrypoint));
    put("createdAt", t.created.map(xenonet_text::json::number));
    put("archived", archived.map(Value::Bool));
    Some(Value::Object(m))
}

/// What listings read of each transcript, by its path, kept from one
/// listing to the next.
#[derive(Default)]
pub struct Listings {
    seen: HashMap<PathBuf, Seen>,
}

// How many transcripts are read at once when many are new or changed, as
// they all are at the start; fewer than READ_TOGETHER are read in turn.
const READERS: usize = 4;
const READ_TOGETHER: usize = 64;

fn read_one(file: &Path) -> Option<(PathBuf, Seen)> {
    head_tail(file).map(|t| (file.to_path_buf(), Seen::of(&t)))
}

fn read_all(files: &[PathBuf]) -> Vec<(PathBuf, Seen)> {
    let readers = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(READERS);
    if files.len() < READ_TOGETHER || readers < 2 {
        return files.iter().filter_map(|f| read_one(f)).collect();
    }
    std::thread::scope(|s| {
        let parts: Vec<_> = files.chunks(files.len().div_ceil(readers)).map(|part| s.spawn(move || part.iter().filter_map(|f| read_one(f)).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    })
}

/// listSessions(): every session's listing, newest first.
pub fn list_sessions(projects_dir: &str) -> Vec<Value> {
    list_sessions_with(projects_dir, &mut Listings::default())
}

/// listSessions(), with what earlier listings read: a transcript that
/// hasn't changed since isn't read again. Only its sidecar's name, and
/// whether a session it continued in has begun, are looked at each time.
pub fn list_sessions_with(projects_dir: &str, listings: &mut Listings) -> Vec<Value> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for folder in sorted_names(Path::new(projects_dir)) {
        if !folder.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for f in sorted_names(&folder.path()) {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".jsonl").filter(|s| is_uuid(s)) else { continue };
            files.push((id.to_string(), f.path()));
        }
    }
    let mut seen: HashMap<PathBuf, Seen> = HashMap::with_capacity(files.len());
    let mut stale = Vec::new();
    for (_, file) in &files {
        let now = std::fs::symlink_metadata(file).ok().filter(|m| m.file_type().is_file()).map(|m| Stamp::of(&m));
        match listings.seen.remove(file) {
            Some(s) if Some(s.stamp) == now => {
                seen.insert(file.clone(), s);
            }
            _ => stale.push(file.clone()),
        }
    }
    seen.extend(read_all(&stale));
    let mut found: Vec<(String, f64, Value)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (id, file) in &files {
        let Some(t) = seen.get(file) else { continue };
        if let Some(other) = &t.continued {
            if continued_elsewhere(file, other) {
                continue;
            }
        }
        let Some(l) = listing(id, file, t) else { continue };
        match at.get(id) {
            Some(&k) => {
                if t.mtime > found[k].1 {
                    found[k] = (id.clone(), t.mtime, l);
                }
            }
            None => {
                at.insert(id.clone(), found.len());
                found.push((id.clone(), t.mtime, l));
            }
        }
    }
    listings.seen = seen;
    found.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    found.into_iter().map(|(_, _, l)| l).collect()
}

// ---------- a session by its id ----------

fn find_file(projects_dir: &str, id: &str) -> Option<PathBuf> {
    sorted_names(Path::new(projects_dir)).into_iter().map(|d| d.path().join(format!("{id}.jsonl"))).find(|f| std::fs::metadata(f).is_ok_and(|m| m.len() > 0))
}

// ---------- renameSession ----------

/// renameSession(id, title): a custom-title line appended to the session's
/// transcript, the first one found.
pub fn rename_session(projects_dir: &str, id: &str, title: &str) -> Result<(), String> {
    use std::io::Write;
    if !is_uuid(id) {
        return Err(format!("Invalid sessionId: {id}"));
    }
    let title = trim(title);
    if title.is_empty() {
        return Err("title must be non-empty".into());
    }
    let line = format!("{}\n", xenonet_text::json::stringify(&json!({ "type": "custom-title", "customTitle": title, "sessionId": id }), 0));
    let folders = xenonet_os::paths::read_dir_sorted(Path::new(projects_dir)).map_err(|_| format!("Session {id} not found (no projects directory)"))?;
    for d in folders {
        let file = d.path().join(format!("{id}.jsonl"));
        let mut f = match std::fs::OpenOptions::new().append(true).open(&file) {
            Ok(f) => f,
            Err(e) if matches!(xenonet_os::fs::code_of(&e), Some("ENOENT" | "ENOTDIR")) => continue,
            Err(e) => return Err(e.to_string()),
        };
        if f.metadata().map_err(|e| e.to_string())?.len() == 0 {
            continue;
        }
        return f.write_all(line.as_bytes()).map_err(|e| e.to_string());
    }
    Err(format!("Session {id} not found in any project directory"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0190d3e0-0000-7000-8000-000000000001";
    const B: &str = "0190d3e0-0000-7000-8000-000000000002";

    fn write(dir: &Path, id: &str, lines: &[Value]) {
        std::fs::create_dir_all(dir).expect("a folder");
        let text: String = lines.iter().map(|l| xenonet_text::json::stringify(l, 0) + "\n").collect();
        std::fs::write(dir.join(format!("{id}.jsonl")), text).expect("a transcript");
    }

    #[test]
    fn lists_sessions_as_the_sdk_does() {
        let root = std::env::temp_dir().join(format!("xenonet-wire-sdk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = root.join("-Users-nova-Projects-atlas");
        write(
            &p,
            A,
            &[
                json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": A, "cwd": "/Users/nova/Projects/atlas", "gitBranch": "main", "timestamp": "2026-10-17T10:00:00.000Z", "message": { "role": "user", "content": "<command-name>/init</command-name>" } }),
                json!({ "type": "user", "uuid": "u2", "parentUuid": "u1", "sessionId": A, "timestamp": "2026-10-17T10:00:01.000Z", "message": { "role": "user", "content": "Add partial\nrefunds" } }),
                json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u2", "sessionId": A, "timestamp": "2026-10-17T10:00:02.000Z", "message": { "id": "m1", "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": {} }] } }),
                json!({ "type": "user", "uuid": "u3", "parentUuid": "a1", "sessionId": A, "timestamp": "2026-10-17T10:00:03.000Z", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }] } }),
                json!({ "type": "assistant", "uuid": "a2", "parentUuid": "u3", "sessionId": A, "timestamp": "2026-10-17T10:00:04.000Z", "message": { "id": "m2", "role": "assistant", "content": [{ "type": "text", "text": "Done" }] } }),
            ],
        );
        write(&p, B, &[json!({ "type": "user", "isSidechain": true, "uuid": "x", "message": { "content": "side" } })]);
        let list = list_sessions(&root.to_string_lossy());
        assert_eq!(list.len(), 1, "a sidechain's session isn't listed");
        let s = &list[0];
        assert_eq!((s["sessionId"].as_str(), s["summary"].as_str(), s["firstPrompt"].as_str()), (Some(A), Some("Add partial refunds"), Some("Add partial refunds")));
        assert_eq!((s["cwd"].as_str(), s["gitBranch"].as_str()), (Some("/Users/nova/Projects/atlas"), Some("main")));
        assert!(s.get("customTitle").is_none());
        assert!(s["createdAt"].as_f64().is_some());
        rename_session(&root.to_string_lossy(), A, "  Refunds  ").expect("renamed");
        let list = list_sessions(&root.to_string_lossy());
        assert_eq!((list[0]["customTitle"].as_str(), list[0]["summary"].as_str()), (Some("Refunds"), Some("Refunds")));
        assert!(rename_session(&root.to_string_lossy(), "nope", "x").is_err());
        let ms = session_messages(&root.to_string_lossy(), A);
        let uuids: Vec<&str> = ms.iter().filter_map(|m| m["uuid"].as_str()).collect();
        assert_eq!(uuids, ["u1", "u2", "a1", "u3", "a2"]);
        assert_eq!(ms[1]["message"]["content"], "Add partial\nrefunds");
        assert!(session_messages(&root.to_string_lossy(), B).is_empty(), "a sidechain's messages aren't the session's");
        std::fs::remove_dir_all(&root).expect("cleaned up");
    }

    #[test]
    fn values_found_in_the_text() {
        let t = r#"{"customTitle":"a"} {"customTitle": "b\"c"} {"customTitle":"open"#;
        assert_eq!(last_value(t, "customTitle").as_deref(), Some("b\"c"));
        assert_eq!(first_value(t, "customTitle").as_deref(), Some("a"));
        assert_eq!(cut_200(&"x".repeat(250)).chars().count(), 201);
        assert!(is_markup("<system-reminder>hi"));
        assert!(!is_markup("Fix <b> tags"));
        assert_eq!(unwrap_pastes("see\n<pasted_content id=\"a1b2\">\nbody\n</pasted_content id=\"a1b2\">\nend"), "seebodyend");
        // A character across the id's end is no id: the text stays as it is.
        for odd in ["<pasted_content id=\"€€\">", "<pasted_content id=\"abcdé", "<pasted_content id=\"abc€\">"] {
            assert_eq!(unwrap_pastes(odd), odd);
        }
    }

    // A fixed run of numbers, for the texts and transcripts the tests below
    // make up.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    // The searches as they were, over the whole text.
    fn last_value_whole(text: &str, key: &str) -> Option<String> {
        let mut at: Vec<usize> = starts(text, &format!("\"{key}\":\"")).into_iter().chain(starts(text, &format!("\"{key}\": \""))).collect();
        at.sort_unstable();
        at.into_iter().rev().find_map(|i| value_at(text, i))
    }

    fn first_value_whole(text: &str, key: &str) -> Option<String> {
        [format!("\"{key}\":\""), format!("\"{key}\": \"")].iter().find_map(|p| starts(text, p).first().and_then(|&i| value_at(text, i)))
    }

    #[test]
    fn values_found_from_the_end_are_those_the_whole_text_has() {
        let bits = ["\"k\":\"", "\"k\": \"", "\n", "x", "\\\"", "\"", "\\\\", "k", ":", " ", "é"];
        let mut d = Dice(0x9e37_79b9_7f4a_7c15);
        for _ in 0..5000 {
            let n = d.roll(48);
            let text: String = (0..n).map(|_| bits[d.roll(bits.len())]).collect();
            for stretch in [1, 2, 5, 16, STRETCH] {
                assert_eq!(last_value_by(&text, "k", stretch), last_value_whole(&text, "k"), "{text:?}, {stretch} at a time");
            }
            assert_eq!(first_value(&text, "k"), first_value_whole(&text, "k"), "{text:?}");
        }
    }

    #[test]
    fn a_listing_reads_again_only_what_changed() {
        let root = std::env::temp_dir().join(format!("xenonet-wire-sdk-listings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = root.join("-Users-nova-Projects-atlas");
        let dir = root.to_string_lossy().into_owned();
        let prompt = |id: &str, text: &str| json!({ "type": "user", "uuid": "u1", "sessionId": id, "cwd": "/Users/nova/Projects/atlas", "timestamp": "2026-10-17T10:00:00.000Z", "message": { "role": "user", "content": text } });
        write(&p, A, &[prompt(A, "Add partial refunds")]);
        write(&p, B, &[prompt(B, "Review the refunds change")]);
        let mut l = Listings::default();
        assert_eq!(list_sessions_with(&dir, &mut l), list_sessions(&dir));
        assert_eq!(l.seen.len(), 2);
        // A name in the sidecar shows though the transcript is as it was.
        std::fs::create_dir_all(p.join(A)).expect("a folder");
        std::fs::write(p.join(A).join("custom-title.json"), r#"{"customTitle":"Refunds"}"#).expect("a sidecar");
        let list = list_sessions_with(&dir, &mut l);
        assert_eq!(list, list_sessions(&dir));
        assert!(list.iter().any(|s| s["customTitle"] == "Refunds"));
        // A transcript written to is read again.
        rename_session(&dir, B, "Review").expect("renamed");
        let list = list_sessions_with(&dir, &mut l);
        assert_eq!(list, list_sessions(&dir));
        assert!(list.iter().any(|s| s["customTitle"] == "Review"));
        // One that's gone is forgotten.
        std::fs::remove_file(p.join(format!("{A}.jsonl"))).expect("removed");
        assert_eq!(list_sessions_with(&dir, &mut l).len(), 1);
        assert_eq!(l.seen.len(), 1);
        std::fs::remove_dir_all(&root).expect("cleaned up");
    }
}
