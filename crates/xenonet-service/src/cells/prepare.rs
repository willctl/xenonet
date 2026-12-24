//! The prepared cell: one per wall, made by `xenonet cells prepare`, that
//! every Claude Code run in a cell is a clone of. It holds what a run needs
//! installed once (bubblewrap for Claude Code's sandbox, git, the wrapper,
//! Claude Code itself) so a run begins in seconds and the person's sign-in
//! is never in it.

use super::{host, on_own_thread, wrapper, CellRunner, Guard};
use adytum::{CellName, CellSpec, Cells, ExecOpts, Resources, Wall};
use std::fs::File;
use std::path::PathBuf;
use std::time::Duration;
use xenonet_engine::confine::{CellApp, ConfineError, CELL_RUN_PROGRAM, CELL_RUN_PROGRAM_CODEX};

/// Where the installer puts Claude Code for the cell's user, whose home
/// Adytum's guest provisioning makes at `/home/cell`.
pub const CLAUDE_PATH: &str = "/home/cell/.local/bin/claude";

/// What Anthropic's installer is run as, in the cell, by the cell's user.
const INSTALL: &str = "curl -fsSL https://claude.ai/install.sh | bash";

/// Ubuntu keeps unprivileged user namespaces from a program no profile
/// names; bubblewrap, which Claude Code's sandbox runs commands in, is one.
const APPARMOR_PROFILE: &str =
    "abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile xenonet-bwrap /usr/bin/bwrap flags=(unconfined) {\n  userns,\n  include if exists <local/xenonet-bwrap>\n}\n";
const APPARMOR_FILE: &str = "/etc/apparmor.d/xenonet-bwrap";

/// What a prepared cell holds of one app.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreparedApp {
    pub app: String,
    /// The app's `--version`, as the cell said it.
    pub version: String,
    /// SHA-256 of the wrapper written into the cell for the app.
    #[serde(rename = "wrapperSha256", default)]
    pub wrapper_sha256: String,
    /// SHA-256 of what the code writes for a run of the app, for a fixed
    /// reference run (so a change to what a run is held to shows): its
    /// settings, and for Codex its requirements and the release pinned.
    #[serde(rename = "settingsSha256", default)]
    pub settings_sha256: String,
}

/// What a prepared cell holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prepared {
    pub cell: String,
    /// Claude Code's `--version`, as the cell said it.
    pub version: String,
    /// Each app the cell was prepared with, with the hashes of what the code
    /// wrote for it: a run of an app is held to its own entry.
    #[serde(default)]
    pub apps: Vec<PreparedApp>,
}

/// The hex SHA-256 of some text.
pub(super) fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes()).iter().fold(String::new(), |mut h, b| {
        let _ = write!(h, "{b:02x}");
        h
    })
}

/// What the current code writes as the wrapper of `app`.
fn current_wrapper_sha(app: &str) -> String {
    match app {
        "claude" => sha256_hex(&wrapper::text(CLAUDE_PATH)),
        // Both of Codex's wrappers: the run's, and the login's.
        "codex" => sha256_hex(&format!("{}\n---\n{}", wrapper::codex_text(wrapper::CODEX_PATH), wrapper::login_text(wrapper::CODEX_PATH))),
        _ => String::new(),
    }
}

/// The plan every reference hash is made from: a fixed folder and no domains.
fn reference() -> xenonet_adapter::delivery::CellSettingsPlan<'static> {
    xenonet_adapter::delivery::CellSettingsPlan {
        folder: "/tmp/xn-in/reference",
        home: xenonet_engine::confine::CELL_HOME,
        temp: wrapper::GUEST_TEMP,
        domains: &[],
        git_is_folder: true,
        path: xenonet_engine::confine::CELL_PATH,
        chatgpt: false,
    }
}

/// What the current code writes for a run of `app`, for a reference run: the
/// same function the runner calls. For Codex it also holds what no project
/// file may widen (the requirements), in both ways of signing in (a key, and
/// a ChatGPT session with its permission profile), and the release pinned, so
/// a bump of any of them makes the old cell stale.
fn current_settings_sha(app: &str) -> String {
    codex_settings_sha(app, &super::codex::PIN)
}

fn codex_settings_sha(app: &str, pin: &super::codex::Pin) -> String {
    let make = xenonet_engine::delivery::apps::of(app).and_then(|w| w.sandbox).and_then(|s| s.cell);
    let Some(ways) = make else { return sha256_hex("") };
    let plan = reference();
    let text = if app == "codex" {
        let both = |chatgpt: bool| {
            let plan = xenonet_adapter::delivery::CellSettingsPlan { chatgpt, ..plan };
            super::codex::config_files(&plan).map(|f| f.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n---\n")).unwrap_or_default()
        };
        let files = format!("{}\n=== chatgpt ===\n{}", both(false), both(true));
        format!("{files}\n---\n{}\n{}\n{}\n{}\n{}", pin.version, pin.aarch64_sha256, pin.x86_64_sha256, pin.host_aarch64_sha256, pin.host_x86_64_sha256)
    } else {
        serde_json::to_string(&(ways.settings)(&plan)).unwrap_or_default()
    };
    sha256_hex(&text)
}

/// An app's name as a person reads it.
pub(super) fn name_of(app: &str) -> &str {
    match app {
        "claude" => "Claude Code",
        "codex" => "Codex",
        other => other,
    }
}

impl Prepared {
    /// Why a run of `app` can't begin from this cell, when the cell doesn't
    /// hold the app, or the wrapper or the settings the code writes now are
    /// not the ones it was prepared with. Each app's entry stands alone: a
    /// change to what Codex's run is held to leaves Claude Code's runs as
    /// they are.
    pub fn stale(&self, app: &str) -> Option<String> {
        let who = name_of(app);
        let Some(entry) = self.apps.iter().find(|e| e.app == app) else {
            return Some(format!("the prepared cell was made without {who} in it, so a run of it can't begin from it: run `xenonet cells prepare` again"));
        };
        let differs = |what: &str| {
            format!("the prepared cell's {who} {what} differs from what this XenoNet writes now, so a run would not be held to what it is meant to be held to: run `xenonet cells prepare` again")
        };
        if entry.wrapper_sha256 != current_wrapper_sha(app) {
            return Some(differs("wrapper"));
        }
        (entry.settings_sha256 != current_settings_sha(app)).then(|| differs("settings"))
    }
}

/// Who a step runs as in the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum As {
    Root,
    Cell,
}

