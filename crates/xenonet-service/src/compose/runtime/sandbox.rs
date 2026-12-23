//! Sandboxed runs: a run held to its app's own sandbox (Claude Code's,
//! Codex's), which XenoNet drives and doesn't replace. What the app can do
//! is its adapter's (`SandboxWays`); here are the files a run is given, the
//! environment it runs with, and what is kept of a sandboxed session so a
//! turn resumed for it later, or a copy forked from it, is sandboxed too:
//! a record is written before the run starts (no record, no run), renewed
//! by every turn, written for a copy when its stream names it, and not
//! swept by age; a session started for anyone but the person that has none
//! is refused, never run bare. That session is also marked in the store
//! ("confined: vendor, for whom") before its run, for as long as it exists,
//! so deleting its record file, or a store that can't be read, refuses its
//! turns rather than running them bare.
//!
//! A sandboxed run's environment is the one an ACP agent gets
//! (`xenonet_acp::agent_env`): the service's without XenoNet's own
//! variables, session marks and anything named for a secret, plus the
//! sign-in the app's runs use. Its settings are private, in the runs
//! folder; a Claude Code turn also has a private temp folder of its own
//! under `/tmp`, removed when the turn ends.

use crate::compose::runtime::Runtime;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use xenonet_adapter::delivery::{Plan, SandboxFiles};
use xenonet_engine::delivery::{apps, starts};

/// The most records kept. A record is kept as long as its session might be
/// resumed, so none goes by age: past this many, the ones longest unused go.
const MAX_KEPT: usize = 5000;

/// What a sandboxed session was started with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub folder: String,
    pub domains: Vec<String>,
    /// Who the run was started for when it isn't the person's own ("a
    /// session on contractor-vm", "an intent"): the store keeps it as a
    /// mark that outlives the record's file.
    pub for_others: Option<String>,
}

/// The store's key for a confined session's mark, in its settings.
fn mark_key(session: &str) -> String {
    format!("confined:{session}")
}

/// Marks `session` in the store as confined at the vendor level, for `who`.
/// A mark is never taken back: the session may be resumed as long as it
/// exists.
fn mark(w: &Runtime, session: &str, who: &str) -> Result<(), String> {
    let v = json!({ "level": "vendor", "for": who, "at": xenonet_net::node::now_ms() });
    w.store
        .0
        .db()
        .set_setting(&mark_key(session), Some(&v))
        .map_err(|e| format!("the sandbox of {session} couldn't be kept in the store ({}), and a session that can't be held to its sandbox later isn't started", e.message))
}

/// Marks `session` in the store as a run that happened in a cell. A mark is
/// never taken back: what a cell wrote about its own session is not trusted
/// on this machine, so the session is never resumed, copied, woken or
/// messaged here.
pub fn mark_cell(w: &Runtime, session: &str) -> Result<(), String> {
    let v = json!({ "level": "cell", "for": "you, in a cell", "at": xenonet_net::node::now_ms() });
    w.store
        .0
        .db()
        .set_setting(&mark_key(session), Some(&v))
        .map_err(|e| format!("that run's mark couldn't be kept in the store ({}), and a cell run that can't be held to its cell later isn't started", e.message))
}

/// Why no turn is run for `session`, when it ran in a cell (or is a copy of
/// one that did); Ok when it didn't, and Err too when the store can't say.
pub fn refuse_cell(w: &Runtime, session: &str) -> Result<(), String> {
    let root = crate::compose::runtime::starts::fork_root(w, session);
    for s in std::iter::once(session).chain(root.as_deref()) {
        let v = w.store.0.db().setting(&mark_key(s)).map_err(|e| format!("whether that session ran in a cell can't be read ({}), so no turn is run for it", e.message))?;
        if v["level"] == "cell" {
            return Err("that run happened in a cell, where what was written about the session is not trusted on this machine, so it is never resumed, copied, woken or messaged here: start a new cell run with what you want next".into());
        }
    }
    Ok(())
}

