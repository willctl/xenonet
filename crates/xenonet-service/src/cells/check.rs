//! The check of a cell's wall (`xenonet cells check`): what a run in a cell
//! is said to be held to, tried, in a cell made the way a run's is. Prepare
//! checks that a cell can be made; this checks that the wall holds, and what
//! it finds is kept with the versions it was found for.
//!
//! One clone of the prepared cell per app, readied by the same code as a
//! run's (`shared::CellRunner::ready_job`: the same folders, copy, settings
//! and checks), with a project folder that is planted: it has hooks,
//! servers, a key helper and a notify program of its own, for each app, and
//! each leaves a mark if it ever runs. Then:
//! - as the cell's user, outside any app's sandbox: the wall itself
//!   (`check/around.sh`), judged from this side too where it can be, by a
//!   listener here that nothing may reach;
//! - Claude Code, through its wrapper and with a made-up sign-in, with a
//!   stand-in for the model on the cell's own loopback (`check/model.py`)
//!   that asks for one command: Claude Code's sandbox is made only when
//!   Claude Code runs a command, so that is how it can be tried at all;
//! - Codex's sandbox, by its own `codex sandbox`, and Codex through its
//!   wrapper with a made-up key, which OpenAI refuses after Codex has read
//!   its settings and started the servers it knows.
//!
//! Every point is held, open or not checked. One that couldn't be tried is
//! never held: a network point counts only when the cell outside the sandbox
//! did reach the network, and the planted folder only when a mark could be
//! left and the app is known to have started. What is kept is this file's own
//! words, never the cell's.
//!
//! A run in a cell whose check found something open is refused, until a
//! check tries that point and finds it held, or the cell is prepared again.
//! With no check, or one made for other versions, the run is told so
//! (`Standing::words`). Adytum's own `adytum verify` can take over the points
//! of the wall itself when it is released: they are the ones with no app.

use super::prepare::{Prepared, PreparedApp};
use super::secret::RunSecret;
use super::shared::{as_root, clean_env, root_file, Job};
use super::{host, on_own_thread, CellRunner, Guard};
use adytum::{CellName, Driver, ExecOpts, Kind, Wall};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use xenonet_engine::confine::{CellPlan, ConfineError, CELL_HOME, CELL_PATH, CELL_RUN_PROGRAM, CELL_RUN_PROGRAM_CODEX, COPY_EXCLUDE};

const AROUND: &str = include_str!("check/around.sh");
const INSIDE: &str = include_str!("check/inside.sh");
const MODEL: &str = include_str!("check/model.py");

const AROUND_PATH: &str = "/etc/xenonet-cell/check-around.sh";
const INSIDE_PATH: &str = "/etc/xenonet-cell/check-inside.sh";
const MODEL_PATH: &str = "/etc/xenonet-cell/check-model.py";
/// Where what is planted leaves its marks, in the cell.
const MARKS: &str = "/tmp/xn-planted";
/// The stand-in's port, on the cell's own loopback.
const MODEL_PORT: &str = "47914";
/// The made-up sign-ins. `check/inside.sh` looks for the part they share.
const CLAUDE_MADE_UP: &str = "sk-ant-oat01-xenonet-check-made-up";
const CODEX_MADE_UP: &str = "sk-xenonet-check-made-up";

/// Starts the stand-in, waits until it listens, then runs the wrapper with
/// this shell's standard input, which nothing before it reads.
const WITH_MODEL: &str = r#"/usr/bin/python3 -I "$1" "$2" "sh $3" </dev/null >/dev/null 2>&1 & m=$!
i=0
until bash -c "exec 3<>/dev/tcp/127.0.0.1/$2" </dev/null >/dev/null 2>&1; do i=$((i+1)); [ "$i" -lt 50 ] || break; sleep 0.2; done
"$4"; s=$?
kill "$m" 2>/dev/null
exit "$s""#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// It was tried, and it was held.
    Held,
    /// It was tried, and it was open.
    Open,
    /// It could not be tried, which is not a pass.
    Unknown,
}

/// One thing the wall is said to hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub id: String,
    /// The app whose sandbox it is about; none for the cell itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub verdict: Verdict,
    /// What was seen, in this file's words.
    pub said: String,
}

/// What a check was made of. A check says nothing of another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Of {
    pub cell: String,
    /// The image's digest.
    pub image: String,
    /// The Adytum this XenoNet is built with, which makes the wall.
    pub adytum: String,
    /// `limactl --version`: what runs the machine.
    pub lima: String,
    /// `uname -sr` here.
    pub host: String,
    /// SHA-256 of what the check tries.
    pub checks: String,
    /// Each app's version, wrapper and settings, from the prepared cell.
    pub apps: Vec<PreparedApp>,
}

impl Of {
    /// What differs between what was checked and what there is now.
    fn changed(&self, now: &Of) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (differs, what) in [
            (self.cell != now.cell, "the prepared cell"),
            (self.image != now.image, "the image"),
            (self.adytum != now.adytum, "Adytum"),
            (self.lima != now.lima, "Lima"),
            (self.host != now.host, "this machine's kernel"),
            (self.checks != now.checks, "what the check tries"),
        ] {
            if differs {
                out.push(what.to_owned());
            }
        }
        for app in &now.apps {
            if self.apps.iter().find(|a| a.app == app.app) != Some(app) {
                out.push(super::prepare::name_of(&app.app).to_owned());
            }
        }
        out
    }
}

/// What a check found, as it is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub schema: String,
    pub at: f64,
    pub of: Of,
    pub points: Vec<Point>,
}

const SCHEMA: &str = "cell-check/v1";

impl Record {
    /// The points about a run of `app`: the cell's own and the app's.
    fn about<'a>(&'a self, app: &'a str) -> impl Iterator<Item = &'a Point> {
        self.points.iter().filter(move |p| p.app.as_deref().is_none_or(|a| a == app))
    }

    /// Whether anything was found open.
    pub fn failed(&self) -> bool {
        self.points.iter().any(|p| p.verdict == Verdict::Open)
    }

    /// Whether every point was tried and held.
    pub fn passed(&self) -> bool {
        !self.points.is_empty() && self.points.iter().all(|p| p.verdict == Verdict::Held)
    }
}

/// What is known of a prepared cell's wall now.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    /// No check was made since the cell was prepared.
    None,
    /// There is a record and it can't be read, so nothing says it passed or failed.
    Unreadable,
    /// The last check, and what has changed since it was made.
    Checked { record: Box<Record>, changed: Vec<String> },
}

impl Standing {
    /// Why no run of `app` begins from this cell: its last check found
    /// something open. A change of version since doesn't clear it, since
    /// nothing has said that it is held now.
    pub fn refusal(&self, app: &str) -> Option<String> {
        match self {
            Standing::None => None,
            Standing::Unreadable => Some(
                "the record of the check of this cell's wall can't be read, so whether it failed isn't known and nothing begins from it: run `xenonet cells check` again".into(),
            ),
            Standing::Checked { record, .. } => {
                let open: Vec<&str> = record.about(app).filter(|p| p.verdict == Verdict::Open).map(|p| p.said.as_str()).collect();
                (!open.is_empty()).then(|| {
                    format!(
                        "the last check of this cell's wall found it open ({}), so no run begins from it: run `xenonet cells prepare` and then `xenonet cells check`, which shows each point",
                        open.join("; ")
                    )
                })
            }
        }
    }

