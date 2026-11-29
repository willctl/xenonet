//! A Claude Code run in a cell: the runner's second way in, beside the
//! plain program of [`CellRunner::run`](super::CellRunner). It begins from the
//! prepared cell, signs in through the wrapper, and brings the result back
//! with what changed against what was staged.

use super::token::RunsToken;
use super::CellRunner;
use std::path::{Path, PathBuf};
use xenonet_engine::confine::{CellPlan, ConfineError};

/// One staged file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// What was copied into the cell: path, size and SHA-256 of every file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    pub files: Vec<Entry>,
}

/// What a run changed, as paths relative to the project, against the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl Manifest {
    /// The manifest of a folder.
    pub fn of(_dir: &Path) -> std::io::Result<Manifest> {
        todo!("the manifest")
    }

    /// What `result` has changed against this manifest. `.git` is not
    /// compared: the run's own is removed before the copy out.
    pub fn changes(&self, _result: &Path) -> std::io::Result<Changes> {
        todo!("the changes")
    }
}

/// A Claude Code start, ready to run in a cell.
pub struct ClaudeRun<'a> {
    /// Planned with the wrapper as the program and the prompt as stdin.
    pub plan: &'a CellPlan,
    pub token: &'a RunsToken,
    /// The domains the run's commands may reach: none unless named.
    pub domains: &'a [String],
}

/// What a Claude Code run in a cell left.
#[derive(Debug)]
pub struct ClaudeOutcome {
    pub cell: String,
    pub status: Option<i32>,
    pub timed_out: bool,
    /// Claude Code's own output, stream-json.
    pub stdout: Vec<u8>,
    /// A fresh folder holding the project as the cell left it.
    pub result: PathBuf,
    pub manifest: Manifest,
    pub changes: Changes,
    pub removed: bool,
}