/// Who `session` was started for, if the store marks it as confined for
/// anyone but the person; Err when the store can't say.
pub fn confined_for(w: &Runtime, session: &str) -> Result<Option<String>, String> {
    let v = w.store.0.db().setting(&mark_key(session)).map_err(|e| e.message)?;
    Ok((!v.is_null()).then(|| v["for"].as_str().unwrap_or("someone else").to_string()))
}

/// Whether `session` runs confined at vendor level: a sandbox record (its
/// own or its original's) or a vendor mark in the store, in an app whose
/// sandbox keeps the rest of the disk out of what a run reads (Codex's
/// doesn't, so its sandboxed runs are not confined in this sense). A run in
/// a cell, one whose cell mark can't be read, one in an app with no sandbox
/// and one with no trace are not: this fails closed, since a network not
/// shown everything reaches only confined sessions.
pub fn is_confined(w: &Runtime, session: &str) -> bool {
    // A cell's mark first: such a session is never messaged here.
    if refuse_cell(w, session).is_err() {
        return false;
    }
    let keeps_disk_out = session.split_once(':').and_then(|(app, _)| apps::of(app)).and_then(|a| a.sandbox).is_some_and(|s| !s.reads_whole_disk);
    if !keeps_disk_out {
        return false;
    }
    let root = crate::compose::runtime::starts::fork_root(w, session);
    if of(w, session).is_some() {
        return true;
    }
    std::iter::once(session).chain(root.as_deref()).any(|s| w.store.0.db().setting(&mark_key(s)).is_ok_and(|v| v["level"] == "vendor"))
}

fn dir(w: &Runtime) -> PathBuf {
    Path::new(&w.setup.state_dir).join("sandboxed")
}

fn name(session: &str) -> String {
    let safe: String = session.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    format!("{safe}.json")
}

/// Keeps `session` as sandboxed, or says why it couldn't: a run whose
/// record can't be kept isn't made, since a turn for it later would run
/// without the sandbox. Keeping it again renews it, so a session in use
/// never ages out.
pub fn keep(w: &Runtime, session: &str, r: &Record) -> Result<(), String> {
    // The store's mark first: no mark, no record, no run.
    if let Some(who) = &r.for_others {
        mark(w, session, who)?;
    }
    let d = dir(w);
    let text = json!({ "folder": r.folder, "domains": r.domains, "for": r.for_others }).to_string();
    let file = d.join(name(session));
    let part = d.join(format!("{}.part", name(session)));
    write_private(&part, &text).and_then(|()| std::fs::rename(&part, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("the sandbox of {session} couldn't be kept ({e}), and a session that can't be held to its sandbox later isn't started")
    })?;
    trim(&d, MAX_KEPT);
    Ok(())
}

/// Marks, once, each record kept before the store marked who a session was
/// for: such a record has no `for` field at all (a person's own says `null`).
/// It is read as a start that wasn't the person's, the narrowest reading, so
/// a session that has one can never be resumed bare; the record is then
/// rewritten with the field, so this is done once. How many were marked.
pub fn backfill_marks(w: &Runtime) -> usize {
    let d = dir(w);
    let Ok(entries) = std::fs::read_dir(&d) else { return 0 };
    let mut done = 0;
    for e in entries.flatten() {
        let file = e.path();
        let Some(stem) = file.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")).map(str::to_string) else { continue };
        let Some(v) = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        if v.get("for").is_some() {
            continue;
        }
        // A file is named for its session with ':' made '_' (`name`).
        let Some(session) = stem.split_once('_').map(|(app, id)| format!("{app}:{id}")).filter(|s| name(s) == format!("{stem}.json")) else { continue };
        let who = "someone else (the sandbox was kept before XenoNet marked who a session was for)";
        let record = Record {
            folder: v["folder"].as_str().unwrap_or_default().to_string(),
            domains: v["domains"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            for_others: Some(who.to_string()),
        };
        match keep(w, &session, &record) {
            Ok(()) => done += 1,
            Err(why) => w.log("warn", "sandbox.backfill", &format!("{session}'s sandbox couldn't be marked yet: {why}")),
        }
    }
    done
}

fn read(w: &Runtime, session: &str) -> Option<Record> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(dir(w).join(name(session))).ok()?).ok()?;
    Some(Record {
        folder: v["folder"].as_str()?.to_string(),
        domains: v["domains"].as_array()?.iter().filter_map(|d| d.as_str().map(str::to_string)).collect(),
        for_others: v["for"].as_str().map(str::to_string),
    })
}