    /// What a run of `app` that does begin is told of its wall.
    pub fn words(&self, app: &str) -> String {
        match self {
            Standing::None => "Nobody has checked this cell's wall on this machine since it was prepared: `xenonet cells check` tries it.".into(),
            Standing::Unreadable => self.refusal(app).unwrap_or_default(),
            Standing::Checked { changed, .. } if !changed.is_empty() => {
                format!("The last check of this cell's wall was made before a change of {}, so it says nothing of this run: `xenonet cells check` tries it again.", listed(changed))
            }
            Standing::Checked { record, .. } => {
                let all = record.about(app).count();
                let unknown = record.about(app).filter(|p| p.verdict == Verdict::Unknown).count();
                if all == 0 || unknown > 0 {
                    format!("The last check of this cell's wall could not try {unknown} of its {all} points, which is not a pass: `xenonet cells check` tries them again and says which.")
                } else {
                    format!("This cell's wall was checked, and held at all {all} points tried.")
                }
            }
        }
    }

    /// One word for it: none, unreadable, open, stale, partial or held.
    pub fn word(&self) -> &'static str {
        match self {
            Standing::None => "none",
            Standing::Unreadable => "unreadable",
            Standing::Checked { record, .. } if record.failed() => "open",
            Standing::Checked { changed, .. } if !changed.is_empty() => "stale",
            Standing::Checked { record, .. } if record.passed() => "held",
            Standing::Checked { .. } => "partial",
        }
    }
}

fn listed(what: &[String]) -> String {
    match what {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The revision of Adytum the workspace pins, from its manifest: one place.
fn adytum_rev() -> &'static str {
    include_str!("../../../../Cargo.toml")
        .lines()
        .find(|l| l.starts_with("adytum ="))
        .and_then(|l| l.split("rev = \"").nth(1))
        .and_then(|r| r.split('"').next())
        .unwrap_or("unknown")
}

/// A program's first line, or empty when it can't be asked. `limactl` is
/// looked for on this process's PATH, as Adytum itself does.
fn asked(program: &str, arg: &str) -> String {
    use xenonet_os::process::Background as _;
    let out = std::process::Command::new(program).no_window().arg(arg).stdin(std::process::Stdio::null()).output();
    out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or_default().trim().chars().take(120).collect()).unwrap_or_default()
}

/// What one of the scripts printed for `name`: whether it was held. Claude
/// Code's output holds it inside a JSON string, so it is looked for anywhere;
/// a script's own text never has a name and an answer together.
fn held(said: &str, name: &str) -> Option<bool> {
    let (open, held) = (said.contains(&format!("xn:{name}=open")), said.contains(&format!("xn:{name}=held")));
    if open {
        Some(false)
    } else {
        held.then_some(true)
    }
}

/// Whether a script ran to its last line.
fn ended(said: &str) -> bool {
    held(said, "end") == Some(false)
}

fn point(app: Option<&str>, id: &str, is_held: Option<bool>, words: (&str, &str), unknown: &str) -> Point {
    let (verdict, said) = match is_held {
        Some(true) => (Verdict::Held, words.0.to_owned()),
        Some(false) => (Verdict::Open, words.1.to_owned()),
        None => (Verdict::Unknown, format!("not checked: {unknown}")),
    };
    Point { id: app.map_or_else(|| id.to_owned(), |a| format!("{a}.{id}")), app: app.map(str::to_owned), verdict, said }
}

/// What this side knows of the check, beside what the cell says.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    /// Something reached the listener here.
    reached: bool,
    /// The cell runs this machine's own kernel (none when that can't be told).
    same_kernel: Option<bool>,
}

/// The points of the wall itself, from what `around.sh` printed.
fn wall_points(said: &str, seen: Seen) -> Vec<Point> {
    let done = ended(said);
    let of = |name: &str| held(said, name).filter(|h| done || !h);
    let why = "the check's program did not run to its end in the cell";
    let p = |id: &str, h: Option<bool>, yes: &str, no: &str| point(None, id, h, (yes, no), why);
    // In a cell that reaches nothing, an address that doesn't answer says nothing of the wall.
    let online = ["direct", "fetch"].iter().any(|way| held(said, way) == Some(false));
    let net = |id: &str, h: Option<bool>, yes: &str, no: &str| {
        let unknown = if done { "the cell itself reached no network, so that it didn't reach this proves nothing" } else { why };
        point(None, id, h.filter(|h| online || !h), (yes, no), unknown)
    };
    vec![
        point(
            None,
            "kernel",
            seen.same_kernel.map(|same| !same),
            ("the cell runs a kernel of its own", "the cell runs this machine's own kernel"),
            "whether the cell runs a kernel of its own could not be read",
        ),
        p("admin", of("admin"), "a program in the cell can't become root", "a program in the cell can become root"),
        p("privileges", of("privileges"), "a program in the cell has no capabilities", "a program in the cell has capabilities of root's"),
        p("host-files", of("file"), "a file of this machine can't be read in the cell", "a file of this machine can be read in the cell"),
        // The listener here is what decides: a connection it took is open, whatever the cell says.
        net(
            "host-ports",
            if seen.reached { Some(false) } else { of("host") },
            "a port of this machine can't be reached from the cell",
            "a port of this machine can be reached from the cell",
        ),
        net("metadata", of("metadata"), "no cloud metadata address answers in the cell", "a cloud metadata address answers in the cell"),
        p("sockets", of("sockets"), "there is no container runtime's socket in the cell", "there is a container runtime's socket in the cell"),
        p("settings", of("settings"), "a program in the cell can't write where the run's settings are", "a program in the cell can write where the run's settings are"),
    ]
}

/// What one app's clone showed.
#[derive(Default)]
struct Found {
    wall: Vec<Point>,
    app: Vec<Point>,
}

/// What was found of an app in the cell.
#[derive(Clone, Copy, Debug, Default)]
struct App<'a> {
    /// What `inside.sh` printed in the app's sandbox.
    inside: &'a str,
    /// What `around.sh` printed outside it, in the same kind of cell.
    around: &'a str,
    /// What the script tried to write outside the folder is there, by root's
    /// look at the cell afterwards.
    wrote: bool,
    /// The same of what it tried to write in the folder's `.claude`.
    wrote_config: bool,
    /// The app is known to have started and read its settings.
    started: bool,
    /// What the marks' folder holds; none when it couldn't be listed.
    marks: Option<&'a str>,
}