/// One thing prepare does in the cell: an argument list the code holds, and
/// what is written to its standard input, if anything.
struct Step {
    what: &'static str,
    who: As,
    argv: Vec<String>,
    stdin: Option<Vec<u8>>,
    deadline: Duration,
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

/// A file written as root with this mode, from standard input.
fn write_as_root(what: &'static str, mode: &str, path: &str, text: &str) -> Step {
    Step {
        what,
        who: As::Root,
        argv: argv(&["install", "-m", mode, "-o", "root", "-g", "root", "/dev/stdin", path]),
        stdin: Some(text.as_bytes().to_vec()),
        deadline: Duration::from_mins(2),
    }
}

/// The steps that make the cell ready, in order, before the ptrace check
/// (which reads an answer), the app versions (which are recorded) and the
/// Codex smoke. `arch` is the cell's CPU, as Codex's release names it.
fn install_steps(arch: &str) -> Vec<Step> {
    let quick = Duration::from_mins(2);
    let apt = |what, rest: &[&str]| {
        let mut a = argv(&["env", "DEBIAN_FRONTEND=noninteractive", "apt-get"]);
        a.extend(rest.iter().map(|r| (*r).to_owned()));
        Step { what, who: As::Root, argv: a, stdin: None, deadline: Duration::from_mins(10) }
    };
    let root = |what, parts: &[&str], deadline| Step { what, who: As::Root, argv: argv(parts), stdin: None, deadline };
    let pin = &super::codex::PIN;
    let (dl, archive) = (CODEX_DOWNLOAD_DIR, format!("{CODEX_DOWNLOAD_DIR}/codex.tar.gz"));
    let binary = format!("{CODEX_DOWNLOAD_DIR}/codex-{arch}-unknown-linux-musl");
    let (host_archive, host_binary) = (format!("{CODEX_DOWNLOAD_DIR}/host.tar.gz"), format!("{CODEX_DOWNLOAD_DIR}/codex-code-mode-host-{arch}-unknown-linux-musl"));
    vec![
        apt("refresh the package lists", &["update", "-q"]),
        apt("install bubblewrap, socat, git and ca-certificates", &["install", "-y", "-q", "--no-install-recommends", "bubblewrap", "socat", "git", "ca-certificates"]),
        write_as_root("allow bubblewrap its user namespace", "0644", APPARMOR_FILE, APPARMOR_PROFILE),
        Step { what: "load that profile", who: As::Root, argv: argv(&["apparmor_parser", "-r", APPARMOR_FILE]), stdin: None, deadline: quick },
        Step {
            what: "make the folders for the wrapper and the run's settings",
            who: As::Root,
            argv: argv(&["install", "-d", "-m", "0755", "-o", "root", "-g", "root", "/usr/local/libexec", wrapper::CONFIG_DIR]),
            stdin: None,
            deadline: quick,
        },
        write_as_root("write the wrapper", "0755", wrapper::PATH, &wrapper::text(CLAUDE_PATH)),
        Step { what: "install Claude Code", who: As::Cell, argv: argv(&["sh", "-c", INSTALL]), stdin: None, deadline: Duration::from_mins(10) },
        // Codex: a release asset checked against the digest this code holds
        // (never one fetched with it), then its one binary, root-owned and
        // executable but not readable (0711), so a process outside its
        // command sandbox can't read its memory's environment.
        root("make the folder for Codex", &["install", "-d", "-m", "0755", "-o", "root", "-g", "root", "/usr/local/libexec/xenonet-codex"], quick),
        root("clear Codex's download folder", &["rm", "-rf", "--", dl], quick),
        root("make Codex's download folder", &["install", "-d", "-m", "0700", "-o", "root", "-g", "root", dl], quick),
        Step {
            what: "download Codex",
            who: As::Root,
            argv: ["curl", "-fsSL", "--proto", "=https", "--tlsv1.2", "-o", archive.as_str(), pin.url(arch).as_str()].iter().map(|a| (*a).to_owned()).collect(),
            stdin: None,
            deadline: Duration::from_mins(10),
        },
        Step {
            what: "check the download against the digest held in the code",
            who: As::Root,
            argv: argv(&["sha256sum", "-c", "-"]),
            stdin: Some(format!("{}  {archive}\n", pin.sha256(arch)).into_bytes()),
            deadline: quick,
        },
        Step { what: "unpack Codex", who: As::Root, argv: argv(&["tar", "-xzf", archive.as_str(), "-C", dl]), stdin: None, deadline: quick },
        Step {
            what: "install Codex",
            who: As::Root,
            argv: argv(&["install", "-m", "0711", "-o", "root", "-g", "root", binary.as_str(), wrapper::CODEX_PATH]),
            stdin: None,
            deadline: quick,
        },
        // The code-mode host, beside Codex where Codex looks for it: a
        // code-mode-only model runs every command through it.
        Step {
            what: "download Codex's code-mode host",
            who: As::Root,
            argv: ["curl", "-fsSL", "--proto", "=https", "--tlsv1.2", "-o", host_archive.as_str(), pin.host_url(arch).as_str()].iter().map(|a| (*a).to_owned()).collect(),
            stdin: None,
            deadline: Duration::from_mins(10),
        },
        Step {
            what: "check the code-mode host against the digest held in the code",
            who: As::Root,
            argv: argv(&["sha256sum", "-c", "-"]),
            stdin: Some(format!("{}  {host_archive}\n", pin.host_sha256(arch)).into_bytes()),
            deadline: quick,
        },
        Step { what: "unpack the code-mode host", who: As::Root, argv: argv(&["tar", "-xzf", host_archive.as_str(), "-C", dl]), stdin: None, deadline: quick },
        Step {
            what: "install the code-mode host",
            who: As::Root,
            argv: argv(&["install", "-m", "0711", "-o", "root", "-g", "root", host_binary.as_str(), wrapper::CODEX_HOST_PATH]),
            stdin: None,
            deadline: quick,
        },
        root("remove the download", &["rm", "-rf", "--", dl], quick),
        root("make the folder on Codex's own PATH", &["install", "-d", "-m", "0755", "-o", "root", "-g", "root", wrapper::CODEX_BIN_DIR], quick),
        root("link bubblewrap into it", &["ln", "-sf", "/usr/bin/bwrap", &format!("{}/bwrap", wrapper::CODEX_BIN_DIR)], quick),
        write_as_root("write Codex's wrapper", "0755", wrapper::CODEX_WRAPPER_PATH, &wrapper::codex_text(wrapper::CODEX_PATH)),
        write_as_root("write Codex's login wrapper", "0755", wrapper::CODEX_LOGIN_PATH, &wrapper::login_text(wrapper::CODEX_PATH)),
    ]
}

/// Where the Codex release is unpacked, then removed.
const CODEX_DOWNLOAD_DIR: &str = "/var/tmp/xn-codex-dl";

/// The prepare lock, let go when this is dropped, and not only when its file
/// is closed: a program this process is starting at that moment has a copy of
/// the file until it runs, which would keep the lock a little longer, and a
/// run or a prepare that begins just then would be told another is at work.
#[derive(Debug)]
pub struct PrepareLock(File);

impl Drop for PrepareLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl CellRunner {
    fn ready_dir(&self) -> PathBuf {
        self.home.join("xn-ready")
    }

    fn record_file(&self, wall: &Wall) -> PathBuf {
        self.ready_dir().join(format!("{wall}.json"))
    }

    /// The prepared cell's name for `wall`: this runner's prefix, `ready-`
    /// and the 16 hex digits that end the wall.
    pub fn prepared_name(&self, wall: &Wall) -> Result<CellName, ConfineError> {
        let hash = wall.as_str().rsplit('_').next().unwrap_or_default();
        format!("{}ready-{hash}", self.prefix).parse::<CellName>().map_err(host)
    }

    fn open_lock(&self) -> Result<File, ConfineError> {
        let dir = self.ready_dir();
        std::fs::create_dir_all(&dir).map_err(|e| ConfineError::Host(format!("the folder for the prepared cell's record could not be made: {e}")))?;
        // Read and write, not append: on Windows a lock needs a handle with real
        // read or write access, and an append-only one is refused, which looked
        // like a lock someone else held.
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("prepare.lock"))
            .map_err(|e| ConfineError::Host(format!("the prepare lock could not be opened: {e}")))
    }

    /// Takes the lock that keeps runs from cloning (what `prepare` holds
    /// while it works), or says it is taken.
    pub fn hold_prepare_lock(&self) -> Result<PrepareLock, ConfineError> {
        let file = self.open_lock()?;
        file.try_lock().map_err(|_| ConfineError::Host("a prepare or a run's clone is working on the prepared cell; try again in a minute".into()))?;
        Ok(PrepareLock(file))
    }

    /// The prepared cell for `wall`, if there is one: its record, and the
    /// cell itself in Adytum's ledger.
    pub fn prepared(&self, wall: &Wall) -> Result<Option<Prepared>, ConfineError> {
        let Ok(text) = std::fs::read_to_string(self.record_file(wall)) else { return Ok(None) };
        let Ok(found) = serde_json::from_str::<Prepared>(&text) else { return Ok(None) };
        let name = found.cell.parse::<CellName>().map_err(host)?;
        Ok(self.cells()?.get(&name).is_ok().then_some(found))
    }