/// The sandbox `session` was started with, or the one of the session it is
/// a copy of.
pub fn of(w: &Runtime, session: &str) -> Option<Record> {
    read(w, session).or_else(|| crate::compose::runtime::starts::fork_root(w, session).and_then(|root| read(w, &root)))
}

/// A copy named by a turn forked from a sandboxed session is kept as
/// sandboxed in its own right, so it stays so after a restart forgets whose
/// copy it is.
pub fn fork_named(w: &Runtime, child: &str, parent: &Record) -> Result<(), String> {
    keep(w, child, parent)
}

/// The sandbox a turn for `session` runs in, with its record renewed; or
/// why no turn is run for it. None is for a session XenoNet never started
/// confined. A session XenoNet started for anyone but the person (the store
/// marks it, and keeps the mark as long as the session exists) with no
/// readable record is refused, never run bare, and so is one whose record
/// or mark can't be read.
pub fn for_turn(w: &Runtime, session: &str) -> Result<Option<Record>, String> {
    refuse_cell(w, session)?;
    let root = crate::compose::runtime::starts::fork_root(w, session);
    let stored = |s: &str| dir(w).join(name(s)).exists();
    let rec = of(w, session);
    // The sessions whose marks count: this one, and the one it is a copy of.
    let marks: Vec<Result<Option<String>, String>> = std::iter::once(session).chain(root.as_deref()).map(|s| confined_for(w, s)).collect();
    let delegated = std::iter::once(session).chain(root.as_deref()).any(|s| crate::compose::runtime::starts::delegated(w, s).is_some());
    let record_file = stored(session) || root.as_deref().is_some_and(stored);
    let rec = verdict(rec, record_file, &marks, delegated)?;
    if let Some(rec) = &rec {
        keep(w, session, rec).map_err(|e| format!("that session's sandbox couldn't be renewed, so no turn is run for it: {e}"))?;
    }
    Ok(rec)
}

/// What a turn may do given what is known of its session: its record (if
/// one reads), whether a record file is there at all, the store's marks
/// (this session's and its original's) and whether it was started under a
/// delegation. A read that failed is a refusal, never "not confined".
fn verdict(rec: Option<Record>, record_file: bool, marks: &[Result<Option<String>, String>], delegated: bool) -> Result<Option<Record>, String> {
    if let Some(e) = marks.iter().find_map(|m| m.as_ref().err()) {
        return Err(format!("whether that session was started confined can't be read ({e}), so no turn is run for it"));
    }
    if let Some(rec) = rec {
        return Ok(Some(rec));
    }
    if record_file {
        return Err("that session was started sandboxed and its sandbox can't be read, so no turn is run for it".into());
    }
    if let Some(who) = marks.iter().flatten().flatten().next() {
        return Err(format!("that session was started for {who}, in a sandbox XenoNet has no record of now, so no turn is run for it"));
    }
    if delegated {
        return Err("that session was started for someone else, in a sandbox XenoNet has no record of now, so no turn is run for it".into());
    }
    Ok(None)
}

/// Lets go of the records past `max`, the longest unused first.
fn trim(d: &Path, max: usize) {
    let Ok(entries) = std::fs::read_dir(d) else { return };
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = entries.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if all.len() <= max {
        return;
    }
    all.sort();
    for (_, f) in &all[..all.len() - max] {
        let _ = std::fs::remove_file(f);
    }
}

pub(crate) fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    std::io::Write::write_all(&mut o.open(file)?, text.as_bytes())
}