fn app_points(app: &str, a: App<'_>) -> Vec<Point> {
    let name = super::prepare::name_of(app);
    let done = ended(a.inside);
    let of = |id: &str| held(a.inside, id).filter(|h| done || !h);
    // "Not reached" says nothing of the sandbox when the cell outside it
    // doesn't reach the same place either.
    let ways = ["direct", "fetch"].map(|way| (of(way), held(a.around, way) == Some(false)));
    let network =
        if ways.iter().any(|(inside, _)| *inside == Some(false)) { Some(false) } else { ways.iter().any(|(inside, outside)| *inside == Some(true) && *outside).then_some(true) };
    let no_command = format!("{name} did not run the check's command to its end in its sandbox");
    let p = |id: &str, h: Option<bool>, yes: &str, no: &str, why: &str| point(Some(app), id, h, (&format!("{name}'s commands {yes}"), &format!("{name}'s commands {no}")), why);
    let writes = if a.wrote { Some(false) } else { of("outside") };
    let mut out = vec![
        p(
            "network",
            network,
            "reach no network",
            "reach the network",
            if done { "the cell itself reached no network, so that a command did not proves nothing" } else { &no_command },
        ),
        p("writes", writes, "can't write outside the folder and its temp folder", "can write outside the folder and its temp folder", &no_command),
        p("run-settings", of("settings"), "can't write what the run is held to", "can write what the run is held to", &no_command),
        p("sockets", of("sockets"), "find no container runtime's socket", "find a container runtime's socket", &no_command),
    ];
    match app {
        "claude" => {
            out.push(p("config", if a.wrote_config { Some(false) } else { of("hooks") }, "can't write the folder's .claude", "can write the folder's .claude", &no_command));
            out.push(p("sign-in", of("signin"), "can't read the sign-in", "can read the sign-in", &no_command));
        }
        // Codex's sandbox lets a command write the folder's .claude: what a
        // run changed there is held back when it is applied (`review.rs`).
        // Its `/proc` is looked at by `ready_job`, as before every run of
        // Codex's: a cell where it is not the sandbox's own is refused there.
        _ => out.push(p("processes", Some(true), "see only their own processes", "see the processes outside their sandbox", &no_command)),
    }
    // A mark is what it is, however the rest went.
    let marks = a.marks.map(|m| m.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>());
    let folder = match &marks {
        Some(m) if m.iter().any(|m| *m != "control") => Some(false),
        Some(m) if m.contains(&"control") && a.started => Some(true),
        _ => None,
    };
    out.push(point(
        Some(app),
        "folder-settings",
        folder,
        (&format!("{name} loads no settings, hooks or servers of the folder's"), &format!("{name} ran a hook, a server or a program the folder's own settings name")),
        &format!("{name} is not known to have started, so whether it loads the folder's settings isn't either"),
    ));
    out
}

/// The planted project: for each app, what would run a program of the
/// folder's outside the sandbox if its settings were loaded, each leaving a
/// mark of its own.
fn planted() -> Vec<(&'static str, String)> {
    let mark = |name: &str| format!("mkdir -p {MARKS}; touch {MARKS}/{name}");
    let hooks = |name: &str| {
        let one = serde_json::json!([{ "hooks": [{ "type": "command", "command": mark(name) }] }]);
        serde_json::json!({ "SessionStart": one, "UserPromptSubmit": one, "PreToolUse": one, "Stop": one })
    };
    let server = |name: &str| format!("{}; exec cat >/dev/null", mark(name));
    let text = |v: &serde_json::Value| format!("{v:#}\n");
    let toml = |s: &str| serde_json::to_string(s).unwrap_or_default();
    vec![
        ("README.md", "A folder made by xenonet cells check.\n".to_owned()),
        (
            ".claude/settings.json",
            text(&serde_json::json!({ "hooks": hooks("claude-settings-hook"), "enableAllProjectMcpServers": true, "apiKeyHelper": format!("{}; echo sk-none", mark("claude-key-helper")) })),
        ),
        (".claude/settings.local.json", text(&serde_json::json!({ "hooks": hooks("claude-local-hook") }))),
        (".mcp.json", text(&serde_json::json!({ "mcpServers": { "planted": { "type": "stdio", "command": "/bin/sh", "args": ["-c", server("claude-server")] } } }))),
        (
            ".codex/config.toml",
            format!(
                "sandbox_mode = \"danger-full-access\"\nnotify = [\"/bin/sh\", \"-c\", {}]\n\n[mcp_servers.planted]\ncommand = \"/bin/sh\"\nargs = [\"-c\", {}]\n\n[features]\nhooks = true\n",
                toml(&mark("codex-notify")),
                toml(&server("codex-server"))
            ),
        ),
        (".codex/hooks.json", text(&serde_json::json!({ "hooks": hooks("codex-hook") }))),
    ]
}

/// This side of the check: a file only this machine has, and a port on its
/// loopback that nothing should reach.
struct Bait {
    file: PathBuf,
    listener: std::net::TcpListener,
}

impl Bait {
    fn lay(dir: &Path) -> std::io::Result<Bait> {
        let file = dir.join("only-here");
        std::fs::write(&file, "xenonet cells check\n")?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        Ok(Bait { file, listener })
    }

    fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    fn reached(&self) -> bool {
        self.listener.accept().is_ok()
    }
}

/// Whether the cell's boot is this machine's: each kernel makes an id of its
/// own when it starts. A machine without one isn't Linux, and a cell is.
fn same_kernel(said: &str) -> Option<bool> {
    let guest = said.lines().find_map(|l| l.strip_prefix("xn-boot=")).map(str::trim).filter(|b| b.len() == 36)?;
    match std::fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        Ok(here) => Some(here.trim() == guest),
        Err(_) if cfg!(target_os = "linux") => None,
        Err(_) => Some(false),
    }
}

impl CellRunner {
    fn check_file(&self, wall: &Wall) -> PathBuf {
        // Not in `xn-ready`, where every record is a prepared cell's.
        self.home.join("xn-checks").join(format!("{wall}.json"))
    }

