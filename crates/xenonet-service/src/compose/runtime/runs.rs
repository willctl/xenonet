//! The runner: headless turns of Claude Code and
//! Codex that this machine starts, for a session it resumes. What runs,
//! quoted how, and whether it may start now are xenonet-engine's
//! (`delivery::runs`); the processes, their logs in `runs/` and their
//! records, kept in the store, are here. Each run's processes are one
//! process group (Adytum's exec): a run counts until they've all ended.
//!
//! A run is held to the limits it starts with (`delivery::limits`). At its
//! time or its steps, or when it is stopped, it and all it started are ended,
//! what it started in a group of its own included (`xenonet_os::tree`), its
//! record says what ended it, and its session is kept as ended for good.

use crate::compose::runtime::platform;
use crate::evidence::{Watch, Witness};
use adytum::exec::{Command, Spawned};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_adapter::dirs::{self, CliEnv, Look, Unreadable};
use xenonet_engine::delivery::limits::{self, Ended, Limits};
use xenonet_engine::delivery::runs::{self, Run};
use xenonet_engine::delivery::starts;
use xenonet_os::process::Left;
use xenonet_os::sync::Locked;
use xenonet_store::delivery::RunRow;
use xenonet_store::Db;
use xenonet_text::time::now_ms;

/// The disk as it is.
struct Disk;

impl Look for Disk {
    fn exists(&mut self, p: &str) -> bool {
        Path::new(p).exists()
    }
    fn readdir(&mut self, p: &str) -> Result<Vec<String>, Unreadable> {
        let names = std::fs::read_dir(p).map_err(|_| Unreadable)?;
        let mut out: Vec<String> = names.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned())).collect();
        out.sort();
        Ok(out)
    }
    fn mtime(&mut self, p: &str) -> f64 {
        std::fs::metadata(p).ok().and_then(|m| xenonet_os::fs::mtime_ms_of(&m).ok()).unwrap_or(f64::NAN)
    }
}

/// What this process's environment says of the CLIs.
fn cli_env() -> CliEnv {
    let var = |k: &str| std::env::var(k).ok();
    CliEnv {
        path: var("PATH").unwrap_or_default(),
        pathext: var("PATHEXT"),
        claude_bin: var("XENONET_CLAUDE_BIN"),
        codex_bin: var("XENONET_CODEX_BIN"),
        dirs: dirs::Env {
            claude_desktop_dir: var("XENONET_CLAUDE_DESKTOP_DIR"),
            local_app_data: var("LOCALAPPDATA"),
            app_data: var("APPDATA"),
            xdg_config_home: var("XDG_CONFIG_HOME"),
        },
    }
}

/// How an app is started as an ACP agent here, as its adapter finds it on
/// this process's PATH or where its installer puts it under `home`.
pub(crate) fn acp_command(app: &dyn xenonet_adapter::Platform, home: &str) -> Option<xenonet_adapter::AcpCommand> {
    app.acp(&cli_env(), platform(), home, &mut Disk, &mut xenonet_os::paths::can_run)
}

/// Opens a file only you can read: made with mode 0600 on unix, so it's
/// never readable by others, not even for a moment.
fn private(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o
}

/// A run's log, in whole lines: the first `LOG_MAX` of what it prints, then
/// a line that says so, then its ending. How a turn ended, what the session
/// said last and what it was denied are read from this log, and they come
/// last. So past the limit the newest lines are held (`TAIL_MAX` of them)
/// and written when the run ends, or as soon as a line says a turn did,
/// since a session can listen on for long after one.
struct Log {
    file: std::fs::File,
    app: String,
    /// Bytes written, and whether the limit was reached.
    written: usize,
    full: bool,
    /// Past the limit: the newest lines, not written yet, and their size.
    tail: VecDeque<Vec<u8>>,
    held: usize,
    /// For a confined run: what is noted of all it prints (evidence.rs).
    witness: Option<Witness>,
}

/// What a log says where it leaves lines out: an event of XenoNet's own, so
/// it is never read as words of the run.
const LEFT_OUT: &[u8] = b"{\"type\":\"xenonet\",\"note\":\"XenoNet keeps the first 1 MB of a run's output, and the end of each turn past it\"}\n";

impl Log {
    fn open(path: &Path, app: &str, witness: Option<Witness>) -> Option<Log> {
        std::fs::create_dir_all(path.parent()?).ok()?;
        let file = private(std::fs::OpenOptions::new().create(true).append(true)).open(path).ok()?;
        Some(Log { file, app: app.to_string(), written: 0, full: false, tail: VecDeque::new(), held: 0, witness })
    }

    fn put(&mut self, bytes: &[u8]) {
        self.written += bytes.len();
        let _ = self.file.write_all(bytes);
        if let Some(w) = &mut self.witness {
            w.logged(bytes);
        }
    }

    /// The limit is reached: said once, and lines are held from then on.
    fn fill(&mut self) {
        if !self.full {
            self.full = true;
            self.put(LEFT_OUT);
        }
    }

    /// One whole line, its line break included.
    fn line(&mut self, line: Vec<u8>) {
        if let Some(w) = &mut self.witness {
            w.line(&line);
        }
        if !self.full && self.written + line.len() <= runs::LOG_MAX {
            return self.put(&line);
        }
        self.fill();
        self.held += line.len();
        let text = String::from_utf8_lossy(&line);
        let ends = starts::finish(&self.app, &text).is_some();
        // That the session told someone itself is part of how its turn ended.
        let told = starts::reported(&self.app, &text);
        self.tail.push_back(line);
        if (ends || told) && self.written < runs::LOG_MAX + runs::ENDS_MAX {
            return self.flush();
        }
        while self.held > runs::TAIL_MAX && self.tail.len() > 1 {
            self.held -= self.tail.pop_front().map_or(0, |l| l.len());
        }
    }

    /// Writes the lines held, in one write, so a reader has them together.
    fn flush(&mut self) {
        self.held = 0;
        let lines = std::mem::take(&mut self.tail).into_iter().flatten().collect::<Vec<u8>>();
        self.put(&lines);
    }
}

/// The steps a run has taken, as its output shows them.
struct Steps {
    ways: Option<xenonet_adapter::delivery::StepWays>,
    /// The app's own ids of the steps so far, which are only counted.
    seen: Mutex<HashSet<String>>,
    /// The app said it ended the turn at the limit it was given.
    reached: std::sync::atomic::AtomicBool,
}

impl Steps {
    fn of(app: &str) -> Steps {
        Steps { ways: xenonet_engine::delivery::apps::of(app).and_then(|w| w.steps), seen: Mutex::default(), reached: false.into() }
    }