impl CellRunner {
    /// Runs the plan in a clone of the prepared cell.
    pub fn run_claude(&self, _run: &ClaudeRun<'_>) -> Result<ClaudeOutcome, ConfineError> {
        todo!("the run")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adytum::testing::{failed, ok, Exec, FakeDriver};
    use adytum::{Arch, CellName, ImagePin, Kind, LimaOptions};
    use std::sync::{Arc, Mutex};
    use xenonet_engine::confine::{plan, wall_for_identity, CellApp, CellRequest, CELL_RUN_PROGRAM};

    const TOKEN: &str = "sk-ant-oat01-made-up-token";
    const GUEST: &str = "/tmp/xn-in/atlas";

    struct World {
        root: PathBuf,
        project: PathBuf,
        driver: FakeDriver,
        runner: CellRunner,
        wall: String,
        how: Arc<Mutex<How>>,
    }

    /// What the stand-in for Claude Code does when the cell runs it.
    #[derive(Default)]
    struct How {
        panics: bool,
        fails: bool,
        /// What `find` says it found in the guest folder.
        found: String,
    }

    fn world(tag: &str) -> World {
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-claude-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, project) = (root.join("adytum"), root.join("work/atlas"));
        for (f, text) in [("src/lib.rs", "old"), ("old.txt", "gone"), (".env", "KEY=made-up"), (".git/HEAD", "ref: refs/heads/main"), (".git/config", "[core]")] {
            let path = project.join(f);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(path, text).expect("file");
        }
        std::fs::create_dir_all(&home).expect("home");
        let driver = FakeDriver::in_folders(root.join("guests"));
        let how = Arc::new(Mutex::new(How::default()));
        let (d, h) = (driver.clone(), how.clone());
        driver.on_exec(move |e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("--version") {
                return ok("2.1.999 (Claude Code)\n");
            }
            if line.contains("ptrace_scope") {
                return ok("1\n");
            }
            if e.argv.first().is_some_and(|a| a == "env") {
                let how = h.lock().expect("lock");
                assert!(!how.panics, "this test's claude panics");
                if how.fails {
                    return failed(1, "this test's claude fails");
                }
                let guest = d.folder(&e.cell, GUEST).expect("a folder driver");
                std::fs::write(guest.join("notes.md"), "new").expect("a new file");
                std::fs::write(guest.join("src/lib.rs"), "changed").expect("a changed file");
                std::fs::remove_file(guest.join("old.txt")).expect("a removed file");
                return ok(
                    "{\"type\":\"system\",\"session_id\":\"0190d3e0-0000-7000-8000-00000000c001\"}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Tidied atlas.\",\"permission_denials\":[{\"tool_name\":\"WebFetch\"}]}\n",
                );
            }
            if e.root && line.starts_with("find ") {
                return ok(&h.lock().expect("lock").found);
            }
            ok("")
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let mut apps = CellRunner::claude_apps();
        apps.push(CellApp { app: "fake-agent".into(), program: "/bin/sh".into() });
        let runner = CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), home, apps).with_prefix("adytum-test-").expect("prefix");
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall").to_string();
        World { root, project, driver, runner, wall, how }
    }

    fn make_plan(w: &World, app: &str, prompt: &str) -> CellPlan {
        let person = xenonet_authz::PersonId::new("git:x").unwrap();
        let req = CellRequest {
            wall: &w.wall,
            signer_id: &person,
            app,
            args: &[],
            stdin: Some(prompt.as_bytes()),
            project: &w.project,
            protected: &[],
            offered_env: &[],
            host_home: "/Users/nova",
            copy_out: true,
            keep: false,
            deadline: None,
        };
        plan(&w.runner, &req).expect("a plan")
    }

    fn prepared(w: &World) {
        w.runner.prepare(&w.wall.parse().expect("wall")).expect("prepared");
    }

    fn go(w: &World, domains: &[String]) -> Result<ClaudeOutcome, ConfineError> {
        let token = RunsToken::new(TOKEN.into());
        let plan = make_plan(w, "claude", "tidy atlas");
        w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains })
    }

    fn execs(w: &World) -> Vec<Exec> {
        w.driver
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                adytum::testing::DriverCall::Exec(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    fn cleanup(w: &World) {
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_run_clones_the_prepared_cell_behind_the_same_wall_and_makes_none_from_nothing() {
        let w = world("clone");
        prepared(&w);
        let before = w.driver.calls().len();
        let out = go(&w, &[]).expect("runs");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        assert!(calls.iter().any(|c| c.starts_with("clone adytum-test-") && !c.contains("ready")), "{calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("create ")), "a run never makes a cell from the image: {calls:?}");
        let ready: CellName = format!("adytum-test-ready-{}", w.wall.rsplit('_').next().expect("hash")).parse().expect("name");
        // The fake forgets a removed cell's spec, so read the clone's from the ledger of calls it took.
        assert!(out.removed && w.driver.cells().iter().all(|(n, _)| n == &ready), "{:?}", w.driver.cells());
        cleanup(&w);
    }

    #[test]
    fn a_run_with_no_prepared_cell_is_refused_naming_the_command() {
        let w = world("none");
        let err = go(&w, &[]).expect_err("refused");
        assert!(matches!(err, ConfineError::NotPrepared { .. }), "{err}");
        assert!(err.to_string().contains("xenonet cells prepare"), "{err}");
        assert!(w.driver.calls().is_empty(), "nothing was made");
        cleanup(&w);
    }

    #[test]
    fn the_token_is_in_no_plan_log_record_error_or_file_copied_in_and_reaches_the_program_only_on_stdin() {
        let w = world("token");
        prepared(&w);
        let token = RunsToken::new(TOKEN.into());
        let plan = make_plan(&w, "claude", "tidy atlas");
        let before = w.driver.calls().len();
        let out = w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains: &[] }).expect("runs");
        assert!(!format!("{plan:?}").contains("made-up") && !format!("{token:?}").contains("made-up") && !format!("{out:?}").contains("made-up"));
        assert_eq!(plan.stdin.as_deref(), Some(b"tidy atlas".as_slice()), "the plan holds the prompt alone");
        let mut with_token = 0;
        for call in w.driver.calls().iter().skip(before) {
            if let adytum::testing::DriverCall::Exec(e) = call {
                assert!(e.env.is_empty() && !e.argv.join(" ").contains("made-up"), "{e:?}");
                if e.stdin.starts_with(TOKEN.as_bytes()) {
                    with_token += 1;
                    assert_eq!(e.stdin, format!("{TOKEN}\ntidy atlas").into_bytes());
                    assert!(!e.root && e.argv.last().is_some_and(|a| a == CELL_RUN_PROGRAM), "only the wrapper, as the cell's user: {e:?}");
                } else {
                    assert!(!String::from_utf8_lossy(&e.stdin).contains("made-up"), "{e:?}");
                }
            }
            assert!(!call.to_string().contains("made-up"), "{call}");
        }
        assert_eq!(with_token, 1, "it goes in once");
        // Nothing the cell was given, and nothing kept on the host, holds it.
        for dir in [w.root.join("guests"), w.root.join("adytum")] {
            assert!(!tree_holds(&dir, TOKEN), "{dir:?}");
        }
        let broken = {
            w.how.lock().expect("lock").fails = true;
            go(&w, &[]).expect("a failed claude is a result")
        };
        assert!(!format!("{broken:?}").contains("made-up"));
        cleanup(&w);
    }

    fn tree_holds(dir: &Path, needle: &str) -> bool {
        std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
            let p = e.path();
            if p.is_dir() {
                tree_holds(&p, needle)
            } else {
                std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle))
            }
        })
    }

    #[test]
    fn a_program_other_than_the_wrapper_is_refused_before_anything_is_made() {
        let w = world("program");
        prepared(&w);
        let before = w.driver.calls().len();
        let token = RunsToken::new(TOKEN.into());
        let plan = make_plan(&w, "fake-agent", "tidy atlas");
        let err = w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains: &[] }).expect_err("refused");
        assert!(matches!(err, ConfineError::ProgramRefused { ref program } if program == "/bin/sh"), "{err}");
        assert_eq!(w.driver.calls().len(), before, "nothing was made");
        cleanup(&w);
    }

    #[test]
    fn the_settings_are_written_as_root_outside_the_folder_with_the_sandbox_on_and_guest_paths() {
        let w = world("settings");
        prepared(&w);
        let before = execs(&w).len();
        go(&w, &["github.com".to_string()]).expect("runs");
        let all = execs(&w);
        let settings = all.iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(super::super::wrapper::SETTINGS_PATH)).expect("a root write of the settings");
        let v: serde_json::Value = serde_json::from_slice(&settings.stdin).expect("json");
        assert_eq!(v["sandbox"]["enabled"], true);
        assert_eq!(v["sandbox"]["autoAllowBashIfSandboxed"], true);
        assert_eq!(v["sandbox"]["filesystem"]["allowWrite"], serde_json::json!([GUEST]));
        assert_eq!(v["sandbox"]["network"]["allowedDomains"], serde_json::json!(["github.com"]));
        assert_eq!(v["hooks"], serde_json::json!({}));
        let text = String::from_utf8_lossy(&settings.stdin).into_owned();
        assert!(!text.contains("mcpServers") && !text.contains(&w.root.to_string_lossy().into_owned()) && !text.contains("/Users/"), "{text}");
        assert!(
            !v["sandbox"]["filesystem"]["denyWrite"].as_array().expect("denyWrite").iter().any(|d| d == &serde_json::json!(format!("{GUEST}/.git"))),
            "the staged copy has a .git folder, which stays writable"
        );
        let mcp = all.iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(super::super::wrapper::MCP_PATH)).expect("a root write of the empty MCP configuration");
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&mcp.stdin).expect("json"), serde_json::json!({ "mcpServers": {} }));
        // Without a .git folder in the staged copy, the folder itself is denied.
        std::fs::remove_dir_all(w.project.join(".git")).expect("rm");
        let before = execs(&w).len();
        go(&w, &[]).expect("runs");
        let settings = execs(&w).into_iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(super::super::wrapper::SETTINGS_PATH)).expect("settings");
        let v: serde_json::Value = serde_json::from_slice(&settings.stdin).expect("json");
        assert!(v["sandbox"]["filesystem"]["denyWrite"].as_array().expect("deny").iter().any(|d| d == &serde_json::json!(format!("{GUEST}/.git"))), "{v}");
        cleanup(&w);
    }

    #[test]
    fn the_result_comes_back_into_a_fresh_folder_after_the_guest_is_cleaned_up() {
        let w = world("copy");
        prepared(&w);
        let before = w.driver.calls().len();
        let out = go(&w, &[]).expect("runs");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        let at = |needle: &str| calls.iter().position(|c| c.contains(needle)).unwrap_or_else(|| panic!("{needle} in {calls:?}"));
        let (run, kill, rm, find, chmod, copy, remove) =
            (at("env -i -C"), at("pkill -KILL -u cell"), at(&format!("rm -rf -- {GUEST}/.git")), at(&format!("find -P {GUEST}")), at(&format!("chmod -R")), at("copy_out"), at("remove "));
        assert!(run < kill && kill < rm && rm < find && find < chmod && chmod < copy && copy < remove, "{calls:?}");
        for c in [kill, rm, find, chmod] {
            assert!(calls[c].starts_with("exec ") && calls[c].contains("(root)"), "as root: {}", calls[c]);
        }
        assert!(out.result.starts_with(w.root.join("adytum/xn-stage")) && out.result.ends_with("out"), "{:?}", out.result);
        assert!(out.result.join("notes.md").exists());
        assert!(out.stdout.starts_with(b"{\"type\":\"system\""));
        cleanup(&w);
    }

    #[test]
    fn a_result_with_anything_but_files_and_folders_is_refused_and_nothing_is_copied_out() {
        let w = world("find");
        prepared(&w);
        w.how.lock().expect("lock").found = format!("{GUEST}/link\n");
        let before = w.driver.calls().len();
        let err = go(&w, &[]).expect_err("refused");
        assert!(matches!(err, ConfineError::ResultRefused { ref path } if path.ends_with("link")), "{err}");
        assert!(!w.driver.calls().iter().skip(before).any(|c| c.to_string().starts_with("copy_out")), "never copied");
        assert!(std::fs::read_dir(w.root.join("adytum/xn-stage")).expect("stage").next().is_none(), "nothing of the run is kept");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the cell is gone");
        cleanup(&w);
    }

    #[test]
    fn what_changed_is_listed_against_what_was_staged() {
        let w = world("changes");
        prepared(&w);
        let out = go(&w, &[]).expect("runs");
        assert_eq!(out.changes, Changes { added: vec!["notes.md".into()], changed: vec!["src/lib.rs".into()], removed: vec!["old.txt".into()] });
        let paths: Vec<&str> = out.manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"src/lib.rs") && paths.contains(&"old.txt") && !paths.contains(&".env") && !paths.contains(&".git/config"), "{paths:?}");
        let lib = out.manifest.files.iter().find(|f| f.path == "src/lib.rs").expect("an entry");
        assert_eq!((lib.size, lib.sha256.len()), (3, 64));
        cleanup(&w);
    }

    #[test]
    fn the_manifest_and_its_changes_read_a_folder() {
        let d = std::env::temp_dir().join(format!("xn-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).expect("dirs");
        std::fs::write(d.join("a/b/c.txt"), "abc").expect("file");
        std::fs::write(d.join("top.txt"), "").expect("file");
        let m = Manifest::of(&d).expect("manifest");
        assert_eq!(m.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a/b/c.txt", "top.txt"], "sorted, relative, with /");
        assert_eq!(m.files[0].sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(m.changes(&d).expect("none"), Changes::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_cell_is_removed_when_the_run_fails_or_panics() {
        let w = world("end");
        prepared(&w);
        w.how.lock().expect("lock").fails = true;
        // A claude that exits nonzero still ends as a run: the result comes back and the cell goes.
        let out = go(&w, &[]).expect("a failed claude is a run");
        assert_eq!(out.status, Some(1));
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        {
            let mut how = w.how.lock().expect("lock");
            how.fails = false;
            how.panics = true;
        }
        let err = go(&w, &[]).expect_err("a panic is an error");
        assert!(matches!(err, ConfineError::Host(ref m) if m.contains("stopped unexpectedly")), "{err}");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the guard removed the clone: {:?}", w.driver.cells());
        cleanup(&w);
    }
}