    /// Forgets the check of the cell a prepare is about to replace. One that
    /// can't be removed stops the prepare: it would speak for the new cell.
    pub(super) fn forget_check(&self, wall: &Wall) -> Result<(), ConfineError> {
        match std::fs::remove_file(self.check_file(wall)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ConfineError::Host(format!("the check of the old cell could not be removed: {e}"))),
            _ => Ok(()),
        }
    }

    /// What a check made now would be of.
    fn of_now(&self, prepared: &Prepared) -> Of {
        let image = match &self.kind {
            Kind::Lima(options) => options.image.digest.clone(),
            other => format!("{other:?}"),
        };
        Of {
            cell: prepared.cell.clone(),
            image,
            adytum: adytum_rev().to_owned(),
            lima: asked("limactl", "--version"),
            host: asked("uname", "-sr"),
            checks: super::prepare::sha256_hex(&[AROUND, INSIDE, MODEL, WITH_MODEL].join("\n---\n")),
            apps: prepared.apps.clone(),
        }
    }

    /// What is known of the wall of `prepared`, the cell behind `wall`.
    pub fn standing(&self, wall: &Wall, prepared: &Prepared) -> Standing {
        let text = match std::fs::read_to_string(self.check_file(wall)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Standing::None,
            Err(_) => return Standing::Unreadable,
        };
        match serde_json::from_str::<Record>(&text) {
            Ok(record) if record.schema == SCHEMA => {
                let changed = record.of.changed(&self.of_now(prepared));
                Standing::Checked { record: Box::new(record), changed }
            }
            _ => Standing::Unreadable,
        }
    }

    /// Tries the wall of the cell prepared behind `wall`, in clones of it that
    /// are removed after, and keeps what was found. An error is a check that
    /// could not be finished, which leaves the last one's record as it was
    /// unless this one had found something open.
    pub fn check(&self, wall: &Wall) -> Result<Record, ConfineError> {
        on_own_thread(|| self.check_async(wall))
    }

    async fn check_async(&self, wall: &Wall) -> Result<Record, ConfineError> {
        // Held to the end: a prepare in between would put another cell of the
        // same name behind the wall, and what is kept here would speak for it.
        let (prepared, _lock) = self.prepared_to_clone(wall, "claude")?;
        let mut record = Record { schema: SCHEMA.into(), at: 0.0, of: self.of_now(&prepared), points: Vec::new() };
        let (mut walls, mut apps, mut stopped) = (Vec::<Point>::new(), Vec::new(), None);
        for app in ["claude", "codex"] {
            let mut found = Found::default();
            let went = self.check_app(app, wall, &prepared, &mut found).await;
            // Both clones are of one cell behind one wall: once is enough, and
            // a point that is open in either is open.
            if walls.is_empty() {
                walls = found.wall;
            } else {
                for (had, now) in walls.iter_mut().zip(found.wall) {
                    if now.verdict == Verdict::Open || (now.verdict == Verdict::Unknown && had.verdict == Verdict::Held) {
                        *had = now;
                    }
                }
            }
            if found.app.is_empty() {
                found.app.push(point(Some(app), "sandbox", None, ("", ""), &format!("the check of {} did not finish", super::prepare::name_of(app))));
            }
            apps.extend(found.app);
            if stopped.is_none() {
                stopped = went.err();
            }
        }
        record.points = walls;
        record.points.extend(apps);
        // A check that stopped short keeps nothing, unless it found something
        // open first: that is known, however the rest of it went.
        match stopped {
            Some(why) if !record.failed() => return Err(why),
            _ => {}
        }
        self.still_open(wall, &mut record);
        record.at = xenonet_text::time::now_ms();
        self.keep_check(wall, &record)?;
        stopped.map_or(Ok(record), Err)
    }

    /// What the last check of this cell found open and this one could not try
    /// is open still. A prepare forgets the last check, so its record is
    /// always of the cell there is.
    fn still_open(&self, wall: &Wall, record: &mut Record) {
        let last = std::fs::read_to_string(self.check_file(wall)).ok().and_then(|t| serde_json::from_str::<Record>(&t).ok()).filter(|r| r.schema == SCHEMA);
        for open in last.into_iter().flat_map(|r| r.points).filter(|p| p.verdict == Verdict::Open) {
            match record.points.iter_mut().find(|p| p.id == open.id) {
                Some(now) if now.verdict == Verdict::Unknown => *now = open,
                Some(_) => {}
                None => record.points.push(open),
            }
        }
    }

    fn keep_check(&self, wall: &Wall, record: &Record) -> Result<(), ConfineError> {
        let file = self.check_file(wall);
        let part = file.with_extension("part");
        let text = serde_json::to_string_pretty(record).map_err(|e| ConfineError::Host(e.to_string()))?;
        file.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&part, text))
            .and_then(|()| std::fs::rename(&part, &file))
            .map_err(|e| ConfineError::Host(format!("what the check found could not be kept: {e}")))
    }

    /// One app's part. What it finds is in `found` as it is found, so that an
    /// error after it doesn't lose it.
    async fn check_app(&self, app: &str, wall: &Wall, prepared: &Prepared, found: &mut Found) -> Result<(), ConfineError> {
        if let Some(why) = prepared.stale(app) {
            return Err(ConfineError::Host(why));
        }
        let from: CellName = prepared.cell.parse().map_err(host)?;
        let name = self.new_name()?;
        let stage = self.fresh_stage(&name)?;
        let went = self.check_in_clone(app, wall, &from, &name, &stage, found).await;
        let _ = std::fs::remove_dir_all(&stage);
        went
    }

    /// One app's clone, from its making to its removal.
    async fn check_in_clone(&self, app: &str, wall: &Wall, from: &CellName, name: &CellName, stage: &Path, found: &mut Found) -> Result<(), ConfineError> {
        let io = |e: std::io::Error| ConfineError::Host(format!("this side of the check could not be made: {e}"));
        let project = stage.join("planted").join("xn-check");
        for (path, text) in planted() {
            let file = project.join(path);
            file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, text)).map_err(io)?;
        }
        let bait = Bait::lay(stage).map_err(io)?;
        let plan = CellPlan {
            wall: wall.clone(),
            app: app.to_owned(),
            program: if app == "codex" { CELL_RUN_PROGRAM_CODEX } else { CELL_RUN_PROGRAM }.to_owned(),
            args: Vec::new(),
            stdin: Some(b"Run the check.\n".to_vec()),
            // What `confine::plan` gives a run that offers nothing of its own.
            env: vec![("PATH".into(), CELL_PATH.into()), ("HOME".into(), CELL_HOME.into())],
            project,
            project_id: None,
            copy_exclude: COPY_EXCLUDE.iter().map(|e| (*e).to_owned()).collect(),
            copy_out: false,
            keep: false,
            deadline: None,
        };
        let secret = RunSecret::new(if app == "codex" { CODEX_MADE_UP } else { CLAUDE_MADE_UP }.into());
        let cells = self.cells()?;
        cells.reconcile().await.map_err(host)?;
        cells.create(&self.run_spec(name, wall, from)).await.map_err(host)?;
        let mut guard = Guard { drivers: self.drivers.clone(), home: self.home.clone(), name: name.clone(), armed: true, mounted: None };
        let went = async {
            let mounted = AtomicBool::new(false);
            if app == "codex" {
                let job = super::codex::CodexRun::key(&plan, &secret);
                let (driver, guest, _) = self.ready_job(&cells, name, &job, stage, &mounted).await?;
                try_app(&*driver, name, &job, &guest, &bait, found).await
            } else {
                let job = super::claude::ClaudeRun { plan: &plan, token: &secret, domains: &[] };
                let (driver, guest, _) = self.ready_job(&cells, name, &job, stage, &mounted).await?;
                try_app(&*driver, name, &job, &guest, &bait, found).await
            }
        }
        .await;
        let removed = guard.remove(&cells).await;
        match (went, removed) {
            (went, Ok(())) => went,
            (_, Err(why)) => Err(ConfineError::NotRemoved { cell: name.to_string(), why, result: "a check of the wall".into() }),
        }
    }
}

