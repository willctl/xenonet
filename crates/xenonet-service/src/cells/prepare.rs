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
use xenonet_engine::confine::{CellApp, ConfineError, CELL_RUN_PROGRAM};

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

/// What a prepared cell holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prepared {
    pub cell: String,
    /// The app's `--version`, as the cell said it.
    pub version: String,
    /// SHA-256 of the wrapper written into the cell.
    #[serde(rename = "wrapperSha256", default)]
    pub wrapper_sha256: String,
    /// SHA-256 of the settings the code writes for a run, for a fixed
    /// reference run (so a change to what a run is held to shows).
    #[serde(rename = "settingsSha256", default)]
    pub settings_sha256: String,
}

/// The hex SHA-256 of some text.
fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes()).iter().fold(String::new(), |mut h, b| {
        let _ = write!(h, "{b:02x}");
        h
    })
}

/// What the current code writes as the wrapper.
fn current_wrapper_sha() -> String {
    sha256_hex(&wrapper::text(CLAUDE_PATH))
}

/// What the current code writes as a run's settings, for a reference run:
/// the same function the runner calls, with a fixed folder and no domains.
fn current_settings_sha() -> String {
    let make = xenonet_engine::delivery::apps::of("claude").and_then(|w| w.sandbox).and_then(|s| s.cell).map(|c| c.settings);
    let text = make.map(|make| {
        let reference = xenonet_adapter::delivery::CellSettingsPlan {
            folder: "/tmp/xn-in/reference",
            home: xenonet_engine::confine::CELL_HOME,
            temp: wrapper::GUEST_TEMP,
            domains: &[],
            git_is_folder: true,
            path: xenonet_engine::confine::CELL_PATH,
        };
        serde_json::to_string(&make(&reference)).unwrap_or_default()
    });
    sha256_hex(&text.unwrap_or_default())
}

impl Prepared {
    /// Why a run can't begin from this cell, when the wrapper or the
    /// settings the code writes now are not the ones it was prepared with.
    pub fn stale(&self) -> Option<String> {
        let differs = |what: &str| {
            format!("the prepared cell's {what} differs from what this XenoNet writes now, so a run would not be held to what it is meant to be held to: run `xenonet cells prepare` again")
        };
        if self.wrapper_sha256 != current_wrapper_sha() {
            return Some(differs("wrapper"));
        }
        (self.settings_sha256 != current_settings_sha()).then(|| differs("settings"))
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
/// (which reads an answer) and the Claude Code version (which is recorded).
fn install_steps() -> Vec<Step> {
    let quick = Duration::from_mins(2);
    let apt = |what, rest: &[&str]| {
        let mut a = argv(&["env", "DEBIAN_FRONTEND=noninteractive", "apt-get"]);
        a.extend(rest.iter().map(|r| (*r).to_owned()));
        Step { what, who: As::Root, argv: a, stdin: None, deadline: Duration::from_mins(10) }
    };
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
    ]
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
    pub fn hold_prepare_lock(&self) -> Result<File, ConfineError> {
        let file = self.open_lock()?;
        file.try_lock().map_err(|_| ConfineError::Host("a prepare or a run's clone is working on the prepared cell; try again in a minute".into()))?;
        Ok(file)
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
    pub fn prepared_for_run(&self, wall: &Wall) -> Result<(Prepared, File), ConfineError> {
        let lock = self.open_lock()?;
        lock.try_lock_shared().map_err(|_| {
            ConfineError::Host("`xenonet cells prepare` is working on the prepared cell, so nothing can be cloned from it now: try again when it has finished".into())
        })?;
        let prepared = self.prepared(wall)?.ok_or_else(|| ConfineError::NotPrepared { wall: wall.to_string() })?;
        if let Some(why) = prepared.stale() {
            return Err(ConfineError::Host(why));
        }
        Ok((prepared, lock))
    }

    /// Claude Code, the one app a prepared cell holds: its program is the wrapper.
    pub fn claude_apps() -> Vec<CellApp> {
        vec![CellApp { app: "claude".into(), program: CELL_RUN_PROGRAM.into() }]
    }

    /// Makes the prepared cell for `wall`, replacing any there is. It signs
    /// in to nothing: the cell holds Claude Code and no account.
    pub fn prepare(&self, wall: &Wall) -> Result<Prepared, ConfineError> {
        on_own_thread(|| self.prepare_async(wall))
    }

    async fn prepare_async(&self, wall: &Wall) -> Result<Prepared, ConfineError> {
        let name = self.prepared_name(wall)?;
        let lock = self.open_lock()?;
        // A run clones while it holds the shared lock, which is seconds.
        let waited = std::time::Instant::now();
        while lock.try_lock().is_err() {
            if waited.elapsed() > Duration::from_mins(2) {
                return Err(ConfineError::Host("another prepare, or a run cloning the prepared cell, did not finish in two minutes".into()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // Nothing says the old cell is ready from here on.
        let _ = std::fs::remove_file(self.record_file(wall));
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
        let mut guard = Guard { drivers: self.drivers.clone(), home: self.home.clone(), name: name.clone(), armed: true };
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
        for step in install_steps() {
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
        let version =
            driver.exec(name, &[CLAUDE_PATH.to_owned(), "--version".to_owned()], ExecOpts { deadline: Some(Duration::from_mins(1)), ..ExecOpts::default() }).await.map_err(host)?;
        if !version.success() {
            return Err(ConfineError::Host(format!("Claude Code is not at {CLAUDE_PATH} after its installer ran, or does not start: {}", version.stderr_lossy().trim())));
        }
        Ok(Prepared { cell: name.to_string(), version: version.stdout_lossy().trim().to_owned(), wrapper_sha256: current_wrapper_sha(), settings_sha256: current_settings_sha() })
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
            } else if line.contains("--version") {
                ok("2.1.999 (Claude Code)\n")
            } else {
                ok("")
            }
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner = CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.clone(), CellRunner::claude_apps())
            .with_prefix("adytum-test-")
            .expect("prefix");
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
        assert_eq!(made.wrapper_sha256, sha256_hex(&wrapper::text(CLAUDE_PATH)), "the hash of what was written is kept");
        assert!(made.stale().is_none());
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
        assert!(all.iter().all(|e| e.stdin.is_empty() || e.root), "only root steps carry files");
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

    #[test]
    fn a_run_cannot_clone_while_prepare_works() {
        let (root, driver, runner, wall) = setup("lock", "1\n");
        runner.prepare(&wall).expect("prepared");
        let held = runner.hold_prepare_lock().expect("the lock");
        let err = runner.prepared_for_run(&wall).expect_err("refused while it works");
        assert!(err.to_string().contains("xenonet cells prepare") && err.to_string().contains("working"), "{err}");
        drop(held);
        assert!(runner.prepared_for_run(&wall).is_ok());
        let _ = driver;
        let _ = std::fs::remove_dir_all(root);
    }
}
