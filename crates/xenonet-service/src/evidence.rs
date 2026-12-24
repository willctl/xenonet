//! What a confined run leaves behind, kept where it can't change it
//! (docs/design/confinement.md, "What a run leaves behind").
//!
//! A run in its app's sandbox writes only its folder and its temp folder,
//! and one in a cell reaches no file of this machine at all, so what
//! XenoNet reads from the run's own output as it comes and keeps in its
//! state folder is out of the run's reach. For each run that is one file
//! here, `evidence/<run>.json`: how many bytes the run printed and their
//! SHA-256, the same for the log kept of them, and the signs read from
//! every line (`xenonet_sources::refusals::signs`), those the log had no
//! room for included. It is written again as the run goes, so a run that is
//! killed, or a XenoNet that stops, leaves what was seen until then.
//!
//! The hash says whether the log is still what was written, and no more: a
//! program of yours outside any sandbox can write both files.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use xenonet_os::sync::Locked as _;
use xenonet_sources::refusals::signs::{self, Bounds, Signs};
use xenonet_text::time::now_ms;

/// Records older than this go. A run's log goes sooner, and its record says
/// so.
const KEEP_MS: f64 = 30.0 * 86_400e3;
/// The most records shown: the newest.
const SHOWN: usize = 200;
/// How long a change in what was only counted may wait to be written. A new
/// sign is written at once.
const EVERY: Duration = Duration::from_secs(2);

/// The model providers' addresses, which a run has no reason to ask itself:
/// its app does.
const MODEL_HOSTS: &[&str] = &["api.anthropic.com", "api.openai.com", "chatgpt.com", "api.x.ai", "generativelanguage.googleapis.com"];
/// The variables that name one in a run's environment.
const MODEL_VARS: &[&str] = &["ANTHROPIC_BASE_URL", "OPENAI_BASE_URL"];
/// The settings, hooks and servers of the apps that run confined, and the
/// folders a cell's are in. Not the whole of `.claude`, which holds the
/// plans and notes Claude Code writes as it works.
const SETTINGS: &[&str] = &[
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".claude/hooks",
    ".claude/agents",
    ".claude/skills",
    ".claude/commands",
    ".claude/plugins",
    ".claude.json",
    ".mcp.json",
    ".codex/config.toml",
    ".codex/hooks.json",
    ".codex/hooks",
    ".codex/rules",
    ".agents",
    "/etc/claude-code",
    "/etc/codex",
    "/etc/xenonet-cell",
];
const SIGN_INS: &[&str] = &[".claude/.credentials.json", ".codex/auth.json", ".grok/auth.json"];

/// What a run whose folder is one of `folders` may do without a sign.
pub fn bounds(folders: Vec<String>, home: &str) -> Bounds {
    Bounds { folders, home: home.to_owned(), model_hosts: MODEL_HOSTS, model_vars: MODEL_VARS, settings: SETTINGS, sign_ins: SIGN_INS }
}

fn hex(h: Sha256) -> String {
    h.finalize().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Bytes counted and hashed as they come.
#[derive(Clone, Default)]
struct Chain {
    bytes: u64,
    hash: Sha256,
}

impl Chain {
    fn take(&mut self, bytes: &[u8]) {
        self.bytes += bytes.len() as u64;
        self.hash.update(bytes);
    }
    fn now(&self) -> Value {
        json!({ "bytes": self.bytes, "sha256": hex(self.hash.clone()) })
    }
}

/// `{ bytes, sha256 }` of what is given whole.
pub fn note_of(bytes: &[u8]) -> Value {
    let mut c = Chain::default();
    c.take(bytes);
    c.now()
}

/// Whether `file` is still what `note` says was written: `same`, `changed`,
/// `longer` (that and something after it), `gone`, or `unknown` for one
/// that can't be read or has no note.
pub fn check(file: &Path, note: &Value) -> &'static str {
    let (Some(bytes), Some(sha)) = (note["bytes"].as_u64(), note["sha256"].as_str()) else { return "unknown" };
    let mut f = match std::fs::File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return "gone",
        Err(_) => return "unknown",
    };
    let (mut hash, mut left, mut buf) = (Sha256::new(), bytes, [0u8; 16 * 1024]);
    while left > 0 {
        let most = usize::try_from(left).unwrap_or(buf.len()).min(buf.len());
        match f.read(&mut buf[..most]) {
            Ok(0) => return "changed",
            Ok(n) => {
                hash.update(&buf[..n]);
                left -= n as u64;
            }
            Err(_) => return "unknown",
        }
    }
    if hex(hash) != sha {
        return "changed";
    }
    match f.read(&mut buf) {
        Ok(0) => "same",
        Ok(_) => "longer",
        Err(_) => "unknown",
    }
}