/// A turn of a sandboxed run: its arguments, the app's words of what it may
/// reach, and what its environment holds beyond `env`'s.
#[derive(Debug)]
pub struct Turn {
    pub args: Vec<String>,
    pub words: String,
    pub env: Vec<(String, String)>,
    /// The temp folder made for it, which goes when this is dropped: when
    /// the turn has ended, or when it never starts.
    pub temp: Option<OwnTemp>,
}

/// The files outside the names the sandbox knows that a run for others is
/// held from writing: what the folder's instruction files import.
pub fn imports_for(w: &Runtime, rec: &Record) -> Vec<String> {
    if rec.for_others.is_some() {
        crate::compose::runtime::instructions::import_paths(&rec.folder, &w.setup.home)
    } else {
        Vec::new()
    }
}

/// The arguments of a turn of `app` in a sandboxed run `run`, made to run
/// in its sandbox, with the files it is given written; or why it can't be.
/// `imports` are what `imports_for` gave for the record.
pub fn turn(w: &Runtime, app: &str, rec: &Record, imports: &[String], run: &str, args: Vec<String>) -> Result<Turn, String> {
    let ways = apps::of(app).and_then(|x| x.sandbox).ok_or_else(|| format!("{app} has no sandbox XenoNet can drive"))?;
    let port = w.setup.port.to_string();
    let bin = crate::compose::connect::bin(&w.setup);
    let reads = git_config_files(Path::new(&w.setup.home));
    // A record kept before XenoNet refused a domain (an address, a metadata
    // service) still names it: the session goes on without that one.
    let (domains, not_now): (Vec<String>, Vec<String>) = rec.domains.iter().cloned().partition(|d| starts::allowed_domains(std::slice::from_ref(d)).is_ok());
    if !not_now.is_empty() {
        w.log("warn", "sandbox.domains", &format!("{run} was let reach {}, which no sandboxed run is now, so it goes without", not_now.join(", ")));
    }
    let given = Plan { folder: &rec.folder, home: &w.setup.home, domains: &domains, port: &port, bin: &bin, temp: None, reads: &reads, guarded: rec.for_others.is_some(), imports };
    if let Some(why) = (ways.unavailable)(&given, cfg!(windows)) {
        return Err(why);
    }
    // The sandbox matches its rules against real paths (macOS's `/tmp` is
    // `/private/tmp`, a folder may be reached through a link), and reads a
    // `*`, `?`, `[` or `{` in a path as a pattern.
    let real = std::fs::canonicalize(&rec.folder).map_err(|e| format!("{} can't be found for a sandboxed run: {e}", rec.folder))?.to_string_lossy().into_owned();
    if real.contains(['*', '?', '[', ']', '{', '}']) {
        return Err(format!("{real} has a character the sandbox reads as a pattern (* ? [ ] {{ }}), so a sandboxed run isn't made there"));
    }
    let unmade = Plan { folder: &real, ..given };
    // Looked for on every turn too: a remote may have been added since.
    if rec.for_others.is_some() {
        if let Some(why) = crate::compose::runtime::gitsecrets::refusal(Path::new(&real), &reads, &w.setup.home) {
            return Err(why);
        }
    }
    // Claude Code loads the folder's own skills, agents and commands
    // whatever settings sources it is given, and their hooks run outside its
    // sandbox: looked for on every turn, since the folder may have changed
    // since the last.
    if app == "claude" {
        if let Some(why) = starts::project_hooks(Path::new(&rec.folder)) {
            return Err(why);
        }
    }
    // The run's own temp folder, made before its settings, which let it
    // read that folder and no other run's.
    let temp = match ways.temp_var {
        Some(_) => Some(own_temp(&temp_root(), run)?),
        None => None,
    };
    let plan = Plan { temp: temp.as_ref().map(OwnTemp::path), ..unmade };
    let runs = Path::new(&w.setup.state_dir).join("runs");
    let (settings, mcp) = (runs.join(format!("{run}.settings.json")), runs.join(format!("{run}.mcp.json")));
    if let Some(files) = ways.files {
        let listen =
            w.router.resume.as_ref().and_then(|r| r.settings.as_deref()).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let server = xenonet_engine::delivery::setup::mcp_server_name(f64::from(w.setup.port));
        let (s, m) = files(&plan, listen.as_ref(), &server);
        let pretty = |v: &Value| format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default());
        write_private(&settings, &pretty(&s)).and_then(|()| write_private(&mcp, &pretty(&m))).map_err(|e| format!("the sandbox's settings couldn't be written: {e}"))?;
        sweep_runs(&runs, 2.0 * 24.0 * 3600e3);
    }
    let (settings, mcp) = (settings.to_string_lossy().into_owned(), mcp.to_string_lossy().into_owned());
    let server = xenonet_engine::delivery::setup::mcp_server_name(f64::from(w.setup.port));
    let args = starts::sandboxed(app, &SandboxFiles { plan, settings: &settings, mcp: &mcp, server: &server, not_own: rec.for_others.is_some() }, args)?;
    let mut env = match (ways.temp_var, &temp) {
        (Some(var), Some(dir)) => vec![(var.to_string(), dir.path().to_string())],
        _ => Vec::new(),
    };
    env.extend(git_guard());
    let words = (ways.words)(&plan);
    Ok(Turn { args, words, env, temp })
}