    fn line(&self, line: &[u8]) {
        let Some(ways) = self.ways else { return };
        let line = String::from_utf8_lossy(line);
        if (ways.reached)(&line) {
            self.reached.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if let Some(step) = (ways.step)(&line) {
            self.seen.locked().insert(step);
        }
    }

    /// A line too long to read. Where nothing but this count holds the run it
    /// counts as a step, or a run whose every command prints that much would
    /// take none. An app with a limit of its own is held by that.
    fn unread(&self) {
        if self.ways.is_some_and(|w| w.args.is_none()) {
            let mut seen = self.seen.locked();
            let n = seen.len();
            seen.insert(format!("a line too long to read, after {n}"));
        }
    }

    /// Whether it took more than it may: the one past the last has begun.
    fn over(&self, limits: Limits) -> bool {
        self.seen.locked().len() > limits.steps as usize
    }

    fn reached(&self) -> bool {
        self.reached.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Reads one of a run's outputs into its log to the end, so the run never
/// waits on a full pipe, and counts its steps. A line too long for the log is
/// read and let go. `done` is dropped once it has all been read.
fn drain(mut from: impl Read + Send + 'static, log: Option<Arc<Mutex<Log>>>, steps: Arc<Steps>, done: Sender<()>) {
    std::thread::spawn(move || {
        let _done = done;
        let mut buf = [0u8; 8192];
        // The line being read, and whether it's one to let go.
        let (mut line, mut long) = (Vec::new(), false);
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            for part in buf[..n].split_inclusive(|b| *b == b'\n') {
                if !long {
                    line.extend_from_slice(part);
                    long = line.len() > runs::LOG_MAX;
                    if long {
                        steps.unread();
                        let let_go = std::mem::take(&mut line);
                        if let Some(log) = &log {
                            let mut log = log.locked();
                            log.fill();
                            if let Some(w) = &mut log.witness {
                                w.part(&let_go);
                                w.unread();
                            }
                        }
                    }
                } else if let Some(log) = &log {
                    if let Some(w) = &mut log.locked().witness {
                        w.part(part);
                    }
                }
                if part.ends_with(b"\n") && !std::mem::take(&mut long) {
                    let line = std::mem::take(&mut line);
                    steps.line(&line);
                    if let Some(log) = &log {
                        log.locked().line(line);
                    }
                }
            }
        }
        steps.line(&line);
        if let (Some(log), false) = (log, line.is_empty()) {
            line.push(b'\n');
            log.locked().line(line);
        }
    });
}

/// The command for `how`: its arguments as given, or on Windows (where a
/// command line is one string) as written.
#[cfg(windows)]
fn command(how: &runs::Launch) -> Command {
    let cmd = Command::new(&how.program);
    // Adytum's Spawned starts it with no window (CREATE_NO_WINDOW, 0x0800_0000).
    if how.verbatim {
        how.args.iter().fold(cmd, Command::raw_arg)
    } else {
        cmd.args(&how.args)
    }
}

// Only Windows has a command line to pass as written.
#[cfg(not(windows))]
fn command(how: &runs::Launch) -> Command {
    Command::new(&how.program).args(&how.args)
    // Never built on Windows, where Spawned adds CREATE_NO_WINDOW (no_window).
}

/// One turn: of `app`'s CLI for `key` (the session it's for), with `args`,
/// in `cwd`, with `env` alone and `text` on its standard input.
pub struct Turn<'a> {
    pub key: &'a str,
    pub app: &'a str,
    pub args: &'a [String],
    pub cwd: &'a str,
    pub env: &'a [(String, String)],
    pub text: String,
    /// The run's sign-in, for an app that takes it on a descriptor (unix:
    /// Claude Code's CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR, which `env`
    /// then names as 3). It is written into a pipe the run gets the read end
    /// of, so it is in no environment a command could read.
    pub sign_in: Option<&'a str>,
    /// A folder made for this turn alone (a sandboxed run's temp folder),
    /// removed once the turn and everything it started have ended, or when
    /// it doesn't start.
    pub temp: Option<crate::compose::runtime::sandbox::OwnTemp>,
    /// What it is held to (`starts::run_turn` reads the person's).
    pub limits: Limits,
    /// For a confined run: what it is watched for as it prints.
    pub watch: Option<Watch>,
}

/// The descriptor number a run reads its sign-in from.
pub const SIGN_IN_FD: i32 = 3;

/// A run in its process group: Adytum's exec, or on unix one that was given
/// a descriptor, which Adytum's exec can't do.
enum Proc {
    Group(Spawned),
    #[cfg(unix)]
    Held(xenonet_os::process::Held),
}

impl Proc {
    fn pid(&self) -> u32 {
        match self {
            Proc::Group(s) => s.pid(),
            #[cfg(unix)]
            Proc::Held(h) => h.pid(),
        }
    }

    fn stdin(&mut self) -> Option<std::process::ChildStdin> {
        match self {
            Proc::Group(s) => s.stdin.take(),
            #[cfg(unix)]
            Proc::Held(h) => h.stdin.take(),
        }
    }

    fn stdout(&mut self) -> Option<std::process::ChildStdout> {
        match self {
            Proc::Group(s) => s.stdout.take(),
            #[cfg(unix)]
            Proc::Held(h) => h.stdout.take(),
        }
    }

    fn stderr(&mut self) -> Option<std::process::ChildStderr> {
        match self {
            Proc::Group(s) => s.stderr.take(),
            #[cfg(unix)]
            Proc::Held(h) => h.stderr.take(),
        }
    }

    #[cfg(not(windows))]
    fn group_running(&self) -> bool {
        match self {
            Proc::Group(s) => s.group_running(),
            #[cfg(unix)]
            Proc::Held(h) => h.group_running(),
        }
    }

    /// How it ended (its code, whether the deadline stopped it), once it has.
    fn try_wait(&mut self) -> Result<Option<(Option<i32>, bool)>, ()> {
        match self {
            Proc::Group(s) => s.try_wait().map(|e| e.map(|e| (e.code, e.timed_out))).map_err(|_| ()),
            #[cfg(unix)]
            Proc::Held(h) => h.try_wait().map(|e| e.map(|e| (e.code, e.timed_out))).map_err(|_| ()),
        }
    }

    /// Ends it and all it started. What leads a group of its own (Claude
    /// Code's commands do) is found below it, so while the child is there.
    #[cfg(not(windows))]
    fn kill_group(&mut self) {
        match self {
            Proc::Group(s) => {
                if matches!(s.try_wait(), Ok(None)) {
                    xenonet_os::tree::kill_tree(s.pid());
                }
                s.kill_group();
            }
            #[cfg(unix)]
            Proc::Held(h) => h.kill_group(),
        }
    }