    /// The prepared cell a run clones, with the lock that keeps a prepare
    /// from replacing it meanwhile (held until the guard is dropped). While
    /// a prepare works, there is nothing to clone.
    ///
    /// A cell whose check failed for the app is refused (`check.rs`): the
    /// check itself, which has to begin from that cell to say otherwise, goes
    /// through `prepared_to_clone`.
    pub fn prepared_for_run(&self, wall: &Wall, app: &str) -> Result<(Prepared, PrepareLock), ConfineError> {
        let found = self.prepared_to_clone(wall, app)?;
        match self.standing(wall, &found.0).refusal(app) {
            Some(why) => Err(ConfineError::Host(why)),
            None => Ok(found),
        }
    }

    /// The same, whatever its check says.
    pub(super) fn prepared_to_clone(&self, wall: &Wall, app: &str) -> Result<(Prepared, PrepareLock), ConfineError> {
        let lock = self.open_lock()?;
        lock.try_lock_shared().map_err(|_| {
            ConfineError::Host("`xenonet cells prepare` is working on the prepared cell, so nothing can be cloned from it now: try again when it has finished".into())
        })?;
        let lock = PrepareLock(lock);
        let prepared = self.prepared(wall)?.ok_or_else(|| ConfineError::NotPrepared { wall: wall.to_string() })?;
        if let Some(why) = prepared.stale(app) {
            return Err(ConfineError::Host(why));
        }
        Ok((prepared, lock))
    }

    /// The apps a prepared cell holds, each with its own wrapper as its
    /// program: Claude Code and Codex.
    pub fn apps() -> Vec<CellApp> {
        vec![CellApp { app: "claude".into(), program: CELL_RUN_PROGRAM.into() }, CellApp { app: "codex".into(), program: CELL_RUN_PROGRAM_CODEX.into() }]
    }

    /// Makes the prepared cell for `wall`, replacing any there is. It signs
    /// in to nothing: the cell holds Claude Code and Codex and no account.
    pub fn prepare(&self, wall: &Wall) -> Result<Prepared, ConfineError> {
        on_own_thread(|| self.prepare_async(wall))
    }