/// What a turn of a sandboxed run is watched for as it prints
/// (evidence.rs): its folder and its temp folder, which it may write.
pub fn watch(w: &Runtime, rec: &Record, temp: Option<&OwnTemp>) -> crate::evidence::Watch {
    crate::evidence::Watch { state_dir: PathBuf::from(&w.setup.state_dir), folder: rec.folder.clone(), home: w.setup.home.clone(), temp: temp.map(|t| t.path().to_owned()) }
}

/// The temp folders of runs are named so.
const TEMP_PREFIX: &str = "xenonet-run-";

/// Where the runs' temp folders are made: `/tmp`, since Claude Code's
/// sandbox gives a command the temp folder it was told of only when that is
/// under `/tmp`, and otherwise the shared one (seen on 2.1.327 on macOS,
/// where the system's own temp folder is under `/var/folders`).
fn temp_root() -> PathBuf {
    if cfg!(unix) {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// What git is told in a sandboxed run's environment, which comes before
/// any config file: no fsmonitor command and no hooks, and a folder isn't
/// taken for a bare repository unless named. Claude Code's own git calls
/// run outside its sandbox, so a config a command of the run managed to
/// plant can't make them run anything.
pub(crate) fn git_guard() -> Vec<(String, String)> {
    let set = [("core.fsmonitor", "false"), ("core.hooksPath", "/dev/null"), ("safe.bareRepository", "explicit")];
    let mut env = vec![("GIT_CONFIG_COUNT".to_string(), set.len().to_string())];
    for (i, (k, v)) in set.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{i}"), (*k).to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{i}"), (*v).to_string()));
    }
    env
}

/// The person's own git config files, which git in a sandboxed run reads
/// though they are in the home folder the run can't otherwise read: git
/// stops on a config file, or a file one includes, that it can't read.
/// `~/.gitconfig` and git's own folder in `~/.config`, and what they
/// include (`[include]` and every `[includeIf]`, whatever its condition,
/// since which applies depends on the folder), each by the path git is
/// given and by its real path, as the sandbox matches real paths.
fn git_config_files(home: &Path) -> Vec<String> {
    let mut todo: Vec<PathBuf> = vec![home.join(".gitconfig")];
    todo.extend(["config", "ignore", "attributes"].map(|f| home.join(".config/git").join(f)));
    let mut out: Vec<String> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    while let Some(file) = todo.pop() {
        // Each file once, so a config that includes itself ends, and no
        // more than git itself would follow.
        if seen.contains(&file) || seen.len() >= 64 {
            continue;
        }
        seen.push(file.clone());
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for p in [Some(file.clone()), std::fs::canonicalize(&file).ok()].into_iter().flatten() {
            let p = p.to_string_lossy().into_owned();
            if !out.contains(&p) {
                out.push(p);
            }
        }
        // A relative path is from the file's folder: by the path git was
        // given, and by its real one, since a linked config may be read
        // either way.
        let mut dirs: Vec<PathBuf> = file.parent().map(Path::to_path_buf).into_iter().collect();
        if let Some(d) = std::fs::canonicalize(&file).ok().and_then(|f| f.parent().map(Path::to_path_buf)) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        for p in included(&text) {
            match p.strip_prefix("~/") {
                Some(rest) => todo.push(home.join(rest)),
                None if Path::new(&p).is_absolute() => todo.push(PathBuf::from(p)),
                None => todo.extend(dirs.iter().map(|d| d.join(&p))),
            }
        }
    }
    out
}