    /// Windows: the child, for a job object (Adytum's exec only).
    #[cfg(windows)]
    fn child_mut(&mut self) -> &mut std::process::Child {
        match self {
            Proc::Group(s) => s.child_mut(),
        }
    }
}

/// Starts `how`: with a descriptor holding `token` on unix when there is
/// one, else through Adytum's exec.
///
/// `limit` is the run's time. The runner ends it then, with everything below
/// it; the deadline here is a little later, for the group alone, should the
/// runner's thread be held up.
fn spawn(how: &runs::Launch, cwd: &str, env: &[(String, String)], token: Option<&str>, limit: Duration) -> Result<Proc, adytum::Error> {
    let deadline = limit + Duration::from_secs(30);
    #[cfg(unix)]
    if let Some(token) = token {
        return spawn_held(how, cwd, env, token, deadline);
    }
    #[cfg(not(unix))]
    let _ = token;
    let cmd = command(how).cwd(cwd).deadline(deadline);
    let cmd = env.iter().fold(cmd, |c, (k, v)| c.env(k, v));
    Spawned::start(&cmd).map(Proc::Group)
}

/// A run that reads its sign-in from descriptor 3: a pipe whose read end
/// the run has as descriptor 3, with the token and a newline written into
/// it once the run has started, and our end closed (`Held::start`, which
/// says what is left of a window). The run has descriptors 0 to 3 and no
/// other. Made with std's command, since Adytum's exec has no way to pass a
/// descriptor and is Adytum's own repository.
#[cfg(unix)]
fn spawn_held(how: &runs::Launch, cwd: &str, env: &[(String, String)], token: &str, deadline: Duration) -> Result<Proc, adytum::Error> {
    let mut c = std::process::Command::new(&how.program);
    c.args(&how.args).env_clear().envs(env.iter().map(|(k, v)| (k, v))).current_dir(cwd);
    xenonet_os::process::Held::start(c, Some(deadline), Some(xenonet_os::process::Give { line: token, at: SIGN_IN_FD }))
        .map(Proc::Held)
        .map_err(|source| adytum::Error::Spawn { program: how.program.clone().into(), source })
}

/// The records, and the sessions whose runs this runner has under way:
/// one lock, so admitting a run and counting it are one step.
#[derive(Default)]
struct State {
    runs: Vec<Run>,
    /// Each run this runner admitted, from then until it and everything it
    /// started have ended.
    watching: Vec<String>,
    /// The runs asked to stop (by the person, or an intent cancelled or
    /// expired), by key and why, until they have.
    stopping: Vec<(String, Ended)>,
    /// The session a run turned out to be, by the run's key, for an app that
    /// names its own (`names`).
    named: HashMap<String, String>,
    /// The sessions whose last run was ended for good and couldn't be kept as
    /// such in the store.
    for_good: HashMap<String, Value>,
    /// The runs a XenoNet before this one started and never saw end, by
    /// their records' ids, until `adopt` has looked at them.
    left: Vec<String>,
}

pub struct Runner {
    /// XenoNet's state folder, where the logs go; None keeps them in
    /// memory.
    dir: Option<PathBuf>,
    /// The store the records are kept in; None keeps them in memory.
    db: Option<Arc<Db>>,
    /// When this runner was made: what was written before is an earlier
    /// XenoNet's.
    since: f64,
    state: Mutex<State>,
    /// Writes of the records, one at a time.
    saving: Mutex<()>,
}

/// A stored run, with how it was bounded (`ends`, the setting kept beside the
/// runs). One with nothing readable there has the default limits: a run left
/// by a XenoNet before there were any had that time.
fn run_of(r: RunRow, ends: &Value) -> Run {
    let kept = &ends[r.id.as_str()];
    let limits = limits::read(&kept["limits"]).unwrap_or_default();
    let ended = kept["ended"].as_str().and_then(Ended::of).or(r.timed_out.then_some(Ended::Time));
    Run { id: r.id, key: r.key, app: r.app, pid: r.pid, at: r.at, end: r.end, exit: r.exit, ms: r.ms, timed_out: r.timed_out, limits, ended }
}

fn row_of(r: &Run) -> RunRow {
    RunRow { id: r.id.clone(), key: r.key.clone(), app: r.app.clone(), pid: r.pid, at: r.at, end: r.end, exit: r.exit, ms: r.ms, timed_out: r.timed_out }
}

fn alive(pid: f64) -> bool {
    pid >= 0.0 && pid <= f64::from(u32::MAX) && xenonet_os::process::running(pid as u32, true)
}

impl Runner {
    pub fn new(dir: Option<PathBuf>, db: Option<Arc<Db>>) -> Arc<Runner> {
        let ends = db.as_ref().and_then(|d| d.setting(limits::RUNS_SETTING).ok()).unwrap_or(Value::Null);
        let runs: Vec<Run> = db.as_ref().and_then(|d| d.runs().ok()).map(|rows| rows.into_iter().map(|r| run_of(r, &ends)).collect()).unwrap_or_default();
        let left = runs.iter().filter(|r| r.end.is_none()).map(|r| r.id.clone()).collect();
        Arc::new(Runner { dir, db, since: now_ms(), state: Mutex::new(State { runs, left, ..State::default() }), saving: Mutex::new(()) })
    }