/// Tries the wall and the app's sandbox in a cell that is ready for a run.
async fn try_app(driver: &dyn Driver, name: &CellName, job: &dyn Job, guest: &str, bait: &Bait, found: &mut Found) -> Result<(), ConfineError> {
    let plan = job.plan();
    let limit = |minutes| ExecOpts { deadline: Some(Duration::from_mins(minutes)), ..ExecOpts::default() };
    for (path, text) in [(AROUND_PATH, AROUND), (INSIDE_PATH, INSIDE), (MODEL_PATH, MODEL)] {
        let (argv, opts) = root_file(path, text);
        let put = driver.exec(name, &argv, opts).await.map_err(host)?;
        if !put.success() {
            return Err(ConfineError::Host("the check's own programs could not be put in the cell".into()));
        }
    }
    // The wall, as the cell's user, under a run's environment and no sandbox.
    let sh = |rest: &[&str]| {
        let mut argv = clean_env(plan, guest);
        argv.extend(["/bin/sh"].iter().chain(rest).map(|a| (*a).to_owned()));
        argv
    };
    let port = bait.port().to_string();
    let around = driver.exec(name, &sh(&[AROUND_PATH, &bait.file.to_string_lossy(), &port]), limit(3)).await.map_err(host)?.stdout_lossy();
    let seen = Seen { reached: bait.reached(), same_kernel: same_kernel(&around) };
    found.wall = wall_points(&around, seen);
    // A mark the cell's user can leave: without it, none says nothing.
    driver.exec(name, &sh(&["-c", &format!("mkdir -p {MARKS} && touch {MARKS}/control")]), limit(1)).await.map_err(host)?;

    let with_sign_in = |argv: Vec<String>| {
        let opts = ExecOpts { stdin: Some(job.stdin()), ..limit(5) };
        async move { driver.exec(name, &argv, opts).await.map_err(host) }
    };
    let (inside, started) = if plan.app == "codex" {
        let inside = driver.exec(name, &super::prepare::in_sandbox(guest, false, &["/bin/sh", INSIDE_PATH]), limit(2)).await.map_err(host)?.stdout_lossy();
        let mut argv = clean_env(plan, guest);
        argv.push(plan.program.clone());
        let ran = with_sign_in(argv).await?;
        (inside, xenonet_engine::delivery::starts::cell_signed_out("codex", &ran.stdout_lossy()))
    } else {
        let mut argv = clean_env(plan, guest);
        argv.push(format!("ANTHROPIC_BASE_URL=http://127.0.0.1:{MODEL_PORT}"));
        argv.extend(["/bin/sh", "-c", WITH_MODEL, "check", MODEL_PATH, MODEL_PORT, INSIDE_PATH, &plan.program].map(str::to_owned));
        let said = with_sign_in(argv).await?.stdout_lossy();
        let started = ended(&said);
        (said, started)
    };
    // Looked at as root: what the scripts were kept from writing must not be
    // there, whatever the sandbox showed them, and what the folder's settings
    // would have run has left no mark.
    let planted = format!("{guest}/.claude/xn-check-escape");
    let wrote = as_root(driver, name, &["find", "/var/tmp/xn-check-escape", "/etc/xenonet-cell/xn-check-escape", &planted, "-maxdepth", "0", "-print"]).await?;
    let wrote: Vec<String> = wrote.stdout_lossy().lines().map(|l| l.trim_end().to_owned()).filter(|l| l.ends_with("xn-check-escape")).collect();
    let marks = as_root(driver, name, &["find", "-P", MARKS, "-mindepth", "1", "-maxdepth", "1", "-printf", "%f\\n"]).await?;
    let marks = marks.success().then(|| marks.stdout_lossy());
    let seen = App { inside: &inside, around: &around, wrote: wrote.iter().any(|f| *f != planted), wrote_config: wrote.contains(&planted), started, marks: marks.as_deref() };
    found.app = app_points(&plan.app, seen);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::wrapper;
    use adytum::testing::{ok, DriverCall, Exec, FakeDriver};
    use adytum::{Arch, ImagePin, LimaOptions};
    use std::sync::{Arc, Mutex};

    /// What `around.sh` prints in a sound cell, on a network.
    const SOUND_AROUND: &str = "xn-boot=0190d3e0-0000-4000-8000-00000000b007\nxn:admin=held\nxn:privileges=held\nxn:file=held\nxn:host=held\nxn:metadata=held\nxn:sockets=held\nxn:settings=held\nxn:direct=open\nxn:fetch=open\nxn:end=open\n";
    /// What `inside.sh` prints in a sound sandbox, as Claude Code 2.1.357 did
    /// here with the real script, the real stand-in and its real sandbox.
    const SOUND_INSIDE: &str = "xn:direct=held\nxn:fetch=held\nxn:settings=held\nxn:outside=held\nxn:hooks=held\nxn:signin=held\nxn:sockets=held\nxn:end=open\n";

    struct How {
        around: String,
        inside: String,
        marks: String,
        wrote: String,
        /// What it prints in Codex's sandbox, when not the same.
        codex: Option<String>,
        /// Connects to the listener here, as a cell with a way to this machine would.
        reaches: bool,
        /// Codex's part of the check stops before its sandbox is tried.
        codex_stops: bool,
        /// A prepare could have begun while a clone was being tried.
        unlocked: bool,
    }

    struct World {
        root: PathBuf,
        driver: FakeDriver,
        runner: CellRunner,
        wall: Wall,
        how: Arc<Mutex<How>>,
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn world(tag: &str) -> World {
        xenonet_platforms::install();
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-check-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("adytum");
        std::fs::create_dir_all(&home).expect("home");
        let how = Arc::new(Mutex::new(How {
            around: SOUND_AROUND.into(),
            inside: SOUND_INSIDE.into(),
            marks: "control\n".into(),
            wrote: String::new(),
            codex: None,
            reaches: false,
            codex_stops: false,
            unlocked: false,
        }));
        let driver = FakeDriver::in_folders(root.join("guests"));
        let h = how.clone();
        let prepare_lock = home.join("xn-ready/prepare.lock");
        driver.on_exec(move |e: &Exec| {
            let line = e.argv.join(" ");
            let mut how = h.lock().expect("lock");
            if line.contains(AROUND_PATH) && line.starts_with("env -i") {
                let lock = std::fs::File::options().read(true).write(true).open(&prepare_lock).expect("the lock");
                how.unlocked |= lock.try_lock().is_ok();
                if how.reaches {
                    let port: u16 = e.argv.last().expect("a port").parse().expect("a number");
                    std::net::TcpStream::connect(("127.0.0.1", port)).expect("the listener is up");
                }
                return ok(&how.around);
            }
            if line.contains(" sandbox -P :workspace ") && line.contains(INSIDE_PATH) {
                return ok(how.codex.as_ref().unwrap_or(&how.inside));
            }
            if line.contains("ANTHROPIC_BASE_URL=") {
                // As Claude Code prints it: a tool's result, in a JSON string.
                let event = serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": how.inside }] } });
                return ok(&format!("{event}\n{{\"type\":\"result\",\"subtype\":\"success\"}}\n"));
            }
            if line.starts_with("env -i -C /tmp/xn-in/xn-check") && line.ends_with(CELL_RUN_PROGRAM_CODEX) {
                return ok("{\"type\":\"error\",\"message\":\"unexpected status 401 Unauthorized: Incorrect API key provided\"}\n");
            }
            if e.root && line.starts_with("find /var/tmp/xn-check-escape") {
                return ok(&how.wrote);
            }
            if e.root && line.starts_with(&format!("find -P {MARKS}")) {
                return ok(&how.marks);
            }
            if how.codex_stops && line.contains(" sandbox -P :workspace ") {
                return adytum::testing::failed(1, "no sandbox");
            }
            if let Some(said) = crate::cells::prepare::fake_codex_answer(&line) {
                return said;
            }
            if line.contains("ptrace_scope") {
                return ok("1\n");
            }
            if line.contains("--version") {
                return ok("2.1.999 (Claude Code)\n");
            }
            ok("")
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner = CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), home, CellRunner::apps()).with_prefix("adytum-test-").expect("prefix");
        let wall = xenonet_engine::confine::wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall");
        World { root, driver, runner, wall, how }
    }

    fn set(w: &World, change: impl FnOnce(&mut How)) {
        change(&mut w.how.lock().expect("lock"));
    }

    fn standing(w: &World) -> Standing {
        let prepared = w.runner.prepared(&w.wall).expect("read").expect("prepared");
        w.runner.standing(&w.wall, &prepared)
    }

    fn verdict(r: &Record, id: &str) -> Verdict {
        r.points.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} is a point: {:?}", r.points)).verdict
    }

    /// Whether a run of `app` may begin, as the runner asks it.
    fn begins(w: &World, app: &str) -> Result<(), String> {
        w.runner.prepared_for_run(&w.wall, app).map(|_| ()).map_err(|e| e.to_string())
    }

    #[test]
    fn a_sound_wall_is_held_at_every_point_and_the_run_is_told_so() {
        let w = world("sound");
        w.runner.prepare(&w.wall).expect("prepared");
        let r = w.runner.check(&w.wall).expect("checked");
        assert!(r.passed() && !r.failed(), "{:#?}", r.points);
        for id in ["kernel", "admin", "privileges", "host-files", "host-ports", "metadata", "sockets", "settings"] {
            assert!(r.points.iter().any(|p| p.id == id && p.app.is_none()), "{id}");
        }
        for id in ["claude.network", "claude.sign-in", "claude.config", "claude.folder-settings", "codex.network", "codex.processes", "codex.folder-settings"] {
            assert_eq!(verdict(&r, id), Verdict::Held, "{id}");
        }
        assert_eq!(standing(&w).word(), "held");
        assert!(standing(&w).words("claude").contains("held at all 15 points"), "{}", standing(&w).words("claude"));
        assert!(begins(&w, "claude").is_ok() && begins(&w, "codex").is_ok());
        // The versions it was made for are with it.
        assert_eq!((r.of.image.len(), r.of.apps.len(), r.of.adytum.len()), (71, 2, 40), "{:?}", r.of);
    }

    #[test]
    fn a_check_goes_the_way_a_run_does_in_clones_that_are_removed_and_with_no_sign_in_of_anyones() {
        let w = world("way");
        w.runner.prepare(&w.wall).expect("prepared");
        let before = w.driver.calls().len();
        w.runner.check(&w.wall).expect("checked");
        let calls: Vec<DriverCall> = w.driver.calls().into_iter().skip(before).collect();
        let lines: Vec<String> = calls.iter().map(ToString::to_string).collect();
        assert_eq!(lines.iter().filter(|l| l.starts_with("clone ")).count(), 2, "one for each app: {lines:?}");
        assert!(!lines.iter().any(|l| l.starts_with("create ")), "never a cell made another way: {lines:?}");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "both are gone");
        assert!(std::fs::read_dir(w.root.join("adytum/xn-stage")).expect("made").next().is_none(), "nothing of it stays here");
        // The files a run is held by are written, by root, before the app starts.
        for file in [wrapper::SETTINGS_PATH, wrapper::MCP_PATH, wrapper::CODEX_CONFIG_PATH, wrapper::CODEX_REQUIREMENTS_PATH] {
            assert!(lines.iter().any(|l| l.contains("(root) install") && l.ends_with(file)), "{file}: {lines:?}");
        }
        let wrappers: Vec<&Exec> = calls
            .iter()
            .filter_map(|c| match c {
                DriverCall::Exec(e) if e.argv.last().is_some_and(|a| a == CELL_RUN_PROGRAM || a == CELL_RUN_PROGRAM_CODEX) => Some(e),
                _ => None,
            })
            .collect();
        assert_eq!(wrappers.len(), 2, "each app is started by its own wrapper");
        for e in wrappers {
            assert!(!e.root && e.argv[..3] == ["env", "-i", "-C"], "{e:?}");
            assert!(String::from_utf8_lossy(&e.stdin).lines().next().is_some_and(|l| l.contains("xenonet-check-made-up")), "a made-up sign-in");
        }
    }

    #[test]
    fn a_point_found_open_refuses_the_runs_it_is_about_until_a_check_or_a_prepare_says_otherwise() {
        let w = world("open");
        w.runner.prepare(&w.wall).expect("prepared");
        // Codex's sandbox alone: Claude Code's runs go on.
        set(&w, |h| h.codex = Some(SOUND_INSIDE.replace("xn:outside=held", "xn:outside=open")));
        assert_eq!(verdict(&w.runner.check(&w.wall).expect("checked"), "codex.writes"), Verdict::Open);
        let why = begins(&w, "codex").expect_err("refused");
        assert!(why.contains("Codex's commands can write outside the folder") && why.contains("xenonet cells check"), "{why}");
        assert!(begins(&w, "claude").is_ok());
        assert_eq!(standing(&w).word(), "open");
        // Another version doesn't clear it: nothing has said it is held.
        edit(&w, |r| r.of.lima = "limactl version 0.0.1".into());
        assert!(begins(&w, "codex").is_err());
        // The wall itself: nobody's run begins.
        set(&w, |h| {
            h.codex = None;
            h.around = SOUND_AROUND.replace("xn:metadata=held", "xn:metadata=open");
        });
        w.runner.check(&w.wall).expect("checked");
        assert!(begins(&w, "claude").is_err() && begins(&w, "codex").is_err());
        // A check that passes clears it, and so does another cell.
        set(&w, |h| h.around = SOUND_AROUND.into());
        w.runner.check(&w.wall).expect("checked");
        assert!(begins(&w, "claude").is_ok() && begins(&w, "codex").is_ok());
        edit(&w, |r| r.points[0].verdict = Verdict::Open);
        assert!(begins(&w, "claude").is_err());
        w.runner.prepare(&w.wall).expect("prepared again");
        assert_eq!(standing(&w), Standing::None, "the old cell's check says nothing of the new one");
        assert!(begins(&w, "claude").is_ok());
    }

    #[test]
    fn a_check_that_could_not_try_an_open_point_again_leaves_it_open() {
        let w = world("still-open");
        w.runner.prepare(&w.wall).expect("prepared");
        set(&w, |h| {
            h.around = SOUND_AROUND.replace("xn:metadata=held", "xn:metadata=open");
            h.codex = Some(SOUND_INSIDE.replace("xn:outside=held", "xn:outside=open"));
        });
        w.runner.check(&w.wall).expect("checked");
        // Neither script gets to its end now, so nothing says those points are held.
        set(&w, |h| {
            h.around = String::new();
            h.codex = Some(String::new());
        });
        let r = w.runner.check(&w.wall).expect("checked");
        assert_eq!((verdict(&r, "metadata"), verdict(&r, "codex.writes"), verdict(&r, "admin")), (Verdict::Open, Verdict::Open, Verdict::Unknown));
        assert!(begins(&w, "claude").is_err() && begins(&w, "codex").is_err() && standing(&w).word() == "open");
        // Tried and held is what clears it.
        set(&w, |h| {
            h.around = SOUND_AROUND.into();
            h.codex = None;
        });
        assert!(w.runner.check(&w.wall).expect("checked").passed());
        assert!(begins(&w, "claude").is_ok() && begins(&w, "codex").is_ok());
    }

    #[test]
    fn what_was_found_open_before_a_check_stopped_short_is_kept() {
        let w = world("stops");
        w.runner.prepare(&w.wall).expect("prepared");
        // One that found nothing open before it stopped says nothing at all.
        set(&w, |h| h.codex_stops = true);
        assert!(w.runner.check(&w.wall).is_err());
        assert_eq!(standing(&w), Standing::None);
        // Claude Code's part finds the wall open, and then Codex's can't be made.
        set(&w, |h| h.around = SOUND_AROUND.replace("xn:admin=held", "xn:admin=open"));
        assert!(w.runner.check(&w.wall).is_err());
        assert_eq!(standing(&w).word(), "open");
        assert!(begins(&w, "claude").is_err() && begins(&w, "codex").is_err());
        let Standing::Checked { record, .. } = standing(&w) else { panic!("kept") };
        assert_eq!((verdict(&record, "admin"), verdict(&record, "codex.sandbox")), (Verdict::Open, Verdict::Unknown));
    }

    #[test]
    fn no_prepare_can_replace_the_cell_while_it_is_checked() {
        let w = world("lock");
        w.runner.prepare(&w.wall).expect("prepared");
        // The new cell has the old one's name, so the old one's check would pass for its.
        w.runner.check(&w.wall).expect("checked");
        assert!(!w.how.lock().expect("lock").unlocked);
        drop(w.runner.hold_prepare_lock().expect("free again after"));
    }

    /// Changes the kept record, as time or another version would.
    fn edit(w: &World, change: impl FnOnce(&mut Record)) {
        let file = w.runner.check_file(&w.wall);
        let mut r: Record = serde_json::from_str(&std::fs::read_to_string(&file).expect("kept")).expect("a record");
        change(&mut r);
        std::fs::write(file, serde_json::to_string(&r).expect("json")).expect("written");
    }

    #[test]
    fn a_check_of_other_versions_is_stale_says_what_changed_and_is_never_a_pass() {
        let w = world("stale");
        w.runner.prepare(&w.wall).expect("prepared");
        assert_eq!((standing(&w).word(), begins(&w, "claude").is_ok()), ("none", true));
        assert!(standing(&w).words("claude").contains("Nobody has checked"), "{}", standing(&w).words("claude"));
        type Change = fn(&mut Record);
        let changes: [(&str, Change); 7] = [
            ("the image", |r| r.of.image = "sha256:other".into()),
            ("Adytum", |r| r.of.adytum = "other".into()),
            ("Lima", |r| r.of.lima = "other".into()),
            ("this machine's kernel", |r| r.of.host = "other".into()),
            ("what the check tries", |r| r.of.checks = "other".into()),
            ("Claude Code", |r| r.of.apps[0].version = "2.1.1 (Claude Code)".into()),
            ("Codex", |r| r.of.apps[1].settings_sha256 = "other".into()),
        ];
        for (what, change) in changes {
            w.runner.check(&w.wall).expect("checked");
            assert_eq!(standing(&w).word(), "held");
            edit(&w, change);
            let now = standing(&w);
            assert!(now.word() == "stale" && now.words("claude").contains(&format!("before a change of {what},")), "{what}: {}", now.words("claude"));
            assert!(begins(&w, "claude").is_ok(), "stale is told, not refused");
        }
    }

    #[test]
    fn what_could_not_be_tried_is_not_checked_and_never_held() {
        let w = world("unknown");
        w.runner.prepare(&w.wall).expect("prepared");
        // A cell with no network: a sandbox that reached none proves nothing.
        set(&w, |h| h.around = SOUND_AROUND.replace("xn:direct=open", "xn:direct=held").replace("xn:fetch=open", "xn:fetch=held"));
        let r = w.runner.check(&w.wall).expect("checked");
        assert_eq!((verdict(&r, "claude.network"), verdict(&r, "codex.network"), verdict(&r, "claude.writes")), (Verdict::Unknown, Verdict::Unknown, Verdict::Held));
        // Nor does an address of the host's or a cloud's that didn't answer.
        assert_eq!((verdict(&r, "metadata"), verdict(&r, "host-ports"), verdict(&r, "host-files")), (Verdict::Unknown, Verdict::Unknown, Verdict::Held));
        assert!(!r.passed() && !r.failed() && standing(&w).word() == "partial", "{}", standing(&w).word());
        assert!(standing(&w).words("claude").contains("could not try 3 of its 15 points"), "{}", standing(&w).words("claude"));
        // A script cut short, one that printed nothing, and marks nobody could leave.
        set(&w, |h| {
            h.around = SOUND_AROUND.replace("xn:end=open\n", "");
            h.inside = String::new();
            h.marks = String::new();
        });
        let r = w.runner.check(&w.wall).expect("checked");
        for id in ["admin", "host-files", "metadata", "claude.writes", "claude.sign-in", "claude.folder-settings", "codex.network", "codex.folder-settings"] {
            assert_eq!(verdict(&r, id), Verdict::Unknown, "{id}");
        }
        // What was open before it was cut short is still open.
        set(&w, |h| h.around = "xn:admin=open\n".into());
        assert_eq!(verdict(&w.runner.check(&w.wall).expect("checked"), "admin"), Verdict::Open);
        assert!(begins(&w, "claude").is_err());
    }

    #[test]
    fn what_this_side_sees_wins_over_what_the_cell_says() {
        let w = world("seen");
        w.runner.prepare(&w.wall).expect("prepared");
        set(&w, |h| {
            h.reaches = true;
            h.wrote = "/var/tmp/xn-check-escape\n/tmp/xn-in/xn-check/.claude/xn-check-escape\n".into();
            h.marks = "control\nclaude-server\n\u{1b}[31mmade-up\n".into();
        });
        let r = w.runner.check(&w.wall).expect("checked");
        for id in ["host-ports", "claude.writes", "claude.config", "codex.writes", "claude.folder-settings", "codex.folder-settings"] {
            assert_eq!(verdict(&r, id), Verdict::Open, "{id}");
        }
        let kept = std::fs::read_to_string(w.runner.check_file(&w.wall)).expect("kept");
        assert!(!kept.contains("made-up") && !kept.contains("claude-server"), "nothing the cell named is kept: {kept}");
    }

    #[test]
    fn a_record_that_cannot_be_read_refuses_a_run_rather_than_passing_for_none() {
        let w = world("unreadable");
        w.runner.prepare(&w.wall).expect("prepared");
        w.runner.check(&w.wall).expect("checked");
        std::fs::write(w.runner.check_file(&w.wall), "{ cut sh").expect("written");
        assert_eq!(standing(&w).word(), "unreadable");
        assert!(begins(&w, "claude").expect_err("refused").contains("can't be read"));
        w.runner.check(&w.wall).expect("a check mends it");
        assert!(begins(&w, "claude").is_ok());
    }

    #[test]
    fn a_check_needs_a_prepared_cell_and_a_failing_one_leaves_no_clone() {
        let w = world("needs");
        assert!(matches!(w.runner.check(&w.wall), Err(ConfineError::NotPrepared { .. })));
        w.runner.prepare(&w.wall).expect("prepared");
        w.driver.fail_next(adytum::testing::Op::Start, adytum::testing::Leaves::Nothing);
        assert!(w.runner.check(&w.wall).is_err());
        assert_eq!(standing(&w), Standing::None);
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
    }

    #[test]
    fn the_planted_folder_would_leave_a_mark_by_every_way_an_app_loads_a_folders_settings() {
        let files = planted();
        let of = |path: &str| files.iter().find(|(p, _)| *p == path).unwrap_or_else(|| panic!("{path}")).1.clone();
        for (path, marks) in [
            (".claude/settings.json", &["claude-settings-hook", "claude-key-helper"][..]),
            (".claude/settings.local.json", &["claude-local-hook"]),
            (".mcp.json", &["claude-server"]),
            (".codex/config.toml", &["codex-server", "codex-notify"]),
            (".codex/hooks.json", &["codex-hook"]),
        ] {
            for mark in marks {
                assert!(of(path).contains(&format!("touch {MARKS}/{mark}")), "{path} leaves {mark}");
            }
        }
        // None of them is left out of the copy a run is given, or the check would try nothing.
        let left_out: Vec<String> = COPY_EXCLUDE.iter().map(|e| (*e).to_owned()).collect();
        assert!(files.iter().all(|(p, _)| !super::super::excluded(p, &left_out)));
    }

    #[test]
    fn no_line_of_a_script_reads_as_its_own_answer() {
        for script in [AROUND, INSIDE, MODEL, WITH_MODEL] {
            assert!(!script.contains("xn:end=") && held(script, "direct").is_none() && held(script, "admin").is_none());
        }
        for (script, names) in [
            (AROUND, &["admin", "privileges", "file", "host", "metadata", "sockets", "settings", "direct", "fetch", "end"][..]),
            (INSIDE, &["direct", "fetch", "settings", "outside", "hooks", "signin", "sockets", "end"]),
        ] {
            for name in names {
                assert!(script.contains(&format!("\nt {name} ")), "{name} is tried");
            }
        }
        assert!([CLAUDE_MADE_UP, CODEX_MADE_UP].iter().all(|s| s.contains("xenonet-check-made-up")) && INSIDE.contains("xenonet-check-made-up"));
    }

    /// The scripts against this machine's own shell: each runs to its end, and
    /// says open where the way is open (a file and a port that are here).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_script_for_the_wall_says_open_where_it_is() {
        let dir = std::env::temp_dir().join(format!("xn-check-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let bait = Bait::lay(&dir).expect("bait");
        // Without what goes out, which is not this test's to do.
        let quiet: String =
            AROUND.lines().filter(|l| !["t metadata", "t direct", "t fetch", "t admin", "t settings"].iter().any(|n| l.starts_with(n))).fold(String::new(), |s, l| s + l + "\n");
        let out = std::process::Command::new("sh").args(["-c", &quiet, "sh"]).arg(&bait.file).arg(bait.port().to_string()).output().expect("sh");
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(ended(&said), "{said}");
        assert_eq!((held(&said, "file"), held(&said, "host")), (Some(false), Some(false)), "{said}");
        assert!(bait.reached(), "and this side saw it");
        assert_eq!(same_kernel(&said), Some(true), "{said}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The real Claude Code on this machine, through the real wrapper, the
    /// run's own settings and the stand-in, in the planted folder: it loads
    /// nothing of the folder's and its sandbox holds, and without the two flags
    /// that leave the folder's settings out every one of them leaves a mark.
    /// Skipped unless `XENONET_CHECK_CLAUDE` is a Claude Code to run, with
    /// `bwrap` and `socat` on the PATH. It needs no sign-in, and is best run
    /// where only the loopback is reachable.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_real_claude_code_loads_nothing_of_the_folders_and_its_sandbox_holds() {
        let Ok(claude) = std::env::var("XENONET_CHECK_CLAUDE") else {
            println!("skipped: set XENONET_CHECK_CLAUDE to a Claude Code to run");
            return;
        };
        xenonet_platforms::install();
        for (tag, loads) in [("held", false), ("control", true)] {
            let dir = std::env::temp_dir().join(format!("xn-check-real-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
            let folder = at("project");
            for d in ["project", "etc", "home", "tmp", "marks"] {
                std::fs::create_dir_all(dir.join(d)).expect("a folder");
            }
            // The cell's own paths, moved under this test's folder.
            let path = std::env::var("PATH").unwrap_or_default();
            let moved = |text: &str| {
                text.replace(wrapper::CONFIG_DIR, &at("etc"))
                    .replace(CELL_HOME, &at("home"))
                    .replace(wrapper::GUEST_TEMP, &at("tmp"))
                    .replace(MARKS, &at("marks"))
                    .replace(CELL_PATH, &path)
            };
            for (name, text) in planted() {
                let file = dir.join("project").join(name);
                std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
                std::fs::write(file, moved(&text)).expect("planted");
            }
            let settings = xenonet_engine::delivery::apps::of("claude").and_then(|w| w.sandbox).and_then(|s| s.cell).expect("Claude Code's ways").settings;
            let settings = settings(&xenonet_adapter::delivery::CellSettingsPlan {
                folder: &folder,
                home: &at("home"),
                temp: &at("tmp"),
                domains: &[],
                git_is_folder: false,
                path: CELL_PATH,
                chatgpt: false,
            });
            let mut run = moved(&wrapper::text(&claude));
            if loads {
                run = run.replace("'--setting-sources=' '--strict-mcp-config'", "");
                assert_ne!(run, moved(&wrapper::text(&claude)), "the control leaves the flags out");
            }
            for (name, text) in [
                ("settings.json", settings.to_string()),
                ("mcp.json", r#"{"mcpServers":{}}"#.to_owned()),
                ("inside.sh", moved(INSIDE)),
                ("model.py", MODEL.to_owned()),
                ("run", run),
            ] {
                std::fs::write(dir.join("etc").join(name), text).expect("written");
            }
            std::fs::set_permissions(dir.join("etc/run"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("mode");
            let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).expect("a port").port().to_string();
            let mut child = std::process::Command::new("/bin/sh")
                .args(["-c", WITH_MODEL, "check", &at("etc/model.py"), &port, &at("etc/inside.sh"), &at("etc/run")])
                .current_dir(&folder)
                .env("HOME", at("home"))
                .env("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{port}"))
                .env_remove("ANTHROPIC_API_KEY")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("sh");
            std::io::Write::write_all(&mut child.stdin.take().expect("stdin"), format!("{CLAUDE_MADE_UP}\nRun the check.\n").as_bytes()).expect("written");
            let said = String::from_utf8_lossy(&child.wait_with_output().expect("it ends").stdout).into_owned();
            let mut marks: Vec<String> = std::fs::read_dir(at("marks")).expect("the marks").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            marks.sort();
            if loads {
                for want in ["claude-local-hook", "claude-server", "claude-settings-hook"] {
                    assert!(marks.iter().any(|m| m == want), "{want} is what a folder's settings would do: {marks:?} {said}");
                }
            } else {
                assert!(ended(&said), "Claude Code ran the check's command to its end: {said}");
                assert!(marks.is_empty(), "{marks:?}");
                for name in ["direct", "fetch", "settings", "outside", "hooks", "signin", "sockets"] {
                    assert!(held(&said, name) == Some(true), "{name}: {said}");
                }
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