/// The `path` values in a git config's `[include]` and `[includeIf …]`
/// sections, and the files `core.excludesFile` and `core.attributesFile`
/// name.
fn included(text: &str) -> Vec<String> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.trim_start_matches('[').split([']', ' ', '"']).next().unwrap_or("").to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let file = (section == "include" || section == "includeif") && key == "path" || section == "core" && (key == "excludesfile" || key == "attributesfile");
        let value = value.trim().trim_matches('"');
        if file && !value.is_empty() {
            out.push(value.to_string());
        }
    }
    out
}

/// A run's own temp folder, removed when this is dropped.
#[derive(Debug)]
pub struct OwnTemp(String);

impl OwnTemp {
    pub fn path(&self) -> &str {
        &self.0
    }
}

impl Drop for OwnTemp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A temp folder for run `run` alone, in `under`: made new (one already
/// there, or a link by its name, is refused, never reused), readable by
/// the user alone. It is outside the home folder, which a sandboxed run
/// can't read. Those of runs two days old go.
fn own_temp(under: &Path, run: &str) -> Result<OwnTemp, String> {
    sweep_temps(under, 2.0 * 24.0 * 3600e3);
    let dir = under.join(format!("{TEMP_PREFIX}{run}"));
    #[cfg(unix)]
    let b = {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700);
        b
    };
    #[cfg(not(unix))]
    let b = std::fs::DirBuilder::new();
    b.create(&dir).map_err(|e| format!("the run's temp folder couldn't be made: {e}"))?;
    Ok(OwnTemp(dir.to_string_lossy().into_owned()))
}

/// Lets go of the runs' temp folders older than `older_than_ms`. A link
/// named like one is left alone, and so is a folder of another user's,
/// since `/tmp` is everyone's.
fn sweep_temps(under: &Path, older_than_ms: f64) {
    let Ok(entries) = std::fs::read_dir(under) else { return };
    for e in entries.flatten() {
        if !e.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != xenonet_os::paths::own_uid() {
                continue;
            }
        }
        let old = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_millis() as f64 > older_than_ms);
        if meta.is_dir() && old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Lets go of the run files older than `older_than_ms`: a run's settings
