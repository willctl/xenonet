//! The prepared cell: one per wall, made by `xenonet cells prepare`, that
//! every Claude Code run in a cell is a clone of. It holds what a run needs
//! installed once (bubblewrap for Claude Code's sandbox, git, the wrapper,
//! Claude Code itself) so a run begins in seconds and the person's sign-in
//! is never in it.

use super::CellRunner;
use adytum::Wall;
use xenonet_engine::confine::ConfineError;

/// What a prepared cell holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prepared {
    pub cell: String,
    /// `claude --version`, as the cell said it.
    pub claude: String,
}

impl CellRunner {
    /// The prepared cell for `wall`, if there is one.
    pub fn prepared(&self, _wall: &Wall) -> Result<Option<Prepared>, ConfineError> {
        todo!("the prepared cell")
    }

    /// Makes the prepared cell for `wall`, replacing any there is.
    pub fn prepare(&self, _wall: &Wall) -> Result<Prepared, ConfineError> {
        todo!("prepare")
    }

    /// Holds the lock that keeps runs from cloning (what `prepare` holds).
    pub fn hold_prepare_lock(&self) -> Result<std::fs::File, ConfineError> {
        todo!("the lock")
    }

    /// The prepared cell for a run to clone: refused while a prepare works.
    pub fn prepared_for_run(&self, _wall: &Wall) -> Result<Prepared, ConfineError> {
        todo!("the lock")
    }

    /// Claude Code, the one app a prepared cell holds: its program is the wrapper.
    pub fn claude_apps() -> Vec<xenonet_engine::confine::CellApp> {
        Vec::new()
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
        let runner = CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.clone(), CellRunner::claude_apps()).with_prefix("adytum-test-").expect("prefix");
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
        assert_eq!(made, Prepared { cell: format!("adytum-test-ready-{hash}"), claude: "2.1.999 (Claude Code)".into() });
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