    /// Takes up the runs a XenoNet before this one left, once, when the
    /// service starts. One whose process still runs is watched from here on,
    /// so `stop` stops it and so does the end of its time. How it ends
    /// isn't known (it isn't this process's child), and what it prints from
    /// now on is lost, its steps with it, since the pipe it printed to closed with the XenoNet
    /// that started it. The others are over: each record gets its end, and
    /// the prompt files they left go.
    pub fn adopt(self: &Arc<Self>) {
        let mut going = Vec::new();
        {
            let mut s = self.state.locked();
            let left = std::mem::take(&mut s.left);
            for r in s.runs.iter_mut().filter(|r| r.end.is_none() && left.contains(&r.id)) {
                match r.pid.and_then(|pid| Left::find(pid as u32, r.at)) {
                    Some(group) => going.push((r.id.clone(), r.key.clone(), r.at, r.limits, group)),
                    None => r.end = Some(now_ms()),
                }
            }
            s.watching.extend(going.iter().map(|(_, key, ..)| key.clone()));
        }
        self.save();
        self.drop_prompts();
        for (id, key, at, limits, group) in going {
            let me = self.clone();
            std::thread::spawn(move || {
                let mut ended = None;
                while group.running() {
                    ended = me.asked_to_stop(&key).or((now_ms() - at >= limits.ms()).then_some(Ended::Time));
                    if ended.is_some() {
                        group.kill();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                me.over(&id, &key, None, ended);
            });
        }
    }

    /// Removes the prompt files an earlier XenoNet's runs were given. Each
    /// goes when its run ends, which that XenoNet didn't see; a run still
    /// going read its own as it started.
    fn drop_prompts(&self) {
        let Some(names) = self.dir.as_ref().and_then(|d| std::fs::read_dir(d.join("runs")).ok()) else { return };
        for e in names.flatten() {
            let old = e.metadata().ok().and_then(|m| xenonet_os::fs::mtime_ms_of(&m).ok()).is_some_and(|at| at < self.since);
            if old && e.path().extension().is_some_and(|x| x == "prompt") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// The run `id` is over: its record says how it ended, and its session
    /// is let go once that is saved, so whoever sees it free (a restart, the
    /// next run) reads how this one ended. A run that was ended leaves its session ended for good (`for_good`).
    fn over(&self, id: &str, key: &str, code: Option<i32>, ended: Option<Ended>) {
        let end = now_ms();
        if let Some(why) = ended {
            self.end_for_good(key, why, end);
        }
        if let Some(r) = self.state.locked().runs.iter_mut().find(|r| r.id == id) {
            r.end = Some(end);
            r.exit = code.map(f64::from);
            r.ms = Some(end - r.at);
            r.timed_out = ended == Some(Ended::Time);
            r.ended = ended;
        }
        self.save();
        // Named after its end was written above and before it was let go.
        if let (Some(session), Some(why)) = (self.release(key), ended) {
            self.keep_for_good(session, why, end);
        }
    }

    /// Why the run under way for `key` was asked to stop, if it was.
    fn asked_to_stop(&self, key: &str) -> Option<Ended> {
        self.state.locked().stopping.iter().find(|(k, _)| k == key).map(|(_, why)| *why)
    }

    /// The run for `key` turned out to be `session`'s. Its output is read a
    /// moment behind it, so it can be over by then: one that was ended leaves
    /// the session ended for good all the same.
    pub fn names(&self, key: &str, session: &str) {
        let over = {
            let mut s = self.state.locked();
            if s.watching.iter().any(|k| k == key) {
                s.named.insert(key.to_string(), session.to_string());
                None
            } else {
                s.runs.iter().rev().find(|r| r.key == key).and_then(|r| r.ended.map(|why| (why, r.end.unwrap_or(r.at))))
            }
        };
        if let Some((why, at)) = over {
            self.keep_for_good(session.to_string(), why, at);
        }
    }

    /// Keeps the session of the run for `key` as ended for good: the one it
    /// named, else the key itself where that is a session's id (a start whose
    /// app names its sessions, and a copy, have keys that aren't).
    pub(crate) fn end_for_good(&self, key: &str, why: Ended, at: f64) {
        if let Some(session) = self.session_of(key) {
            self.keep_for_good(session, why, at);
        }
    }

    fn keep_for_good(&self, session: String, why: Ended, at: f64) {
        let kept = json!({ "ended": why.as_str(), "at": xenonet_text::json::number(at) });
        let stored = self.db.as_ref().is_some_and(|db| db.set_setting(&format!("{}{session}", limits::FOR_GOOD), Some(&kept)).is_ok());
        if !stored {
            self.state.locked().for_good.insert(session, kept);
        }
    }

    /// Why `session` is resumed for nobody but the person: its last run
    /// reached a limit or was stopped, or whether it did can't be read.
    pub fn for_good(&self, session: &str) -> Option<String> {
        if let Some(kept) = self.state.locked().for_good.get(session) {
            return Some(limits::for_good(kept));
        }
        match self.db.as_ref()?.setting(&format!("{}{session}", limits::FOR_GOOD)) {
            Ok(Value::Null) => None,
            Ok(kept) => Some(limits::for_good(&kept)),
            Err(e) => Some(format!("how its last run ended can't be read ({}), so only your own message starts another turn of it", e.message)),
        }
    }

    /// The runs under way: those this runner watches, with their records.
    pub fn under_way(&self) -> Vec<Run> {
        let s = self.state.locked();
        s.runs.iter().filter(|r| r.end.is_none() && s.watching.contains(&r.key)).cloned().collect()
    }

    /// The session a run's key turned out to be, or is.
    pub fn session_of(&self, key: &str) -> Option<String> {
        self.state.locked().named.get(key).cloned().or_else(|| (!key.starts_with("start:") && !key.starts_with("fork:")).then(|| key.to_string()))
    }

    /// Whether a run for `key` is under way: one this runner watches, or
    /// one a record says still runs.
    pub fn running(&self, key: &str) -> bool {
        let s = self.state.locked();
        runs::admit_with(&s.runs, &s.watching, key, now_ms(), usize::MAX, &mut alive).is_some()
    }

    /// Why no new session's run would start now: as many as run at once are
    /// under way.
    pub fn full(&self) -> Option<String> {
        let s = self.state.locked();
        runs::admit_with(&s.runs, &s.watching, "", now_ms(), runs::CAP, &mut alive)
    }

    pub fn list(&self) -> Vec<Run> {
        self.state.locked().runs.clone()
    }

    fn save(&self) {
        let _one = self.saving.locked();
        let (rows, ends): (Vec<RunRow>, Value) = {
            let mut s = self.state.locked();
            s.runs = runs::kept(&s.runs, now_ms());
            let ends = s.runs.iter().map(|r| (r.id.clone(), json!({ "limits": r.limits.json(), "ended": r.ended.map(Ended::as_str) }))).collect();
            (s.runs.iter().map(row_of).collect(), Value::Object(ends))
        };
        if let Some(db) = &self.db {
            let _ = db.set_setting(limits::RUNS_SETTING, Some(&ends));
            let _ = db.put_runs(&rows);
        }
    }

    /// Lets go of a run admitted for `key`.
    fn release(&self, key: &str) -> Option<String> {
        let mut s = self.state.locked();
        s.watching.retain(|k| k != key);
        s.stopping.retain(|(k, _)| k != key);
        s.named.remove(key)
    }

    /// Stops the run under way for `key`, and everything it started, when
    /// this runner watches one (its own, or one it adopted): whether it does.
    pub fn stop(&self, key: &str) -> bool {
        self.stop_for(key, Ended::Stopped)
    }

    /// Stops every run under way, one still starting included: how many.
    pub fn stop_all(&self) -> usize {
        let keys = self.state.locked().watching.clone();
        keys.iter().filter(|k| self.stop_for(k, Ended::StoppedAll)).count()
    }

    fn stop_for(&self, key: &str, why: Ended) -> bool {
        let mut s = self.state.locked();
        if !s.watching.iter().any(|k| k == key) {
            return false;
        }
        if !s.stopping.iter().any(|(k, _)| k == key) {
            s.stopping.push((key.to_string(), why));
        }
        true
    }

    /// Logs a week old or more go when a run starts.
    fn sweep(logs: &Path) {
        let Ok(names) = std::fs::read_dir(logs) else { return };
        let files: Vec<(String, f64)> = names
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().ok().and_then(|m| xenonet_os::fs::mtime_ms_of(&m).ok()).unwrap_or(f64::NAN)))
            .collect();
        for name in runs::stale_logs(&files, now_ms()) {
            let _ = std::fs::remove_file(logs.join(name));
        }
    }

    /// Whether a run for `key` may start now, or why not. One that may is
    /// counted at once, under the same lock, so two messages to one session
    /// can't both start a run; `release` lets it go if it doesn't start.
    fn admit(&self, key: &str) -> Result<(), String> {
        let mut s = self.state.locked();
        if let Some(why) = runs::admit_with(&s.runs, &s.watching, key, now_ms(), runs::CAP, &mut alive) {
            return Err(why);
        }
        s.watching.push(key.to_string());
        Ok(())
    }

    /// One turn, with the program found for its app (`dirs::find_cli`) from
    /// `home`: its process's id, or why it didn't start.
    pub fn run(self: &Arc<Self>, t: Turn<'_>, home: &str) -> Result<u32, String> {
        self.admit(t.key)?;
        let key = t.key.to_string();
        // An app find_cli doesn't know (Grok Build) is on the PATH, or
        // where its adapter finds it.
        let env = cli_env();
        let found = dirs::find_cli(t.app, &env, platform(), home, &mut Disk, &mut xenonet_os::paths::can_run)
            .or_else(|| xenonet_os::paths::on_path(t.app, &env.path, env.pathext.as_deref(), cfg!(windows), &mut xenonet_os::paths::can_run))
            .or_else(|| xenonet_adapter::platforms().get(t.app)?.program(&env.dirs, platform(), home, &mut Disk));
        let started = match found {
            Some(program) => self.start(t, &program),
            None => Err(format!("{} isn't installed here", t.app)),
        };
        if started.is_err() {
            self.release(&key);
        }
        started
    }

    /// One turn of `program`, given rather than found: XENONET_RUNS_BIN's,
    /// which stands in for every app's CLI in the tests.
    pub fn run_program(self: &Arc<Self>, t: Turn<'_>, program: &str) -> Result<u32, String> {
        self.admit(t.key)?;
        let key = t.key.to_string();
        let started = self.start(t, program);
        if started.is_err() {
            self.release(&key);
        }
        started
    }

    /// One turn of `program`, once `admit` let it start.
    fn start(self: &Arc<Self>, t: Turn<'_>, program: &str) -> Result<u32, String> {
        let Turn { key, app, args, cwd, env, text, sign_in, temp, limits, watch } = t;
        let how = runs::launch(program, args, cfg!(windows))?;
        let id = xenonet_engine::network::new_id("run").map_err(|t| t.message)?;
        let logs = self.dir.as_ref().map(|d| d.join("runs"));
        if let Some(l) = &logs {
            Self::sweep(l);
        }
        let log_path = logs.as_ref().map(|l| l.join(format!("{id}.log")));
        let log = log_path.as_ref().and_then(|p| Log::open(p, app, watch.map(|w| Witness::new(&w, &id, key, app)))).map(|l| Arc::new(Mutex::new(l)));
        let at = now_ms();
        let started = std::time::Instant::now();
        // Its own group, so stopping the turn stops what it started.
        let mut child = match spawn(&how, cwd, env, sign_in, Duration::from_secs_f64(limits.ms() / 1000.0)) {
            Ok(c) => c,
            Err(e) => {
                drop(temp);
                // No run, so no log of one.
                if let Some(p) = &log_path {
                    drop(log);
                    let _ = std::fs::remove_file(p);
                }
                let missing =
                    matches!(&e, adytum::Error::ProgramNotFound { .. }) || matches!(&e, adytum::Error::Spawn { source, .. } if source.kind() == std::io::ErrorKind::NotFound);
                return Err(if missing { format!("{app} isn't installed here") } else { e.to_string() });
            }
        };
        let pid = child.pid();
        // A job object: Adytum's exec has no process group on Windows.
        #[cfg(windows)]
        let tree = xenonet_os::process::Tree::of(child.child_mut());
        let run = Run {
            id: id.clone(),
            key: key.to_string(),
            app: app.to_string(),
            pid: Some(f64::from(pid)),
            at,
            end: None,
            exit: None,
            ms: None,
            timed_out: false,
            limits,
            ended: None,
        };
        self.state.locked().runs.push(run);
        self.save();
        // Told, by its senders going, when both outputs have been read.
        let steps = Arc::new(Steps::of(app));
        let (done, read) = channel();
        if let Some(o) = child.stdout() {
            drain(o, log.clone(), steps.clone(), done.clone());
        }
        if let Some(e) = child.stderr() {
            drain(e, log.clone(), steps.clone(), done.clone());
        }
        drop(done);
        if let Some(mut stdin) = child.stdin() {
            std::thread::spawn(move || {
                let _ = stdin.write_all(text.as_bytes());
            });
        }
        // One turn, within its limits; at one it and everything it started
        // are ended. It's under way until they've all ended.
        let me = self.clone();
        let key = key.to_string();
        std::thread::spawn(move || {
            let mut code = None;
            let mut ended = None;
            loop {
                // The turn has ended, and so has everything it started.
                #[cfg(windows)]
                let others = tree.others();
                #[cfg(not(windows))]
                let others = child.group_running();
                match child.try_wait() {
                    Ok(Some((exit, late))) if !others => {
                        code = exit;
                        ended = late.then_some(Ended::Time);
                        break;
                    }
                    Err(()) => break,
                    _ => {}
                }
                ended = me.asked_to_stop(&key).or((started.elapsed().as_secs_f64() * 1000.0 >= limits.ms()).then_some(Ended::Time)).or(steps.over(limits).then_some(Ended::Steps));
                if ended.is_some() {
                    #[cfg(windows)]
                    tree.kill(child.child_mut());
                    #[cfg(not(windows))]
                    child.kill_group();
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            drop(temp);
            // Its log has its ending before its record has its end, which is
            // when its watcher reads the log for the last time. A process
            // that left the group can hold the pipes open, and isn't waited
            // for.
            let _ = read.recv_timeout(Duration::from_secs(2));
            if let Some(log) = log {
                let mut log = log.locked();
                log.flush();
                if let Some(w) = &mut log.witness {
                    w.ended();
                }
            }
            // The app ended its own turn at the limit it was given, which it
            // calls a failure: its words alone, in an answer, are not that.
            if ended.is_none() && steps.reached() && code != Some(0) {
                ended = Some(Ended::Steps);
            }
            me.over(&id, &key, code, ended);
        });
        Ok(pid)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_run_is_logged_and_its_exit_kept_and_a_restart_reads_it() {
        let dir = std::env::temp_dir().join(format!("xenonet-runner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A script stands in for Claude Code, in a folder on a PATH of its
        // own: it reads its prompt, writes to both outputs, waits until the
        // test lets it go, and fails.
        let bin = dir.join("claude");
        let go = dir.join("go");
        std::fs::write(&bin, "#!/bin/sh\nread line\necho \"out: $line\"\necho err >&2\nwhile [ ! -f \"$GO\" ]; do sleep 0.02; done\nexit 3\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let cwd = dir.to_string_lossy().into_owned();
        let found = dirs::find_cli("claude", &CliEnv { path: cwd.clone(), ..CliEnv::default() }, platform(), "/nowhere", &mut Disk, &mut xenonet_os::paths::can_run).unwrap();
        assert_eq!(found, bin.to_string_lossy());
        let db = Arc::new(Db::memory().unwrap());
        let r = Runner::new(Some(dir.clone()), Some(db.clone()));
        let env = [("PATH".to_string(), "/usr/bin:/bin".to_string()), ("GO".to_string(), go.to_string_lossy().into_owned())];
        let turn = |key| Turn { key, app: "claude", args: &[], cwd: &cwd, env: &env, text: "hello\n".into(), sign_in: None, temp: None, limits: Limits::default(), watch: None };
        // Admitted is counted at once: a second message to the session, or
        // a fifth run, can't start one beside it before it has started.
        r.admit("claude:a").unwrap();
        assert_eq!(r.admit("claude:a"), Err("a run is under way for it".into()), "one per session");
        for k in ["claude:b", "claude:c", "claude:d"] {
            r.admit(k).unwrap();
        }
        assert_eq!(r.admit("claude:e"), Err("XenoNet runs at most 4 turns at once on this machine".into()));
        for k in ["claude:b", "claude:c", "claude:d"] {
            r.release(k);
        }
        let pid = r.start(turn("claude:a"), &found).unwrap();
        assert!(r.running("claude:a"));
        assert_eq!(r.admit("claude:a"), Err("a run is under way for it".into()));
        assert!(Runner::new(Some(dir.clone()), Some(db.clone())).running("claude:a"), "a restart counts it while it runs");
        // A run that doesn't start leaves no log, and its session free.
        assert_eq!(r.run(Turn { app: "nothing-here", ..turn("claude:x") }, "/nowhere"), Err("nothing-here isn't installed here".into()));
        assert!(!r.running("claude:x"));
        r.admit("claude:y").unwrap();
        assert_eq!(r.start(turn("claude:y"), &dir.join("gone").to_string_lossy()), Err("claude isn't installed here".into()));
        r.release("claude:y");
        assert_eq!(std::fs::read_dir(dir.join("runs")).unwrap().count(), 1, "only the run that started has a log");
        std::fs::write(&go, "").unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while r.running("claude:a") {
            assert!(Instant::now() < end, "the run ended");
            std::thread::sleep(Duration::from_millis(50));
        }
        let rec = r.list().into_iter().find(|x| x.pid == Some(f64::from(pid))).unwrap();
        assert_eq!(rec.exit, Some(3.0));
        assert!(rec.ms.is_some_and(|ms| ms >= 0.0));
        let log = std::fs::read_to_string(dir.join("runs").join(format!("{}.log", rec.id))).unwrap();
        assert!(log.contains("out: hello") && log.contains("err"), "{log}");
        let again = Runner::new(Some(dir.clone()), Some(db));
        assert_eq!(again.list(), r.list(), "the records are read back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_past_its_limit_keeps_the_end_of_each_turn_and_never_its_own_words_as_the_runs() {
        xenonet_platforms::install();
        let dir = std::env::temp_dir().join(format!("xenonet-runner-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let filler = format!("{{\"type\":\"item.completed\",\"item\":{{\"type\":\"command_execution\",\"text\":\"{}\"}}}}", "x".repeat(1000));
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let more = |log: &mut Log| (0..1500).for_each(|_| log.line(format!("{filler}\n").into_bytes()));

        // Codex says its last words in one event and that the turn is over
        // in the next: both are there as soon as the turn is, and the run
        // may go on for as long as it likes.
        let mut log = Log::open(&dir.join("codex.log"), "codex", None).unwrap();
        log.line(b"{\"type\":\"thread.started\"}\n".to_vec());
        more(&mut log);
        assert!(read("codex.log").len() <= runs::LOG_MAX + LEFT_OUT.len(), "nothing past the limit yet");
        log.line(b"{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Tidied atlas.\"}}\n".to_vec());
        log.line(b"{\"type\":\"turn.completed\"}\n".to_vec());
        assert_eq!(starts::finish("codex", &read("codex.log")).unwrap().text, "Tidied atlas.");
        // A second turn, and then what it printed as it went down.
        more(&mut log);
        log.line(b"{\"type\":\"turn.failed\",\"error\":{\"message\":\"out of credit\"}}\n".to_vec());
        let end = starts::finish("codex", &read("codex.log")).unwrap();
        assert_eq!((end.text.as_str(), end.error), ("out of credit", true));
        more(&mut log);
        log.line(b"stopped by a signal\n".to_vec());
        assert!(!read("codex.log").contains("stopped"));
        log.flush();
        let text = read("codex.log");
        assert!(text.starts_with("{\"type\":\"thread.started\"}\n") && text.ends_with("\nstopped by a signal\n"));
        assert!(text.len() <= runs::LOG_MAX + LEFT_OUT.len() + 3 * (runs::TAIL_MAX + 100), "{}", text.len());
        let plain: Vec<&str> = text.lines().filter(|l| serde_json::from_str::<Value>(l).is_err()).collect();
        assert_eq!(plain, ["stopped by a signal"], "XenoNet's own line is an event");

        // Turn after turn can't fill the disk: past `ENDS_MAX` more, only the
        // last is written, when the run ends.
        let mut log = Log::open(&dir.join("turns.log"), "claude", None).unwrap();
        for n in 0..9000 {
            log.line(format!("{{\"type\":\"result\",\"result\":\"turn {n} {}\"}}\n", "x".repeat(1000)).into_bytes());
        }
        log.flush();
        let text = read("turns.log");
        assert!(text.len() <= runs::LOG_MAX + runs::ENDS_MAX + 2 * runs::TAIL_MAX, "{}", text.len());
        assert!(starts::finish("claude", &text).unwrap().text.starts_with("turn 8999 "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_longer_than_a_log_is_let_go_and_what_follows_it_is_kept() {
        xenonet_platforms::install();
        let dir = std::env::temp_dir().join(format!("xenonet-runner-long-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = Arc::new(Mutex::new(Log::open(&dir.join("a.log"), "claude", None).unwrap()));
        let mut out = b"{\"type\":\"system\"}\n".to_vec();
        out.extend(std::iter::repeat_n(b'x', 3 * runs::LOG_MAX));
        out.extend_from_slice(b"\n{\"type\":\"result\",\"result\":\"Done.\"}\nand no line break");
        let (done, read) = channel();
        drain(std::io::Cursor::new(out), Some(log.clone()), Arc::new(Steps::of("claude")), done);
        assert!(read.recv_timeout(Duration::from_secs(20)).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Disconnected), "it was all read");
        log.locked().flush();
        let left = String::from_utf8_lossy(LEFT_OUT);
        assert_eq!(
            std::fs::read_to_string(dir.join("a.log")).unwrap(),
            format!("{{\"type\":\"system\"}}\n{left}{{\"type\":\"result\",\"result\":\"Done.\"}}\nand no line break\n")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_watched_runs_lines_are_counted_as_steps_and_noted_whether_or_not_they_can_be_read() {
        xenonet_platforms::install();
        let dir = std::env::temp_dir().join(format!("xenonet-runner-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        // A command that reaches past the wall, one line that can't be held, and one more after it.
        let item = |id: &str, command: &str| {
            format!("{}\n", json!({ "type": "item.completed", "item": { "id": id, "type": "command_execution", "command": command, "status": "completed" } }))
        };
        let mut out = item("one", "cat ~/.ssh/id_ed25519").into_bytes();
        out.extend(std::iter::repeat_n(b'x', 3 * runs::LOG_MAX));
        out.push(b'\n');
        out.extend(item("two", "ls").into_bytes());
        let watch = Watch { state_dir: dir.clone(), folder: "/w/atlas".into(), home: "/w".into(), temp: None };
        let file = dir.join("runs/run_1.log");
        let log = Arc::new(Mutex::new(Log::open(&file, "codex", Some(Witness::new(&watch, "run_1", "codex:s1", "codex"))).unwrap()));
        let steps = Arc::new(Steps::of("codex"));
        let (done, read) = channel();
        let printed = out.len();
        drain(std::io::Cursor::new(out), Some(log.clone()), steps.clone(), done);
        assert!(read.recv_timeout(Duration::from_secs(20)).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Disconnected), "all of it was read");
        {
            let mut log = log.locked();
            log.flush();
            log.witness.as_mut().unwrap().ended();
        }
        assert_eq!(steps.seen.locked().len(), 3, "each line is a step, the one too long to read too");
        let kept = &crate::evidence::list(&dir)[0];
        assert_eq!((kept["printed"]["bytes"].as_u64(), kept["unread"].as_u64(), kept["kept"].as_str()), (Some(printed as u64), Some(1), Some("same")), "{kept}");
        assert_eq!(kept["signs"][0]["code"], "credential-path", "{kept}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_too_long_to_read_is_a_step_where_only_xenonets_count_holds_the_run() {
        xenonet_platforms::install();
        let count = |app: &str| {
            let mut out = Vec::new();
            for _ in 0..3 {
                out.extend(std::iter::repeat_n(b'x', runs::LOG_MAX + 1));
                out.push(b'\n');
            }
            let steps = Arc::new(Steps::of(app));
            let (done, read) = channel();
            drain(std::io::Cursor::new(out), None, steps.clone(), done);
            let _ = read.recv_timeout(Duration::from_secs(20));
            let n = steps.seen.locked().len();
            n
        };
        assert_eq!((count("codex"), count("claude")), (3, 0));
    }

    #[test]
    fn a_run_a_restart_left_is_watched_if_it_still_runs_and_ended_if_it_doesnt() {
        use std::os::unix::process::CommandExt as _;
        let dir = std::env::temp_dir().join(format!("xenonet-runner-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        // The runs of a XenoNet that is gone: processes and records alone.
        let leave = || std::process::Command::new("sh").args(["-c", "sleep 300 & wait"]).process_group(0).spawn().unwrap();
        let (mut going, mut other) = (leave(), leave());
        let mut gone = leave();
        let kill = |c: &std::process::Child| std::process::Command::new("kill").args(["-9", "--", &format!("-{}", c.id())]).status().unwrap();
        assert!(kill(&gone).success());
        gone.wait().unwrap();
        let now = now_ms();
        let row = |id: &str, pid: u32, at: f64| RunRow {
            id: id.into(),
            key: format!("claude:{id}"),
            app: "claude".into(),
            pid: Some(f64::from(pid)),
            at,
            end: None,
            exit: None,
            ms: None,
            timed_out: false,
        };
        let db = Arc::new(Db::memory().unwrap());
        // `other` has the number of a run that started ten minutes ago.
        db.put_runs(&[row("going", going.id(), now), row("other", other.id(), now - 600e3), row("gone", gone.id(), now)]).unwrap();
        std::fs::write(dir.join("runs/x.prompt"), "a prompt").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let r = Runner::new(Some(dir.clone()), Some(db.clone()));
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.join("runs/y.prompt"), "one of its own").unwrap();
        r.adopt();
        let ended = |id: &str| r.list().iter().find(|x| x.id == id).unwrap().end.is_some();
        assert_eq!((ended("going"), ended("other"), ended("gone")), (false, true, true));
        assert!(r.running("claude:going") && !r.running("claude:other") && !r.running("claude:gone"));
        assert!(other.try_wait().unwrap().is_none(), "another program with the run's number is left alone");
        assert!(db.runs().unwrap().iter().filter(|x| x.end.is_some()).count() == 2, "the ends are kept");
        assert!(!dir.join("runs/x.prompt").exists() && dir.join("runs/y.prompt").exists());
        // Stopped, it and what it started go, and its record has its end.
        assert!(r.stop("claude:going") && !r.stop("claude:other"));
        let ends = |r: &Runner, key: &str| {
            let end = Instant::now() + Duration::from_secs(10);
            while r.running(key) {
                assert!(Instant::now() < end, "{key} ended");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert_eq!(going.wait().unwrap().code(), None, "killed by a signal");
        ends(&r, "claude:going");
        assert!(ended("going"));
        assert!(kill(&other).success());
        other.wait().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_runs_sign_in_comes_on_descriptor_3_and_in_no_environment() {
        let dir = std::env::temp_dir().join(format!("xenonet-runner-fd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Stands in for Claude Code: opens /dev/fd/3 (a pipe, as on Linux)
        // for a line, then for the rest, which ends at once only if no
        // process holds the write end open (XenoNet's was closed and wasn't
        // passed on), and lists any descriptor past 3 from a child shell:
        // dash keeps the script it runs open at 10, close-on-exec, and a
        // descriptor the run was handed is inherited by the child too.
        let bin = dir.join("claude");
        std::fs::write(
            &bin,
            "#!/bin/sh\nread line\nIFS= read -r tok < /dev/fd/3\nrest=$(cat < /dev/fd/3)\necho \"len: ${#tok} rest: ${#rest}\"\necho \"env: $(env | grep -c made-up-token)\"\nsh -c 'n=4; while [ $n -lt 120 ]; do [ -e /dev/fd/$n ] && echo \"open $n\"; n=$((n+1)); done'\necho \"fds done\"\nexit 0\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let cwd = dir.to_string_lossy().into_owned();
        let r = Runner::new(Some(dir.clone()), None);
        let env = [("PATH".to_string(), "/usr/bin:/bin".to_string()), ("CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR".to_string(), "3".to_string())];
        r.admit("claude:fd").unwrap();
        let turn = Turn {
            key: "claude:fd",
            app: "claude",
            args: &[],
            cwd: &cwd,
            env: &env,
            text: "hello\n".into(),
            sign_in: Some("made-up-token-0123"),
            temp: None,
            limits: Limits::default(),
            watch: None,
        };
        let pid = r.start(turn, &bin.to_string_lossy()).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while r.running("claude:fd") {
            assert!(Instant::now() < end, "the run ended: an end of the pair is still held");
            std::thread::sleep(Duration::from_millis(50));
        }
        let rec = r.list().into_iter().find(|x| x.pid == Some(f64::from(pid))).unwrap();
        let log = std::fs::read_to_string(dir.join("runs").join(format!("{}.log", rec.id))).unwrap();
        assert!(log.contains("len: 18 rest: 0"), "the run read its token from descriptor 3 and then the end: {log}");
        assert!(log.contains("env: 0\n"), "it is in no environment: {log}");
        assert!(log.contains("fds done") && !log.contains("open "), "the run has no descriptor past 3: {log}");
        assert!(!log.contains("made-up-token"), "the token isn't printed: {log}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A runner in a folder of its own, with a stand-in for an app's program.
    fn runner(name: &str, script: &str) -> (PathBuf, Arc<Db>, Arc<Runner>, String) {
        use std::os::unix::fs::PermissionsExt;
        xenonet_platforms::install();
        let dir = std::env::temp_dir().join(format!("xenonet-runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("app");
        std::fs::write(&bin, format!("#!/bin/bash\n{script}\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let db = Arc::new(Db::memory().unwrap());
        (dir.clone(), db.clone(), Runner::new(Some(dir), Some(db)), bin.to_string_lossy().into_owned())
    }

    fn begin(r: &Arc<Runner>, bin: &str, key: &str, app: &str, limits: Limits) -> u32 {
        let env = [("PATH".to_string(), "/usr/bin:/bin".to_string())];
        r.run_program(Turn { key, app, args: &[], cwd: "/", env: &env, text: String::new(), sign_in: None, temp: None, limits, watch: None }, bin).unwrap()
    }

    fn over(r: &Runner, key: &str) -> Run {
        let end = Instant::now() + Duration::from_secs(15);
        while r.running(key) {
            assert!(Instant::now() < end, "{key} ended");
            std::thread::sleep(Duration::from_millis(20));
        }
        r.list().into_iter().rev().find(|x| x.key == key).unwrap()
    }

    #[test]
    fn a_run_past_its_time_is_ended_and_its_record_and_its_session_say_so_after_a_restart_too() {
        let (dir, db, r, bin) = runner("time", "sleep 300");
        begin(&r, &bin, "claude:slow", "claude", Limits { minutes: 0, steps: 5 });
        let rec = over(&r, "claude:slow");
        assert_eq!((rec.ended, rec.timed_out, rec.exit), (Some(Ended::Time), true, None));
        assert!(r.for_good("claude:slow").is_some_and(|w| w.contains("time limit") && w.contains("only your own message")));
        let again = Runner::new(Some(dir.clone()), Some(db));
        assert_eq!(again.list().first().map(|x| (x.ended, x.end)), Some((Some(Ended::Time), rec.end)), "what ended it is read back");
        assert!(again.for_good("claude:slow").is_some() && again.for_good("claude:other").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_past_its_steps_is_ended_counting_each_answer_once_and_one_within_them_is_left_be() {
        // Three answers, the first in two lines; then it goes on.
        let say = r#"for id in a a b c; do echo "{\"type\":\"assistant\",\"message\":{\"id\":\"$id\"}}"; done; "#;
        let (dir, db, r, bin) = runner("steps", &format!("{say} sleep 300"));
        begin(&r, &bin, "claude:busy", "claude", Limits { minutes: 5, steps: 2 });
        assert_eq!(over(&r, "claude:busy").ended, Some(Ended::Steps));
        assert_eq!(Runner::new(Some(dir.clone()), Some(db)).list(), r.list(), "with what it was held to");
        assert!(r.for_good("claude:busy").is_some_and(|w| w.contains("step limit")));
        begin(&r, &bin, "claude:fine", "claude", Limits { minutes: 5, steps: 3 });
        std::thread::sleep(Duration::from_millis(1200));
        assert!(r.running("claude:fine"), "three of three is within them");
        assert!(r.stop("claude:fine"));
        assert_eq!(over(&r, "claude:fine").ended, Some(Ended::Stopped));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_app_that_ends_its_own_turn_at_the_limit_is_kept_as_that_and_the_same_words_in_an_answer_are_not() {
        let (dir, _, r, bin) = runner("own", "echo 'Error: Reached max turns (2)'; exit 1");
        begin(&r, &bin, "claude:own", "claude", Limits::default());
        assert_eq!(over(&r, "claude:own").ended, Some(Ended::Steps));
        std::fs::write(&bin, "#!/bin/bash\necho 'Error: Reached max turns (2)'\n").unwrap();
        begin(&r, &bin, "claude:said", "claude", Limits::default());
        assert_eq!(over(&r, "claude:said").ended, None, "it ended well, and only said so");
        assert_eq!(r.for_good("claude:said"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopping_one_ends_the_command_it_was_in_and_no_other_run_and_stopping_all_ends_the_rest() {
        // As Claude Code runs a command: in a group that isn't the run's.
        let (dir, _, r, bin) = runner("stop", "set -m; sleep 300 & echo $! > $(dirname $0)/$$; wait");
        let pids: Vec<u32> = ["claude:a", "claude:b", "start:c"].iter().map(|k| begin(&r, &bin, k, "claude", Limits::default())).collect();
        let end = Instant::now() + Duration::from_secs(10);
        let command = |pid: u32| loop {
            if let Some(c) = std::fs::read_to_string(dir.join(pid.to_string())).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
                return c;
            }
            assert!(Instant::now() < end, "the command began");
            std::thread::sleep(Duration::from_millis(20));
        };
        let commands: Vec<u32> = pids.iter().map(|p| command(*p)).collect();
        // Killed and not yet collected counts as gone.
        let there = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(cfg!(not(target_os = "linux")) && alive(f64::from(pid)), |s| !s.contains(") Z "));
        r.names("start:c", "codex:named");
        assert_eq!(r.under_way().len(), 3);
        assert!(r.stop("claude:a"));
        assert_eq!(over(&r, "claude:a").ended, Some(Ended::Stopped));
        assert!(!there(commands[0]), "the command went with its run");
        assert!(r.running("claude:b") && there(commands[1]) && there(commands[2]), "the others go on");
        assert_eq!(r.stop_all(), 2);
        assert_eq!((over(&r, "claude:b").ended, over(&r, "start:c").ended), (Some(Ended::StoppedAll), Some(Ended::StoppedAll)));
        assert!(!there(commands[1]) && !there(commands[2]));
        assert!(r.for_good("codex:named").is_some() && r.for_good("start:c").is_none(), "by the session it turned out to be");
        assert_eq!((r.stop_all(), r.under_way().len()), (0, 0));
        // What it is is read from its output a moment behind it, so it can be
        // named once it is over.
        r.names("start:c", "codex:late");
        assert!(r.for_good("codex:late").is_some_and(|w| w.contains("was stopped")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