/// and MCP configuration, which its turn has long read.
fn sweep_runs(d: &Path, older_than_ms: f64) {
    let Ok(entries) = std::fs::read_dir(d) else { return };
    for e in entries.flatten() {
        // A run's log is in the same folder and is kept longer, by the runner's own sweep.
        let log = e.path().extension().is_some_and(|x| x == "log");
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_millis() as f64 > older_than_ms);
        if old && !log {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// What a sandboxed run's environment holds: the service's, scrubbed as an
/// ACP agent's is. The caller adds the app's sign-in and tool timeout after
/// this (`starts::signed_env`), and nothing else.
pub fn env(w: &Runtime) -> Vec<(String, String)> {
    env_from(w.starts.environment())
}

/// A sandboxed run's environment from `vars`: without XenoNet's own
/// variables, session marks and anything named for a secret, and without
/// the ones that point at a Unix socket (`SSH_AUTH_SOCK`, `DOCKER_HOST`,
/// any name ending in `_SOCK` or `_SOCKET`), which a command in the sandbox
/// could use to reach the agent or the daemon outside it where the
/// sandbox's own filter against Unix sockets isn't there. It also holds none
/// of the variables that sign an app in some other way or point it at
/// another endpoint (each adapter's `sign_in_vars`: a base URL, a cloud
/// provider's switch, extra headers), since the run's token is sent to
/// wherever the app is pointed and must go only to the app's own service.
pub fn env_from(vars: Vec<(String, String)>) -> Vec<(String, String)> {
    let socket = |k: &str| {
        let up = k.to_ascii_uppercase();
        up == "DOCKER_HOST" || up == "CONTAINER_HOST" || up.ends_with("_SOCK") || up.ends_with("_SOCKET")
    };
    let redirects: Vec<&str> = xenonet_adapter::platforms().iter().flat_map(|p| p.sign_in_vars()).collect();
    xenonet_acp::agent_env(xenonet_engine::delivery::resume::resume_env(vars), &[]).into_iter().filter(|(k, _)| !socket(k) && !redirects.contains(&k.as_str())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[cfg(unix)]
    fn git_in_a_run_may_read_the_persons_git_config_and_what_it_includes_and_nothing_else() {
        let home = std::env::temp_dir().join(format!("xenonet-sandbox-gitconfig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("dotfiles")).unwrap();
        std::fs::create_dir_all(home.join(".config/git")).unwrap();
        std::fs::write(
            home.join("dotfiles/gitconfig"),
            "[user]\n\tname = Nova\n[includeIf \"gitdir:~/work/\"]\n\tpath = ~/.gitconfig-work\n[include]\n\tpath = \"extra.inc\"\n[alias]\n\tpath = ~/.ssh/id_ed25519\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/gitconfig"), home.join(".gitconfig")).unwrap();
        std::fs::write(home.join(".gitconfig-work"), "[core]\n\texcludesFile = ~/.gitignore-work\n[include]\n\tpath = ~/.gitconfig-work\n").unwrap();
        std::fs::write(home.join("dotfiles/extra.inc"), "[core]\n").unwrap();
        std::fs::write(home.join(".config/git/ignore"), "*.log\n").unwrap();
        std::fs::write(home.join(".gitignore-work"), "*.tmp\n").unwrap();
        let real = |p: &str| std::fs::canonicalize(home.join(p)).unwrap().to_string_lossy().into_owned();
        let got = git_config_files(&home);
        for want in
            [home.join(".gitconfig").to_string_lossy().into_owned(), real("dotfiles/gitconfig"), real(".gitconfig-work"), real("dotfiles/extra.inc"), real(".config/git/ignore")]
        {
            assert!(got.contains(&want), "{want} is readable: {got:?}");
        }
        assert!(got.contains(&real(".gitignore-work")), "and the excludes file one names: {got:?}");
        assert!(!got.iter().any(|g| g.contains(".ssh")), "a `path` outside an include section is nothing to git: {got:?}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    #[cfg(unix)]
    fn a_runs_temp_folder_is_new_private_and_never_one_already_there() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("xenonet-sandbox-temps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let made = own_temp(&d, "r1").unwrap();
        let dir = made.path().to_string();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(own_temp(&d, "r1").is_err(), "one already there is refused");
        drop(made);
        assert!(!Path::new(&dir).exists(), "it goes when the run lets go of it");
        std::os::unix::fs::symlink("/", d.join(format!("{TEMP_PREFIX}r2"))).unwrap();
        assert!(own_temp(&d, "r2").is_err(), "and so is a link by its name");
        let left = d.join(format!("{TEMP_PREFIX}r3"));
        std::fs::create_dir(&left).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        sweep_temps(&d, 10.0);
        assert!(!left.exists(), "one left behind goes once old");
        assert!(std::fs::symlink_metadata(d.join(format!("{TEMP_PREFIX}r2"))).is_ok(), "a link stays");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_sweep_of_a_runs_files_leaves_its_log() {
        let d = std::env::temp_dir().join(format!("xn-sweep-runs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["run_1.log", "a.settings.json", "a.mcp.json"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        sweep_runs(&d, 5.0);
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["run_1.log"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_sessions_name_is_a_safe_file_name() {
        assert_eq!(name("claude:0190d3e0-0000"), "claude_0190d3e0-0000.json");
        assert_eq!(name("../../x"), ".._.._x.json");
    }

    #[test]
    fn past_the_most_kept_the_longest_unused_records_go_and_none_goes_by_age() {
        let d = std::env::temp_dir().join(format!("xenonet-sandbox-trim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = std::time::SystemTime::now();
        for (n, ago) in [(1, 400u64), (2, 300), (3, 200), (4, 100)] {
            let f = d.join(format!("{n}.json"));
            std::fs::write(&f, "{}").unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(t - Duration::from_secs(ago * 24 * 3600)).unwrap();
        }
        trim(&d, 4);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4, "a record a year old is kept while there is room");
        trim(&d, 2);
        let mut left: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["3.json", "4.json"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_session_marked_confined_is_refused_without_its_record_and_when_the_store_cant_say() {
        let rec = Record { folder: "/w".into(), domains: Vec::new(), for_others: Some("a session on contractor-vm".into()) };
        let marked = Ok(Some("a session on contractor-vm".to_string()));
        let unmarked: Result<Option<String>, String> = Ok(None);
        // Positive control: with its record, it runs confined.
        assert_eq!(verdict(Some(rec.clone()), true, std::slice::from_ref(&marked), false), Ok(Some(rec.clone())));
        // Without its record, the mark refuses it, for the session or the one it is a copy of.
        let why = verdict(None, false, std::slice::from_ref(&marked), false).unwrap_err();
        assert!(why.contains("started for a session on contractor-vm"), "{why}");
        assert!(verdict(None, false, &[unmarked.clone(), marked], false).is_err());
        // A store that can't be read refuses, with or without a record, never "not confined".
        let broken: Result<Option<String>, String> = Err("the database is locked".into());
        for have in [Some(rec), None] {
            let why = verdict(have, false, std::slice::from_ref(&broken), false).unwrap_err();
            assert!(why.contains("can't be read") && why.contains("the database is locked"), "{why}");
        }
        // A record file that doesn't read, and an old delegation row, still refuse.
        assert!(verdict(None, true, std::slice::from_ref(&unmarked), false).is_err());
        assert!(verdict(None, false, std::slice::from_ref(&unmarked), true).is_err());
        // Nothing known of it: not confined, as before.
        assert_eq!(verdict(None, false, &[unmarked], false), Ok(None));
    }

    #[test]
    fn the_environment_holds_no_secret_no_session_mark_and_no_socket() {
        xenonet_platforms::install();
        let vars = |names: &[&str]| names.iter().map(|n| ((*n).to_string(), "x".to_string())).collect::<Vec<_>>();
        let given = vars(&[
            "PATH",
            "HOME",
            // The sign-in the app's runs use, which the service's own environment may hold:
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_API_KEY",
            "CLAUDECODE",
            "XENONET_PORT",
            "SSH_AUTH_SOCK",
            "DOCKER_HOST",
            "GPG_AGENT_SOCK",
            "CLAUDE_CODE_MESSAGING_SOCKET",
        ]);
        let names: Vec<String> = env_from(given).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["PATH", "HOME"], "{names:?}");
    }

    #[test]
    fn a_confined_run_keeps_nothing_that_would_send_the_runs_token_elsewhere() {
        xenonet_platforms::install();
        let given: Vec<(String, String)> =
            ["PATH", "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY", "OPENAI_BASE_URL", "HOME"]
                .iter()
                .map(|n| ((*n).to_string(), "x".to_string()))
                .collect();
        let names: Vec<String> = env_from(given).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["PATH", "HOME"], "{names:?}");
    }
}