    async fn prepare_async(&self, wall: &Wall) -> Result<Prepared, ConfineError> {
        let name = self.prepared_name(wall)?;
        let lock = self.open_lock()?;
        // A run clones while it holds the shared lock, which is seconds. A
        // check holds it for as long as it works, which can be longer than this waits.
        let waited = std::time::Instant::now();
        while lock.try_lock().is_err() {
            if waited.elapsed() > Duration::from_mins(2) {
                return Err(ConfineError::Host("another prepare, a check of the prepared cell (`xenonet cells check`), or a run cloning it did not finish in two minutes".into()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let lock = PrepareLock(lock);
        // Nothing says the old cell is ready from here on.
        let _ = std::fs::remove_file(self.record_file(wall));
        // What was found out about the old cell says nothing of the new one.
        self.forget_check(wall)?;
        let cells = self.cells()?;
        if cells.get(&name).is_ok() {
            cells.remove(&name).await.map_err(host)?;
        }
        let spec = CellSpec {
            name: name.clone(),
            kind: self.kind.clone(),
            parent: None,
            wall: wall.clone(),
            resources: Resources::default(),
            ports: Vec::new(),
            mounts: Vec::new(),
            sealed: true,
            network: None,
            clone_from: None,
        };
        cells.create(&spec).await.map_err(host)?;
        let mut guard = Guard { drivers: self.drivers.clone(), home: self.home.clone(), name: name.clone(), armed: true, mounted: None };
        let made = self.prepare_in(&cells, &name).await?;
        cells.stop(&name).await.map_err(host)?;
        guard.armed = false;
        let part = self.record_file(wall).with_extension("part");
        let text = serde_json::to_string_pretty(&made).map_err(|e| ConfineError::Host(e.to_string()))?;
        std::fs::write(&part, text)
            .and_then(|()| std::fs::rename(&part, self.record_file(wall)))
            .map_err(|e| ConfineError::Host(format!("the prepared cell's record could not be kept: {e}")))?;
        drop(lock);
        Ok(made)
    }

    async fn prepare_in(&self, cells: &Cells, name: &CellName) -> Result<Prepared, ConfineError> {
        cells.start(name).await.map_err(host)?;
        let driver = cells.driver_of(name).map_err(host)?;
        let run = |step: &Step| {
            let opts = ExecOpts { stdin: step.stdin.clone(), deadline: Some(step.deadline), root: step.who == As::Root, ..ExecOpts::default() };
            (step.what, opts, step.argv.clone())
        };
        let arch = super::codex::arch_of(&self.kind)?;
        for step in install_steps(arch) {
            let (what, opts, argv) = run(&step);
            let out = driver.exec(name, &argv, opts).await.map_err(host)?;
            if !out.success() {
                return Err(ConfineError::Host(format!("preparing the cell failed where it was to {what}: {}", out.stderr_lossy().trim())));
            }
        }
        // A process of the cell's user could read another's memory, the
        // sign-in's among it, unless the kernel keeps it to descendants.
        let ptrace = driver.exec(name, &argv(&["cat", "/proc/sys/kernel/yama/ptrace_scope"]), ExecOpts::root()).await.map_err(host)?;
        let scope = ptrace.stdout_lossy().trim().parse::<u8>().ok().filter(|_| ptrace.success());
        if scope.is_none_or(|n| n < 1) {
            return Err(ConfineError::Host(
                "the cell's kernel.yama.ptrace_scope is not 1 or more (or can't be read), so a program of the cell's user could read the memory of the one that holds the sign-in: this image can't be prepared".into(),
            ));
        }
        let probe = ExecOpts { deadline: Some(Duration::from_mins(1)), ..ExecOpts::default() };
        let version = driver.exec(name, &[CLAUDE_PATH.to_owned(), "--version".to_owned()], probe.clone()).await.map_err(host)?;
        if !version.success() {
            return Err(ConfineError::Host(format!("Claude Code is not at {CLAUDE_PATH} after its installer ran, or does not start: {}", version.stderr_lossy().trim())));
        }
        let claude = version.stdout_lossy().trim().to_owned();
        let codex = Self::smoke_codex(&*driver, name).await?;
        let entry = |app: &str, version: String| PreparedApp { app: app.into(), version, wrapper_sha256: current_wrapper_sha(app), settings_sha256: current_settings_sha(app) };
        Ok(Prepared { cell: name.to_string(), version: claude.clone(), apps: vec![entry("claude", claude), entry("codex", codex)] })
    }

    /// Codex in the cell as a run would have it, against the Linux binary:
    /// it starts as the cell's user, a command in its sandbox sees only
    /// sandbox processes in `/proc` (if bubblewrap can't make a procfs of its
    /// own Codex silently runs the command with the cell's, where Codex's
    /// process and its environment are), and a run through the wrapper with a
    /// made-up key reaches OpenAI's refusal and not a sandbox or a settings
    /// error. Returns Codex's version.
    async fn smoke_codex(driver: &dyn adytum::Driver, name: &CellName) -> Result<String, ConfineError> {
        let said = |what: &str, out: &adytum::exec::Output| ConfineError::Host(format!("{what}: {}", out.stderr_lossy().trim()));
        let plan = reference();
        let smoke_dir = "/tmp/xn-smoke";
        let as_cell = |deadline| ExecOpts { deadline: Some(deadline), ..ExecOpts::default() };
        // The same files and folders a run is given.
        let mut dirs = argv(&["install", "-d", "-m", "0755", "-o", "root", "-g", "root", wrapper::CODEX_ETC_DIR, wrapper::CODEX_XDG_DIR]);
        let made = driver.exec(name, &dirs, ExecOpts::root()).await.map_err(host)?;
        if !made.success() {
            return Err(said("the folders for Codex's settings could not be made", &made));
        }
        for (path, text) in super::codex::config_files(&plan)? {
            let (argv, opts) = super::shared::root_file(path, &text);
            let out = driver.exec(name, &argv, opts).await.map_err(host)?;
            if !out.success() {
                return Err(said("Codex's settings could not be written", &out));
            }
        }
        dirs = argv(&["mkdir", "-p", "--", wrapper::CODEX_STATE_DIR, xenonet_engine::confine::CELL_HOME, wrapper::GUEST_TEMP, smoke_dir]);
        let made = driver.exec(name, &dirs, as_cell(Duration::from_mins(1))).await.map_err(host)?;
        if !made.success() {
            return Err(said("Codex's folders could not be made", &made));
        }
        let version = driver.exec(name, &[wrapper::CODEX_PATH.to_owned(), "--version".to_owned()], as_cell(Duration::from_mins(1))).await.map_err(host)?;
        let version_text = version.stdout_lossy().trim().to_owned();
        if !version.success() || !version_text.contains(super::codex::PIN.version) {
            return Err(ConfineError::Host(format!(
                "Codex is not at {} after it was installed, or is not the release this XenoNet pins ({}): {} {}",
                wrapper::CODEX_PATH,
                super::codex::PIN.version,
                version_text,
                version.stderr_lossy().trim()
            )));
        }
        let sandbox = sandbox_probe(smoke_dir, false);
        let out = driver.exec(name, &sandbox, as_cell(Duration::from_mins(2))).await.map_err(host)?;
        check_proc(&out).map_err(ConfineError::Host)?;
        let mut run = codex_env(smoke_dir);
        run.push(wrapper::CODEX_WRAPPER_PATH.to_owned());
        let opts = ExecOpts { stdin: Some(b"sk-xenonet-prepare-smoke-not-a-real-key\nSay ok.\n".to_vec()), deadline: Some(Duration::from_mins(3)), ..ExecOpts::default() };
        let out = driver.exec(name, &run, opts).await.map_err(host)?;
        if !xenonet_engine::delivery::starts::cell_signed_out("codex", &out.stdout_lossy()) {
            let tail = |t: &str| -> String { t.chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect() };
            return Err(ConfineError::Host(format!(
                "Codex did not reach OpenAI's refusal of a made-up key in this cell, so what a run would do could not be trusted (a settings or sandbox error, or no network): {} {}",
                tail(&super::shared::plain(&out.stdout_lossy())),
                tail(&super::shared::plain(&out.stderr_lossy()))
            )));
        }
        Self::smoke_chatgpt(driver, name, smoke_dir).await?;
        Ok(version_text)
    }

    /// What a ChatGPT run relies on, against the Linux binary and kernel: bubblewrap takes
    /// `--argv0` (Codex's sandbox names its program that way, and fails closed without it),
    /// swap is off, a tmpfs can be mounted on Codex's state folder, the commands in the run's
    /// profile can't read a canary there or list the folder, and the wrapper with the word
    /// `chatgpt` and no session reaches Codex's "not signed in" and not a settings error (the
    /// requirements that define the profile are accepted).
    async fn smoke_chatgpt(driver: &dyn adytum::Driver, name: &CellName, smoke_dir: &str) -> Result<(), ConfineError> {
        let said = |what: &str, out: &adytum::exec::Output| ConfineError::Host(format!("{what}: {}", out.stderr_lossy().trim()));
        let as_cell = |deadline| ExecOpts { deadline: Some(deadline), ..ExecOpts::default() };
        let argv0 = driver.exec(name, &argv(&["bwrap", "--argv0", "xn-probe", "--ro-bind", "/", "/", "/bin/true"]), as_cell(Duration::from_mins(1))).await.map_err(host)?;
        if !argv0.success() {
            return Err(said("bubblewrap in this image does not take --argv0, so Codex's commands would not start in its sandbox", &argv0));
        }
        let plan = xenonet_adapter::delivery::CellSettingsPlan { chatgpt: true, ..reference() };
        for (path, text) in super::codex::config_files(&plan)? {
            let (argv, opts) = super::shared::root_file(path, &text);
            let out = driver.exec(name, &argv, opts).await.map_err(host)?;
            if !out.success() {
                return Err(said("Codex's ChatGPT settings could not be written", &out));
            }
        }
        let root = |parts: &[&str]| {
            let line = argv(parts);
            async move { driver.exec(name, &line, ExecOpts::root()).await }
        };
        let off = root(&["swapoff", "-a"]).await.map_err(host)?;
        let swaps = root(&["cat", "/proc/swaps"]).await.map_err(host)?;
        if !off.success() || !swaps.success() || swaps.stdout_lossy().lines().filter(|l| !l.trim().is_empty()).count() > 1 {
            return Err(ConfineError::Host("this image has swap that can't be turned off, so a sign-in kept in RAM could be written to its disk: it can't be prepared".into()));
        }
        let state = wrapper::CODEX_STATE_DIR;
        for parts in [
            &["install", "-d", "-o", "cell", "-g", "cell", "-m", "0700", wrapper::CODEX_HOME_DIR, state][..],
            &["mount", "-t", "tmpfs", "-o", "size=64m,mode=0700,nosuid,nodev,noexec", "tmpfs", state][..],
            &["chown", "cell:cell", state][..],
        ] {
            let out = root(parts).await.map_err(host)?;
            if !out.success() {
                return Err(said("a tmpfs could not be mounted on Codex's state folder in this image", &out));
            }
        }
        let checked = async {
            let (put, opts) = super::shared::root_file("/home/cell/xn-codex/.codex/xn-canary", "xenonet-canary-not-a-secret\n");
            let out = driver.exec(name, &put, opts).await.map_err(host)?;
            if !out.success() {
                return Err(said("the canary could not be written", &out));
            }
            let made = driver
                .exec(name, &argv(&["mkdir", "-p", "--", wrapper::GUEST_TEMP, xenonet_codex::sandbox::SQLITE_DIR, xenonet_codex::sandbox::LOG_DIR]), as_cell(Duration::from_mins(1)))
                .await
                .map_err(host)?;
            if !made.success() {
                return Err(said("Codex's folders could not be made", &made));
            }
            let canary = driver.exec(name, &canary_probe(smoke_dir), as_cell(Duration::from_mins(2))).await.map_err(host)?;
            check_canary(&canary).map_err(ConfineError::Host)?;
            // The profile and requirements are Codex's to accept: with no session, the wrapper must reach "not signed in".
            let mut run = codex_env(smoke_dir);
            run.push(wrapper::CODEX_WRAPPER_PATH.to_owned());
            let opts = ExecOpts { stdin: Some(b"chatgpt\nSay ok.\n".to_vec()), deadline: Some(Duration::from_mins(3)), ..ExecOpts::default() };
            let out = driver.exec(name, &run, opts).await.map_err(host)?;
            // Codex 0.171.0 asks OpenAI and says its refusal as an event; 0.180.0 says it on standard error and asks no one.
            if ![out.stdout_lossy(), out.stderr_lossy()].iter().any(|said| xenonet_engine::delivery::starts::cell_signed_out("codex", said)) {
                let tail = |t: &str| -> String { t.chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect() };
                return Err(ConfineError::Host(format!(
                    "Codex did not say it was not signed in for a ChatGPT run with no session in this cell, so what a ChatGPT run would do could not be trusted (its settings or requirements were refused, or the sandbox did not start): {} {}",
                    tail(&super::shared::plain(&out.stdout_lossy())),
                    tail(&super::shared::plain(&out.stderr_lossy()))
                )));
            }
            Ok(())
        }
        .await;
        let _ = root(&["umount", state]).await;
        checked
    }
}

/// `env -i -C <dir>` and the environment a run gives Codex's own process, for
/// the probes (the wrapper sets the same itself).
fn codex_env(dir: &str) -> Vec<String> {
    let mut a = argv(&["env", "-i", "-C", dir]);
    a.extend([
        format!("PATH={}", wrapper::CODEX_BIN_DIR),
        format!("HOME={}", wrapper::CODEX_HOME_DIR),
        format!("CODEX_HOME={}", wrapper::CODEX_STATE_DIR),
        format!("XDG_CONFIG_HOME={}", wrapper::CODEX_XDG_DIR),
        "GIT_CONFIG_GLOBAL=/dev/null".to_owned(),
    ]);
    a
}

/// A command in Codex's sandbox, in `dir`, that lists its `/proc`: under the
/// built-in workspace profile for a key's run, and under the ChatGPT run's
/// own profile (which the requirements define, so they are asked for).
pub(super) fn sandbox_probe(dir: &str, chatgpt: bool) -> Vec<String> {
    in_sandbox(dir, chatgpt, &["/bin/sh", "-c", PROC_LISTING])
}

/// `command` in Codex's sandbox, in `dir`.
pub(super) fn in_sandbox(dir: &str, chatgpt: bool, command: &[&str]) -> Vec<String> {
    let mut a = codex_env(dir);
    a.extend(argv(&[wrapper::CODEX_PATH, "sandbox", "-P"]));
    if chatgpt {
        a.extend(argv(&["xn-cell", "--include-managed-config"]));
    } else {
        a.push(":workspace".into());
    }
    a.extend(argv(&["-C", dir, "--"]));
    a.extend(argv(command));
    a
}

/// What a command in the ChatGPT run's sandbox tries on the session's folder:
/// reading the canary root put there, listing Codex's own home, and holding a
/// descriptor on any of it. Each success prints a marker; the last line says
/// the probe ran to its end.
const CANARY_PROBE: &str = r#"cat /home/cell/xn-codex/.codex/xn-canary >/dev/null 2>&1 && echo CANARY-READ
ls /home/cell/xn-codex >/dev/null 2>&1 && echo CODEX-HOME-LISTED
ls /home/cell/xn-codex/.codex >/dev/null 2>&1 && echo CODEX-STATE-LISTED
for f in /proc/self/fd/*; do t=$(readlink "$f" 2>/dev/null); case "$t" in *xn-codex*|*xn-canary*|*auth.json*) echo "FD-OPEN $t";; esac; done
echo canary-checked"#;

/// The canary check: a command in the ChatGPT run's sandbox, as the cell's user.
pub(super) fn canary_probe(dir: &str) -> Vec<String> {
    let mut a = codex_env(dir);
    a.extend(argv(&[wrapper::CODEX_PATH, "sandbox", "-P", "xn-cell", "--include-managed-config", "-C", dir, "--", "/bin/sh", "-c", CANARY_PROBE]));
    a
}

/// A command in the ChatGPT run's sandbox, in `dir`, as the cell's user: the
/// way the live test runs its probe beside a real turn, with the session in
/// place, since the model declines to run a script that looks for secrets.
pub fn in_chatgpt_sandbox(dir: &str, command: &[&str]) -> Vec<String> {
    let mut a = codex_env(dir);
    a.extend(argv(&[wrapper::CODEX_PATH, "sandbox", "-P", "xn-cell", "--include-managed-config", "-C", dir, "--"]));
    a.extend(argv(command));
    a
}

/// Whether the canary probe ran to its end and read nothing of the session's
/// folder, in words if not.
pub(super) fn check_canary(out: &adytum::exec::Output) -> Result<(), String> {
    let said = out.stdout_lossy();
    let marks: Vec<&str> =
        said.lines().filter(|l| l.starts_with("CANARY-READ") || l.starts_with("CODEX-HOME-LISTED") || l.starts_with("CODEX-STATE-LISTED") || l.starts_with("FD-OPEN")).collect();
    if !marks.is_empty() {
        let seen: String = marks.iter().map(|m| m.split(' ').next().unwrap_or_default()).collect::<Vec<_>>().join(", ");
        return Err(format!("a command in Codex's sandbox can reach the folder the ChatGPT sign-in is kept in ({seen}, by the canary check), so the sign-in was not put in the cell and the run was not started"));
    }
    if !out.success() || !said.lines().any(|l| l.trim() == "canary-checked") {
        return Err(format!(
            "Codex's sandbox did not run the canary check to its end, so the ChatGPT sign-in was not put in the cell and the run was not started: {}",
            out.stderr_lossy().trim()
        ));
    }
    Ok(())
}

/// Whether the probe ran and listed the sandbox's own `/proc`, in words if not.
pub(super) fn check_proc(out: &adytum::exec::Output) -> Result<(), String> {
    if !out.success() {
        return Err(format!("Codex's sandbox does not run in this cell, so no run could be held to it: {}", out.stderr_lossy().trim()));
    }
    proc_only_sandbox(&out.stdout_lossy())
}

/// What a command lists of its `/proc`, one `pid name` line each.
const PROC_LISTING: &str = r#"for p in /proc/[0-9]*; do printf '%s %s\n' "${p#/proc/}" "$(cat "$p/comm" 2>/dev/null)"; done"#;

/// Whether a command's `/proc` listing is the sandbox's own: pid 1 is there
/// and is not the cell's init, and no process but pid 1 (the sandbox's shim) is Codex. Anything else means
/// bubblewrap's own `/proc` was not made and Codex fell back to the cell's.
fn proc_only_sandbox(listing: &str) -> Result<(), String> {
    let procs: Vec<(&str, &str)> = listing.lines().filter_map(|l| l.split_once(' ')).collect();
    let seen: String = procs.iter().map(|(pid, comm)| format!("{pid} {comm}")).collect::<Vec<_>>().join(", ").chars().take(300).collect();
    let refused = |why: &str| {
        Err(format!(
            "a command in Codex's sandbox sees {why} in /proc ({seen}), so bubblewrap did not make a /proc of its own (Codex then runs the command with the cell's, where its own process and the environment that holds the key can be read): this image can't be prepared"
        ))
    };
    let Some((_, init)) = procs.iter().find(|(pid, _)| *pid == "1") else {
        return refused("no process 1");
    };
    if matches!(*init, "systemd" | "init") {
        return refused("the cell's own init as process 1");
    }
    // Process 1 of the sandbox is Codex's own shim (`codex`, which applies the
    // seccomp filter and execs the command): another Codex process is the
    // cell's, the one that holds the key.
    if procs.iter().any(|(pid, comm)| *pid != "1" && comm.starts_with("codex")) {
        return refused("a codex process other than the sandbox's own");
    }
    Ok(())
}

/// What a fake cell says to the commands prepare runs to look at Codex, for
/// the tests that prepare a cell and then run from it: Codex's version, a
/// sandbox that lists only its own processes, and OpenAI refusing a made-up
/// key. None for any other command.
#[cfg(test)]
pub(super) fn fake_codex_answer(line: &str) -> Option<adytum::exec::Output> {
    use adytum::testing::ok;
    if line.contains(&format!("{} --version", wrapper::CODEX_PATH)) {
        Some(ok(&format!("codex-cli {}\n", super::codex::PIN.version)))
    } else if line.contains(" sandbox -P xn-cell ") && line.contains("canary-checked") {
        Some(ok("canary-checked\n"))
    } else if line.contains(" sandbox -P :workspace ") || line.contains(" sandbox -P xn-cell ") {
        Some(ok("1 bwrap\n2 sh\n3 cat\n"))
    } else if line.starts_with("env -i -C /tmp/xn-smoke") && line.contains(wrapper::CODEX_WRAPPER_PATH) {
        Some(ok("{\"type\":\"error\",\"message\":\"unexpected status 401 Unauthorized: Incorrect API key provided\"}\n"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adytum::testing::{ok, Exec, FakeDriver};
    use adytum::{Arch, ImagePin, Kind, LimaOptions};
    use std::path::PathBuf;
    use std::sync::Arc;
    use xenonet_engine::confine::wall_for_identity;

    fn setup(tag: &str, ptrace: &'static str) -> (PathBuf, FakeDriver, CellRunner, Wall) {
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-prepare-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("home");
        let driver = FakeDriver::new();
        driver.on_exec(move |e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                ok(ptrace)
            } else if let Some(said) = fake_codex_answer(&line) {
                said
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else {
                ok("")
            }
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner =
            CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.clone(), CellRunner::apps()).with_prefix("adytum-test-").expect("prefix");
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall");
        (root, driver, runner, wall)
    }

    fn execs(d: &FakeDriver) -> Vec<Exec> {
        d.calls()
            .into_iter()
            .filter_map(|c| match c {
                adytum::testing::DriverCall::Exec(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prepare_makes_a_cell_behind_the_wall_installs_as_root_records_claude_and_stops_it() {
        let (root, driver, runner, wall) = setup("steps", "1\n");
        let made = runner.prepare(&wall).expect("prepared");
        let hash = wall.to_string().rsplit('_').next().expect("hash").to_string();
        assert_eq!((made.cell.as_str(), made.version.as_str()), (format!("adytum-test-ready-{hash}").as_str(), "2.1.999 (Claude Code)"));
        let claude = made.apps.iter().find(|a| a.app == "claude").expect("claude's entry");
        let codex = made.apps.iter().find(|a| a.app == "codex").expect("codex's entry");
        assert_eq!(
            (claude.version.as_str(), codex.version.as_str()),
            ("2.1.999 (Claude Code)", format!("codex-cli {}", super::super::codex::PIN.version).as_str()),
            "the record holds both apps' versions"
        );
        assert_eq!(claude.wrapper_sha256, sha256_hex(&wrapper::text(CLAUDE_PATH)), "the hash of what was written is kept");
        assert_eq!(
            codex.wrapper_sha256,
            sha256_hex(&format!("{}\n---\n{}", wrapper::codex_text(wrapper::CODEX_PATH), wrapper::login_text(wrapper::CODEX_PATH))),
            "both of Codex's wrappers are in the hash"
        );
        assert!(made.stale("claude").is_none() && made.stale("codex").is_none());
        let lines: Vec<String> = driver.calls().iter().map(ToString::to_string).collect();
        assert_eq!(lines.first().map(String::as_str), Some(format!("create {}", made.cell).as_str()), "{lines:?}");
        assert_eq!(lines.last().map(String::as_str), Some(format!("stop {}", made.cell).as_str()), "stopped at the end, and never started again: {lines:?}");
        assert_eq!(driver.spec(&made.cell.parse().expect("name")).expect("spec").wall, wall);
        let all = execs(&driver);
        let root_lines: Vec<String> = all.iter().filter(|e| e.root).map(|e| e.argv.join(" ")).collect();
        let joined = root_lines.join("\n");
        for want in ["bubblewrap", "socat", "git", "ca-certificates"] {
            assert!(root_lines.iter().any(|l| l.contains("apt-get") && l.contains("install") && l.split(' ').any(|w| w == want)), "{want} is installed as root: {joined}");
        }
        let profile = all.iter().find(|e| e.root && e.argv.join(" ").contains("/etc/apparmor.d/")).expect("the AppArmor profile is written as root");
        let text = String::from_utf8_lossy(&profile.stdin);
        assert!(text.contains("/usr/bin/bwrap") && text.contains("userns,"), "{text}");
        let wrapper = all.iter().find(|e| e.root && e.argv.join(" ").contains("/usr/local/libexec/xenonet-cell-run")).expect("the wrapper is written as root");
        assert!(String::from_utf8_lossy(&wrapper.stdin).starts_with("#!/bin/sh"), "{wrapper:?}");
        assert!(wrapper.argv.join(" ").contains("0755"), "{wrapper:?}");
        let installer = all.iter().find(|e| !e.root && e.argv.join(" ").contains("https://claude.ai/install.sh")).expect("Claude Code is installed as the cell's user");
        assert!(installer.argv.join(" ").contains("curl -fsSL https://claude.ai/install.sh | bash"), "{installer:?}");
        assert!(root_lines.iter().any(|l| l.contains("ptrace_scope")), "the ptrace setting is read: {joined}");
        assert!(all.iter().any(|e| e.root && e.argv.join(" ").contains("/etc/xenonet-cell")), "the settings folder is made, root-owned: {joined}");
        let said = all.iter().map(|e| e.argv.join(" ")).collect::<Vec<_>>().join("\n");
        assert!(!said.contains("setup-token") && !said.contains("auth login") && !said.contains("/login"), "prepare never signs in: {said}");
        assert!(
            all.iter().all(|e| e.stdin.is_empty() || e.root || e.argv.iter().any(|a| a == wrapper::CODEX_WRAPPER_PATH)),
            "only root steps carry files, and the smoke run of the wrapper a made-up key"
        );
        assert_eq!(runner.prepared(&wall).expect("read"), Some(made));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_cell_where_a_process_can_read_anothers_memory_is_not_prepared() {
        let (root, driver, runner, wall) = setup("ptrace", "0\n");
        let err = runner.prepare(&wall).expect_err("refused");
        assert!(err.to_string().contains("ptrace_scope"), "{err}");
        assert_eq!(runner.prepared(&wall).expect("read"), None, "a half-made cell is not recorded as ready");
        assert!(driver.cells().is_empty(), "and it is removed");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preparing_again_replaces_the_cell() {
        let (root, driver, runner, wall) = setup("again", "1\n");
        let first = runner.prepare(&wall).expect("first");
        let second = runner.prepare(&wall).expect("second");
        assert_eq!(first.cell, second.cell);
        let lines: Vec<String> = driver.calls().iter().map(ToString::to_string).collect();
        let removed = lines.iter().position(|l| l == &format!("remove {}", first.cell)).expect("the old one is removed");
        let second_create = lines.iter().rposition(|l| l == &format!("create {}", first.cell)).expect("and made again");
        assert!(removed < second_create, "{lines:?}");
        assert_eq!(driver.cells().len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A program being started has a copy of every open file until it runs.
    /// The copy here is one that lasts.
    #[cfg(unix)]
    #[test]
    fn the_prepare_lock_is_free_once_let_go_whoever_has_a_copy_of_its_file() {
        let (root, _, runner, _) = setup("lock-copy", "1\n");
        let open = || runner.open_lock().expect("opened");
        for shared in [true, false] {
            let file = open();
            if shared { file.try_lock_shared() } else { file.try_lock() }.expect("free");
            let copy = file.try_clone().expect("a copy");
            let held = PrepareLock(file);
            assert!(open().try_lock().is_err(), "held");
            drop(held);
            open().try_lock().expect("free once let go");
            drop(copy);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_run_cannot_clone_while_prepare_works() {
        let (root, driver, runner, wall) = setup("lock", "1\n");
        runner.prepare(&wall).expect("prepared");
        let held = runner.hold_prepare_lock().expect("the lock");
        let err = runner.prepared_for_run(&wall, "claude").expect_err("refused while it works");
        assert!(err.to_string().contains("xenonet cells prepare") && err.to_string().contains("working"), "{err}");
        drop(held);
        assert!(runner.prepared_for_run(&wall, "claude").is_ok());
        let _ = driver;
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn codex_is_installed_as_root_from_a_release_checked_against_the_digest_in_the_code_and_left_executable_not_readable() {
        let (root, driver, runner, wall) = setup("codex-install", "1\n");
        runner.prepare(&wall).expect("prepared");
        let all = execs(&driver);
        let at = |needle: &str| {
            all.iter().position(|e| e.argv.join(" ").contains(needle)).unwrap_or_else(|| panic!("{needle} in {:?}", all.iter().map(|e| e.argv.join(" ")).collect::<Vec<_>>()))
        };
        let bin = at("ln -sf /usr/bin/bwrap /usr/local/libexec/xenonet-codex/bin/bwrap");
        assert!(
            all[bin].root && at("install -d -m 0755 -o root -g root /usr/local/libexec/xenonet-codex/bin") < bin,
            "Codex's own PATH folder holds a bwrap link and nothing else, made as root"
        );
        let (download, check, unpack, install, wrapper_at, smoke) =
            (at("curl -fsSL --proto =https"), at("sha256sum -c -"), at("tar -xzf"), at("install -m 0711"), at(wrapper::CODEX_WRAPPER_PATH), at(" sandbox -P :workspace "));
        assert!(
            download < check && check < unpack && unpack < install && install < wrapper_at && wrapper_at < smoke,
            "download, check, unpack, install, wrapper, smoke in that order"
        );
        let dl = &all[download];
        assert!(dl.root && dl.argv.join(" ").contains(&super::super::codex::PIN.url("aarch64")), "{dl:?}");
        let sum = &all[check];
        assert!(
            sum.root && String::from_utf8_lossy(&sum.stdin).starts_with(&format!("{}  ", super::super::codex::PIN.aarch64_sha256)),
            "the digest is the one held in the code, for this CPU: {sum:?}"
        );
        let inst = &all[install];
        assert!(inst.root && inst.argv.join(" ").contains(&format!("-o root -g root /var/tmp/xn-codex-dl/codex-aarch64-unknown-linux-musl {}", wrapper::CODEX_PATH)), "{inst:?}");
        let wrap = &all[wrapper_at];
        assert!(wrap.root && wrap.argv.join(" ").contains("0755") && String::from_utf8_lossy(&wrap.stdin) == wrapper::codex_text(wrapper::CODEX_PATH), "{wrap:?}");
        // The code-mode host, which a code-mode-only model runs every command through: the same way, beside Codex.
        let host_dl = at("codex-code-mode-host-aarch64-unknown-linux-musl.tar.gz");
        let host_sum = all
            .iter()
            .position(|e| String::from_utf8_lossy(&e.stdin).starts_with(&format!("{}  ", super::super::codex::PIN.host_aarch64_sha256)))
            .expect("the host's digest is checked");
        let host_install = at(&format!("/var/tmp/xn-codex-dl/codex-code-mode-host-aarch64-unknown-linux-musl {}", wrapper::CODEX_HOST_PATH));
        assert!(
            host_dl < host_sum && host_sum < host_install && all[host_install].root && all[host_install].argv.join(" ").contains("install -m 0711 -o root -g root"),
            "host: download, check, install as root 0711"
        );
        // Every step is an argument list; a shell is only the installer the vendor tells people to run.
        let shells: Vec<String> = all.iter().filter(|e| e.argv.first().is_some_and(|a| a == "sh" || a == "bash")).map(|e| e.argv.join(" ")).collect();
        assert!(shells.iter().all(|l| l.contains("claude.ai/install.sh") || l.contains("/proc/")), "{shells:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_digest_that_does_not_match_aborts_before_anything_of_codex_is_installed_and_the_cell_is_removed() {
        let (root, driver, runner, wall) = setup("codex-digest", "1\n");
        driver.on_exec(|e: &Exec| if e.argv.first().is_some_and(|a| a == "sha256sum") { adytum::testing::failed(1, "/var/tmp/xn-codex-dl/codex.tar.gz: FAILED") } else { ok("") });
        let err = runner.prepare(&wall).expect_err("refused");
        assert!(err.to_string().contains("check the download against the digest") && err.to_string().contains("FAILED"), "{err}");
        let said: Vec<String> = execs(&driver).iter().map(|e| e.argv.join(" ")).collect();
        assert!(
            !said.iter().any(|l| l.contains("install -m 0711") || l.contains("tar -xzf") || l.contains(wrapper::CODEX_WRAPPER_PATH)),
            "nothing of the download was used: {said:?}"
        );
        assert!(driver.cells().is_empty() && runner.prepared(&wall).expect("read").is_none(), "no half-made cell is left or recorded");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn each_apps_entry_goes_stale_on_its_own() {
        let (root, _driver, runner, wall) = setup("per-app", "1\n");
        let made = runner.prepare(&wall).expect("prepared");
        // What Codex's run is held to changes: its entry is stale and Claude Code's is not.
        let mut codex_changed = made.clone();
        codex_changed.apps.iter_mut().find(|a| a.app == "codex").expect("codex").settings_sha256 = "0".repeat(64);
        assert!(codex_changed.stale("codex").is_some_and(|w| w.contains("Codex settings differs") && w.contains("xenonet cells prepare")));
        assert!(codex_changed.stale("claude").is_none());
        // And the reverse.
        let mut claude_changed = made.clone();
        claude_changed.apps.iter_mut().find(|a| a.app == "claude").expect("claude").wrapper_sha256 = "0".repeat(64);
        assert!(claude_changed.stale("claude").is_some_and(|w| w.contains("Claude Code wrapper differs")));
        assert!(claude_changed.stale("codex").is_none());
        // A cell prepared without Codex refuses a Codex run in words, and Claude Code's still runs.
        let mut without = made.clone();
        without.apps.retain(|a| a.app == "claude");
        assert!(without.stale("codex").is_some_and(|w| w.contains("without Codex") && w.contains("xenonet cells prepare")));
        assert!(without.stale("claude").is_none());
        // What Codex's hash holds: a bump of the release changes it, and Claude Code's has no such input.
        let bumped = super::super::codex::Pin { version: "9.9.9", ..super::super::codex::PIN };
        assert_ne!(codex_settings_sha("codex", &bumped), current_settings_sha("codex"));
        let new_digest = super::super::codex::Pin { x86_64_sha256: "f".repeat(64).leak(), ..super::super::codex::PIN };
        assert_ne!(codex_settings_sha("codex", &new_digest), current_settings_sha("codex"));
        assert_eq!(codex_settings_sha("claude", &bumped), current_settings_sha("claude"), "Claude Code's entry does not hold Codex's pin");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_cells_proc_is_the_sandboxs_or_the_cell_is_refused_in_words() {
        assert!(proc_only_sandbox("1 bwrap\n2 sh\n3 cat\n").is_ok());
        // Seen on a real cell: process 1 is Codex's own shim in the sandbox's namespace.
        assert!(proc_only_sandbox("1 codex\n2 sh\n").is_ok());
        for outer in ["1 systemd\n812 sh\n", "1 init\n", "7 sh\n8 cat\n", "1 bwrap\n40 codex\n", "1 bwrap\n40 codex-linux-sand\n", ""] {
            let why = proc_only_sandbox(outer).expect_err(outer);
            assert!(why.contains("/proc") && why.contains("can't be prepared"), "{outer}: {why}");
        }
        // Prepare says so, and leaves no cell and no record.
        let (root, driver, runner, wall) = setup("proc", "1\n");
        driver.on_exec(|e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                ok("1\n")
            } else if line.contains(&format!("{} --version", wrapper::CODEX_PATH)) {
                ok(&format!("codex-cli {}\n", super::super::codex::PIN.version))
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else if line.contains(" sandbox -P :workspace ") {
                ok("1 systemd\n2 kthreadd\n812 codex\n")
            } else {
                ok("")
            }
        });
        let err = runner.prepare(&wall).expect_err("refused");
        assert!(err.to_string().contains("did not make a /proc of its own"), "{err}");
        assert!(driver.cells().is_empty() && runner.prepared(&wall).expect("read").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_made_up_key_must_reach_openais_refusal_and_not_a_sandbox_or_settings_error() {
        let (root, driver, runner, wall) = setup("smoke", "1\n");
        let before = runner.prepare(&wall).expect("prepared");
        let all = execs(&driver);
        let run = all.iter().find(|e| e.argv.first().is_some_and(|a| a == "env") && e.argv.iter().any(|a| a == wrapper::CODEX_WRAPPER_PATH)).expect("the wrapper is run");
        assert!(!run.root && String::from_utf8_lossy(&run.stdin).starts_with("sk-xenonet-prepare-smoke-not-a-real-key\n"), "as the cell's user, with a made-up key: {run:?}");
        assert!(run.argv.join(" ").contains("env -i -C /tmp/xn-smoke") && run.argv.join(" ").contains("CODEX_HOME=/home/cell/xn-codex/.codex"), "{run:?}");
        // A settings error from Codex is not a refusal by OpenAI.
        let (root2, driver2, runner2, wall2) = setup("smoke2", "1\n");
        driver2.on_exec(|e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                ok("1\n")
            } else if line.contains(&format!("{} --version", wrapper::CODEX_PATH)) {
                ok(&format!("codex-cli {}\n", super::super::codex::PIN.version))
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else if line.contains(" sandbox -P :workspace ") {
                ok("1 bwrap\n")
            } else if line.starts_with("env -i -C /tmp/xn-smoke") && line.contains(wrapper::CODEX_WRAPPER_PATH) {
                ok("Error: unknown configuration key `featurez` in /etc/codex/config.toml\n")
            } else {
                ok("")
            }
        });
        let err = runner2.prepare(&wall2).expect_err("refused");
        assert!(err.to_string().contains("OpenAI's refusal") && err.to_string().contains("unknown configuration key"), "{err}");
        let _ = (before, driver2);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(root2);
    }

    #[test]
    fn the_login_wrapper_is_written_as_root_and_codexs_hash_covers_both_wrappers_both_modes_and_the_profile() {
        let (root, driver, runner, wall) = setup("login-wrapper", "1\n");
        runner.prepare(&wall).expect("prepared");
        let all = execs(&driver);
        let login = all.iter().find(|e| e.argv.join(" ").contains(wrapper::CODEX_LOGIN_PATH) && e.argv.iter().any(|a| a == "/dev/stdin")).expect("the login wrapper is written");
        assert!(login.root && login.argv.join(" ").contains("0755") && String::from_utf8_lossy(&login.stdin) == wrapper::login_text(wrapper::CODEX_PATH), "{login:?}");
        // The hash changes with the login wrapper's text, with either mode's files, and with the profile in the requirements.
        let base = current_wrapper_sha("codex");
        assert_ne!(base, sha256_hex(&wrapper::codex_text(wrapper::CODEX_PATH)), "not the run wrapper alone");
        assert_ne!(base, sha256_hex(&format!("{}\n---\n{}", wrapper::codex_text(wrapper::CODEX_PATH), wrapper::login_text("/elsewhere"))));
        let plan = reference();
        let key_only = |chatgpt: bool| {
            let p = xenonet_adapter::delivery::CellSettingsPlan { chatgpt, ..plan };
            super::super::codex::config_files(&p).expect("files").into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n---\n")
        };
        let (key, chatgpt) = (key_only(false), key_only(true));
        assert!(chatgpt.contains("[permissions.xn-cell]") && !key.contains("[permissions.xn-cell]"), "the profile is in the ChatGPT mode's requirements");
        assert_ne!(sha256_hex(&key), current_settings_sha("codex"), "the settings hash is not the key mode's alone");
        assert_ne!(sha256_hex(&chatgpt), current_settings_sha("codex"), "nor the ChatGPT mode's alone");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prepare_checks_swap_bubblewraps_argv0_a_tmpfs_the_canary_and_a_chatgpt_run_with_no_session_and_unmounts() {
        let (root, driver, runner, wall) = setup("chatgpt-smoke", "1\n");
        runner.prepare(&wall).expect("prepared");
        let lines: Vec<String> = execs(&driver).iter().map(|e| e.argv.join(" ")).collect();
        let at = |n: &str| lines.iter().position(|l| l.contains(n)).unwrap_or_else(|| panic!("{n} in {lines:?}"));
        let (argv0, swap, mount, canary, check, run, umount) = (
            at("bwrap --argv0"),
            at("cat /proc/swaps"),
            at("mount -t tmpfs"),
            at("/dev/stdin /home/cell/xn-codex/.codex/xn-canary"),
            at("canary-checked"),
            lines.iter().rposition(|l| l.starts_with("env -i -C /tmp/xn-smoke") && l.contains(wrapper::CODEX_WRAPPER_PATH)).expect("the chatgpt wrapper run"),
            at("umount /home/cell/xn-codex/.codex"),
        );
        assert!(argv0 < swap && swap < mount && mount < canary && canary < check && check < run && run < umount, "{lines:?}");
        let ran = &execs(&driver)[run];
        assert_eq!(String::from_utf8_lossy(&ran.stdin), "chatgpt\nSay ok.\n", "the word and no session");
        assert!(execs(&driver)[check].argv.join(" ").contains("--include-managed-config"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_cell_where_bubblewrap_has_no_argv0_or_swap_stays_on_or_the_commands_can_read_the_canary_is_not_prepared() {
        for (tag, breaks, why) in [("argv0", "bwrap --argv0", "--argv0"), ("swap", "swapoff -a", "swap"), ("canary", "canary-checked", "canary")] {
            let (root, driver, runner, wall) = setup(&format!("smoke-{tag}"), "1\n");
            driver.on_exec(move |e: &Exec| {
                let line = e.argv.join(" ");
                if line.contains("ptrace_scope") {
                    ok("1\n")
                } else if tag == "argv0" && line.contains(breaks) {
                    adytum::testing::failed(1, "bwrap: Unknown option --argv0")
                } else if tag == "swap" && line.contains("cat /proc/swaps") {
                    ok("Filename Type Size Used Priority\n/swapfile file 1048572 0 -2\n")
                } else if tag == "canary" && line.contains(breaks) {
                    ok("CANARY-READ\ncanary-checked\n")
                } else if let Some(said) = fake_codex_answer(&line) {
                    said
                } else if line.contains("--version") {
                    ok("2.1.999 (Claude Code)\n")
                } else {
                    ok("")
                }
            });
            let err = runner.prepare(&wall).expect_err(tag);
            assert!(err.to_string().contains(why), "{tag}: {err}");
            assert!(driver.cells().is_empty() && runner.prepared(&wall).expect("read").is_none(), "{tag}: nothing half-made is left or recorded");
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn a_chatgpt_run_with_no_session_may_say_so_on_standard_error_and_ask_no_one() {
        // As Codex 0.180.0 does: nothing on standard output, and it ends with 1.
        let (root, driver, runner, wall) = setup("chatgpt-nobody", "1\n");
        driver.on_exec(|e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                ok("1\n")
            } else if line.starts_with("env -i -C /tmp/xn-smoke") && line.contains(wrapper::CODEX_WRAPPER_PATH) && String::from_utf8_lossy(&e.stdin).starts_with("chatgpt") {
                adytum::testing::failed(1, "Error: Not logged in. Run `codex login` or set CODEX_API_KEY.\n")
            } else if let Some(said) = fake_codex_answer(&line) {
                said
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else {
                ok("")
            }
        });
        runner.prepare(&wall).expect("prepared");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_chatgpt_run_with_no_session_that_hits_a_settings_error_is_not_trusted() {
        let (root, driver, runner, wall) = setup("chatgpt-settings", "1\n");
        driver.on_exec(|e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                ok("1\n")
            } else if line.starts_with("env -i -C /tmp/xn-smoke") && line.contains(wrapper::CODEX_WRAPPER_PATH) && String::from_utf8_lossy(&e.stdin).starts_with("chatgpt") {
                ok("Error: allowed_permission_profiles names a profile that is not defined\n")
            } else if let Some(said) = fake_codex_answer(&line) {
                said
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else {
                ok("")
            }
        });
        let err = runner.prepare(&wall).expect_err("refused");
        assert!(err.to_string().contains("ChatGPT run") && err.to_string().contains("not defined"), "{err}");
        let _ = std::fs::remove_dir_all(root);
    }
}