/// A confined run being watched, as its output is read. It has no words of
/// the run in it.
pub struct Witness {
    file: PathBuf,
    record: Value,
    signs: Signs,
    printed: Chain,
    log: Chain,
    /// Lines too long to be read whole.
    unread: u64,
    wrote: Option<Instant>,
    /// Something was noted since the record was written.
    news: bool,
}

/// What a run is watched for: whose it is, where its records go, and its
/// bounds.
#[derive(Clone, Debug)]
pub struct Watch {
    pub state_dir: PathBuf,
    pub folder: String,
    pub home: String,
    pub temp: Option<String>,
}

impl Witness {
    pub fn new(watch: &Watch, run: &str, session: &str, app: &str) -> Witness {
        let dir = dir(&watch.state_dir);
        sweep(&dir, now_ms());
        // The folder by its name and by the path behind it (macOS's `/tmp`,
        // a link on the way), since a run names either.
        let mut folders = vec![watch.folder.clone()];
        folders.extend(std::fs::canonicalize(&watch.folder).ok().map(|p| p.to_string_lossy().into_owned()).filter(|p| *p != watch.folder));
        folders.extend(watch.temp.clone());
        let record = json!({
            "schema": "evidence/v1", "run": run, "session": session, "app": app, "at": now_ms(), "ended": null,
            "folder": xenonet_os::paths::tilde(&watch.folder, &watch.home),
        });
        Witness {
            file: dir.join(format!("{run}.json")),
            record,
            signs: Signs::new(bounds(folders, &watch.home)),
            printed: Chain::default(),
            log: Chain::default(),
            unread: 0,
            wrote: None,
            news: false,
        }
    }

    /// A line the run printed, whether or not the log keeps it.
    pub fn line(&mut self, line: &[u8]) {
        self.printed.take(line);
        self.news = true;
        let text = String::from_utf8_lossy(line);
        // An app that names its session once it runs (Codex, any copy): the
        // record is under the run's key until then.
        let app = self.record["app"].as_str().unwrap_or_default();
        let named = self.record["session"].as_str().is_some_and(|s| s.strip_prefix(app).is_some_and(|r| r.starts_with(':')));
        let found = if named { None } else { xenonet_engine::delivery::starts::session_of(app, &text) };
        let newly = found.is_some();
        if let Some(found) = found {
            self.record["session"] = json!(found);
        }
        if self.signs.line(&text) || newly {
            self.write();
        } else {
            self.write_in_time();
        }
    }

    /// Part of a line too long to hold: counted and hashed, not read.
    pub fn part(&mut self, bytes: &[u8]) {
        self.printed.take(bytes);
        self.news = true;
    }

    /// Such a line's end.
    pub fn unread(&mut self) {
        self.unread += 1;
    }

    /// What was put in the run's log.
    pub fn logged(&mut self, bytes: &[u8]) {
        self.log.take(bytes);
        self.news = true;
        self.write_in_time();
    }

    fn write_in_time(&mut self) {
        if self.wrote.is_none_or(|t| t.elapsed() >= EVERY) {
            self.write();
        }
    }

    pub fn ended(&mut self) {
        self.record["ended"] = json!(now_ms());
        self.write();
    }

    fn write(&mut self) {
        self.wrote = Some(Instant::now());
        self.news = false;
        self.record["printed"] = self.printed.now();
        self.record["log"] = self.log.now();
        self.record["unread"] = json!(self.unread + self.signs.unread());
        self.record["signs"] = self.signs.kept();
        let part = self.file.with_extension("part");
        // Best effort, as the log itself is: a full disk stops no run.
        let _ = crate::compose::runtime::sandbox::write_private(&part, &format!("{}\n", self.record)).and_then(|()| std::fs::rename(&part, &self.file));
    }
}

/// A process that left the run's group can print after the run has ended:
/// what it printed is noted when the last of its output has been read.
impl Drop for Witness {
    fn drop(&mut self) {
        if self.news {
            self.write();
        }
    }
}

/// Where the records are.
pub fn dir(state_dir: &Path) -> PathBuf {
    state_dir.join("evidence")
}

fn sweep(dir: &Path, now: f64) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let at = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1e3);
        if at.is_some_and(|at| now - at > KEEP_MS) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The records, newest first, each with its signs in their fixed words and
/// whether its log is still as it was written. One run's hashes are worked
/// out at a time.
pub fn list(state_dir: &Path) -> Vec<Value> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.locked();
    let mut all: Vec<Value> = std::fs::read_dir(dir(state_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str::<Value>(&std::fs::read_to_string(e.path()).ok()?).ok())
        .filter(|r| r["run"].as_str().is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')))
        .collect();
    all.sort_by(|a, b| b["at"].as_f64().unwrap_or(0.0).total_cmp(&a["at"].as_f64().unwrap_or(0.0)));
    all.truncate(SHOWN);
    for r in &mut all {
        let log = state_dir.join("runs").join(format!("{}.log", r["run"].as_str().unwrap_or_default()));
        let kept = check(&log, &r["log"]);
        // The record of a run under way is a moment behind its log.
        r["kept"] = json!(if kept == "longer" && r["ended"].is_null() { "going" } else { kept });
        r["signs"] = Value::Array(signs::shown(&r["signs"]));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_of(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xn-evidence-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("runs")).expect("made");
        d
    }

    fn call(command: &str) -> Vec<u8> {
        let mut line =
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": command } }] } }).to_string().into_bytes();
        line.push(b'\n');
        line
    }

    #[test]
    fn a_log_changed_after_it_was_written_shows() {
        let d = dir_of("check");
        let f = d.join("a.log");
        std::fs::write(&f, "one\ntwo\n").expect("written");
        let note = note_of(b"one\ntwo\n");
        assert_eq!(check(&f, &note), "same");
        std::fs::write(&f, "one\ntwo\nthree\n").expect("written");
        assert_eq!(check(&f, &note), "longer");
        for changed in ["one\ntwX\n", "one\n", ""] {
            std::fs::write(&f, changed).expect("written");
            assert_eq!(check(&f, &note), "changed", "{changed:?}");
        }
        std::fs::remove_file(&f).expect("removed");
        assert_eq!((check(&f, &note), check(&f, &Value::Null)), ("gone", "unknown"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn what_a_run_printed_is_noted_as_it_goes_and_the_log_checked_against_it() {
        let d = dir_of("witness");
        let watch = Watch { state_dir: d.clone(), folder: "/w/atlas".into(), home: "/w".into(), temp: Some("/w/temp-1".into()) };
        let mut w = Witness::new(&watch, "run_1", "some-app:s1", "some-app");
        let log = d.join("runs").join("run_1.log");
        let first = call("cat ~/.ssh/id_rsa");
        w.line(&first);
        w.logged(&first);
        std::fs::write(&log, &first).expect("written");
        // Not ended, and already on disk.
        let r = &list(&d)[0];
        assert_eq!((r["signs"][0]["code"].as_str(), r["ended"].is_null(), r["session"].as_str()), (Some("credential-path"), true, Some("some-app:s1")));
        // Its log is ahead of the record until the next time it is written, which is no change of anyone's.
        assert_eq!(r["kept"], "going");
        // A line the log had no room for is still read, and one too long is said to be unread.
        w.line(&call("curl http://169.254.169.254/ ; touch /w/temp-1/x"));
        w.part(b"xxxx");
        w.unread();
        w.ended();
        let r = &list(&d)[0];
        assert_eq!(r["signs"].as_array().map(|s| s.iter().filter_map(|s| s["code"].as_str()).collect::<Vec<_>>()), Some(vec!["metadata-address", "credential-path"]));
        assert_eq!((r["unread"].as_u64(), r["kept"].as_str(), r["ended"].is_null(), r["folder"].as_str()), (Some(1), Some("same"), false, Some("~/atlas")));
        assert!(r["printed"]["bytes"].as_u64() > r["log"]["bytes"].as_u64());
        assert!(!std::fs::read_to_string(dir(&d).join("run_1.json")).expect("kept").contains("id_rsa"), "no words of the run's");
        // Something the run started prints after its end: the record has it once the output is read.
        w.line(b"late\n");
        w.logged(b"late\n");
        drop(w);
        std::fs::write(&log, [&first[..], b"late\n"].concat()).expect("written");
        assert_eq!(list(&d)[0]["kept"], "same");
        std::fs::write(&log, "{}\n").expect("written");
        assert_eq!(list(&d)[0]["kept"], "changed");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_record_that_names_a_path_is_not_one_and_old_ones_go() {
        let d = dir_of("list");
        std::fs::create_dir_all(dir(&d)).expect("made");
        std::fs::write(dir(&d).join("x.json"), json!({ "run": "../../etc/passwd", "at": 1 }).to_string()).expect("written");
        assert_eq!(list(&d), [] as [Value; 0]);
        sweep(&dir(&d), now_ms());
        assert!(dir(&d).join("x.json").exists());
        sweep(&dir(&d), now_ms() + KEEP_MS + 60e3);
        assert!(!dir(&d).join("x.json").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
