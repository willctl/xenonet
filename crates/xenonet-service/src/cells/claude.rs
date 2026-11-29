//! A Claude Code run in a cell: the runner's second way in, beside the
//! plain program of [`CellRunner::run`](super::CellRunner). It begins from the
//! prepared cell, signs in through the wrapper, and brings the result back
//! with what changed against what was staged.

use super::token::RunsToken;
use super::{check_plain, host, on_own_thread, stage_project, wrapper, CellRunner, Guard, GUEST_IN};
use adytum::{CellName, CellSpec, Cells, ExecOpts, Resources};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use xenonet_adapter::delivery::CellSettingsPlan;
use xenonet_engine::confine::{check_project_unchanged, CellPlan, ConfineError, CELL_HOME, CELL_RUN_PROGRAM};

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

/// Every plain file under `dir` as (path with `/`, size, SHA-256), sorted.
fn files_of(dir: &Path) -> std::io::Result<Vec<Entry>> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<Entry>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &rel, out)?;
            } else if kind.is_file() {
                let bytes = std::fs::read(entry.path())?;
                let sha256 = Sha256::digest(&bytes).iter().fold(String::new(), |mut h, b| {
                    let _ = write!(h, "{b:02x}");
                    h
                });
                out.push(Entry { path: rel, size: bytes.len() as u64, sha256 });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

impl Manifest {
    /// The manifest of a folder.
    pub fn of(dir: &Path) -> std::io::Result<Manifest> {
        Ok(Manifest { files: files_of(dir)? })
    }

    /// What `result` has changed against this manifest. The project's own
    /// `.git` is not compared: the run's is removed before the copy out.
    pub fn changes(&self, result: &Path) -> std::io::Result<Changes> {
        let skip = |path: &str| path == ".git" || path.starts_with(".git/");
        let before: BTreeMap<&str, &str> = self.files.iter().filter(|f| !skip(&f.path)).map(|f| (f.path.as_str(), f.sha256.as_str())).collect();
        let after = files_of(result)?;
        let after: BTreeMap<&str, &str> = after.iter().filter(|f| !skip(&f.path)).map(|f| (f.path.as_str(), f.sha256.as_str())).collect::<BTreeMap<_, _>>();
        let mut changes = Changes::default();
        for (path, sha) in &after {
            match before.get(path) {
                None => changes.added.push((*path).to_owned()),
                Some(was) if was != sha => changes.changed.push((*path).to_owned()),
                Some(_) => {}
            }
        }
        changes.removed = before.keys().filter(|p| !after.contains_key(*p)).map(|p| (*p).to_owned()).collect();
        Ok(changes)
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
    /// The end of what it wrote to standard error, with control characters made spaces.
    pub stderr: String,
    /// A fresh folder holding the project as the cell left it.
    pub result: PathBuf,
    pub manifest: Manifest,
    pub changes: Changes,
    pub removed: bool,
}

/// A path or a line the guest made, as one safe line of text.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect()
}

/// What `install` writes as root, from standard input.
fn root_file(path: &str, text: &str) -> (Vec<String>, ExecOpts) {
    let argv = ["install", "-m", "0644", "-o", "root", "-g", "root", "/dev/stdin", path].map(String::from).to_vec();
    (argv, ExecOpts { stdin: Some(text.as_bytes().to_vec()), deadline: Some(Duration::from_mins(1)), ..ExecOpts::root() })
}

impl CellRunner {
    /// Runs the plan in a clone of the prepared cell: the program is the
    /// wrapper, the sign-in goes in first on standard input and then the
    /// prompt, and what comes back is the result folder, the manifest and
    /// the changes. The cell is removed however this ends.
    pub fn run_claude(&self, run: &ClaudeRun<'_>) -> Result<ClaudeOutcome, ConfineError> {
        on_own_thread(|| self.run_claude_async(run))
    }

    async fn run_claude_async(&self, run: &ClaudeRun<'_>) -> Result<ClaudeOutcome, ConfineError> {
        let plan = run.plan;
        // The only program that is handed the sign-in: any other would
        // take its first line, the token, for something else.
        if plan.program != CELL_RUN_PROGRAM {
            return Err(ConfineError::ProgramRefused { program: plan.program.clone() });
        }
        if !run.token.is_one_line() {
            return Err(ConfineError::NoSignIn);
        }
        check_project_unchanged(plan)?;
        let (prepared, lock) = self.prepared_for_run(&plan.wall)?;
        let from: CellName = prepared.cell.parse().map_err(host)?;
        let name = self.new_name()?;
        let stage = self.fresh_stage(&name)?;
        let result = self.claude_cell(run, &from, &name, &stage, lock).await;
        let _ = std::fs::remove_dir_all(stage.join("in"));
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&stage);
        }
        result
    }

    /// The cell's whole life, as `run_cell`'s, but from a clone.
    async fn claude_cell(&self, run: &ClaudeRun<'_>, from: &CellName, name: &CellName, stage: &Path, lock: std::fs::File) -> Result<ClaudeOutcome, ConfineError> {
        let cells = self.cells()?;
        cells.reconcile().await.map_err(host)?;
        let spec = CellSpec {
            name: name.clone(),
            kind: self.kind.clone(),
            parent: None,
            wall: run.plan.wall.clone(),
            resources: Resources::default(),
            ports: Vec::new(),
            mounts: Vec::new(),
            sealed: true,
            network: None,
            clone_from: Some(from.clone()),
        };
        cells.create(&spec).await.map_err(host)?;
        // Cloned: a prepare may work again.
        drop(lock);
        let mut guard = Guard { drivers: self.drivers.clone(), home: self.home.clone(), name: name.clone(), armed: true };
        let ran = self.claude_in(&cells, name, run, stage).await;
        let removal = guard.remove(&cells).await;
        match (ran, removal) {
            (Ok(mut out), Ok(())) => {
                out.removed = true;
                Ok(out)
            }
            (Ok(out), Err(why)) => Err(ConfineError::NotRemoved {
                cell: name.to_string(),
                why,
                result: format!("exit status {:?}, {} changes", out.status, out.changes.added.len() + out.changes.changed.len() + out.changes.removed.len()),
            }),
            (Err(e), Ok(())) => Err(e),
            (Err(e), Err(why)) => Err(ConfineError::NotRemoved { cell: name.to_string(), why, result: e.to_string() }),
        }
    }

    async fn claude_in(&self, cells: &Cells, name: &CellName, run: &ClaudeRun<'_>, stage: &Path) -> Result<ClaudeOutcome, ConfineError> {
        let plan = run.plan;
        cells.start(name).await.map_err(host)?;
        let driver = cells.driver_of(name).map_err(host)?;
        let folder = Self::project_folder_name(&plan.project)?;
        let guest = format!("{GUEST_IN}/{folder}");
        let as_cell = |deadline: Duration| ExecOpts { deadline: Some(deadline), ..ExecOpts::default() };
        let exec_ok = |what: &'static str, out: adytum::exec::Output| {
            if out.success() {
                Ok(())
            } else {
                Err(ConfineError::Host(format!("{what}: {}", plain(out.stderr_lossy().trim()))))
            }
        };
        let made = driver.exec(name, &["mkdir", "-p", "--", CELL_HOME, wrapper::GUEST_TEMP].map(String::from), as_cell(Duration::from_mins(2))).await.map_err(host)?;
        exec_ok("the cell's home could not be made", made)?;

        // What goes in, and what was sent, by hash.
        let staged = stage.join("in");
        std::fs::create_dir(&staged).map_err(|e| ConfineError::Host(format!("the staged copy could not be made: {e}")))?;
        stage_project(&plan.project, &staged, &plan.copy_exclude).map_err(|e| ConfineError::Host(format!("the project could not be staged: {e}")))?;
        let git_is_folder = std::fs::symlink_metadata(staged.join(".git")).is_ok_and(|m| m.is_dir());
        let manifest = Manifest::of(&staged).map_err(|e| ConfineError::Host(format!("the staged copy could not be listed: {e}")))?;
        driver.copy_in(name, &staged, &guest, None).await.map_err(host)?;

        // The settings the run is held to, root-owned in a folder the cell's
        // user cannot write, so nothing in the folder or the temp folder is
        // loaded in their place.
        let make = xenonet_engine::delivery::apps::of(&plan.app)
            .and_then(|w| w.sandbox)
            .and_then(|s| s.cell)
            .ok_or_else(|| ConfineError::Host(format!("{} has no settings for a run in a cell", plan.app)))?;
        let settings = make(&CellSettingsPlan { folder: &guest, home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: run.domains, git_is_folder });
        let text = |v: &serde_json::Value| format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default());
        for (path, body) in [(wrapper::SETTINGS_PATH, text(&settings)), (wrapper::MCP_PATH, text(&serde_json::json!({ "mcpServers": {} })))] {
            let (argv, opts) = root_file(path, &body);
            let out = driver.exec(name, &argv, opts).await.map_err(host)?;
            exec_ok("the run's settings could not be written", out)?;
        }

        // The driver runs it as the cell's user. `env -i` empties whatever
        // the guest's login gave, then names exactly the plan's variables.
        let mut argv: Vec<String> = ["env", "-i", "-C"].map(String::from).to_vec();
        argv.push(guest.clone());
        argv.extend(plan.env.iter().map(|(k, v)| format!("{k}={v}")));
        argv.push(plan.program.clone());
        argv.extend(plan.args.iter().cloned());
        // The one place the token meets the prompt.
        let stdin = run.token.then_prompt(plan.stdin.as_deref().unwrap_or_default());
        let opts = ExecOpts { stdin: Some(stdin), deadline: Some(plan.deadline.unwrap_or(super::DEFAULT_DEADLINE)), ..ExecOpts::default() };
        let out = driver.exec(name, &argv, opts).await.map_err(host)?;

        // Nothing of the cell's user runs from here, and nothing it left
        // that is not a plain file or folder, nor its own git folder (whose
        // hooks and config a host's git would run), is brought out.
        let root = |argv: Vec<String>| (argv, ExecOpts { deadline: Some(Duration::from_mins(2)), ..ExecOpts::root() });
        let find = ["find", "-P", &guest, "-mindepth", "1", "!", "(", "-type", "f", "-o", "-type", "d", ")", "-print", "-quit"].map(String::from).to_vec();
        for (what, (argv, opts)) in [
            ("stopping the cell's programs", root(["pkill", "-KILL", "-u", "cell"].map(String::from).to_vec())),
            ("removing the run's .git", root(["rm", "-rf", "--", &format!("{guest}/.git")].map(String::from).to_vec())),
        ] {
            let done = driver.exec(name, &argv, opts).await.map_err(host)?;
            // pkill says 1 when nothing was left to kill.
            if what.starts_with("removing") && !done.success() {
                return Err(ConfineError::Host(format!("{what} failed: {}", plain(done.stderr_lossy().trim()))));
            }
        }
        let (argv, opts) = root(find);
        let found = driver.exec(name, &argv, opts).await.map_err(host)?;
        if !found.success() {
            return Err(ConfineError::Host(format!("looking at what the run left failed: {}", plain(found.stderr_lossy().trim()))));
        }
        if let Some(first) = found.stdout_lossy().lines().next().filter(|l| !l.trim().is_empty()) {
            return Err(ConfineError::ResultRefused { path: plain(first.trim()) });
        }
        let (argv, opts) = root(["chmod", "-R", "u+rwX,go+rX", "--", &guest].map(String::from).to_vec());
        exec_ok("the result could not be made readable", driver.exec(name, &argv, opts).await.map_err(host)?)?;

        let dest = stage.join("out");
        std::fs::create_dir(&dest).map_err(|e| ConfineError::Host(format!("the folder for the result could not be made (it must not exist): {e}")))?;
        driver.copy_out(name, &guest, &dest).await.map_err(host)?;
        check_plain(&dest)?;
        let changes = manifest.changes(&dest).map_err(|e| ConfineError::Host(format!("the result could not be compared with what was staged: {e}")))?;
        let stderr: String = out.stderr_lossy().chars().rev().take(2000).collect::<Vec<_>>().into_iter().rev().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).collect();
        Ok(ClaudeOutcome { cell: name.to_string(), status: out.status, timed_out: out.timed_out, stdout: out.stdout, stderr, result: dest, manifest, changes, removed: false })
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
        /// The spec of the cell the run was made in, as the driver had it
        /// while the program ran (the fake forgets a removed cell's).
        spec: Option<CellSpec>,
    }

    fn world(tag: &str) -> World {
        xenonet_platforms::install();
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
            if e.argv.iter().take(2).eq(["env", "-i"]) {
                let mut how = h.lock().expect("lock");
                how.spec = d.spec(&e.cell);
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
        let spec = w.how.lock().expect("lock").spec.clone().expect("the cell's spec while it ran");
        assert_eq!(spec.wall.to_string(), w.wall);
        assert_eq!(spec.clone_from.as_ref(), Some(&ready), "a clone of the prepared cell");
        assert!(spec.sealed && spec.mounts.is_empty() && spec.ports.is_empty() && spec.network.is_none(), "{spec:?}");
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
        let settings = all.iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(wrapper::SETTINGS_PATH)).expect("a root write of the settings");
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
        let mcp = all.iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(wrapper::MCP_PATH)).expect("a root write of the empty MCP configuration");
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&mcp.stdin).expect("json"), serde_json::json!({ "mcpServers": {} }));
        // Without a .git folder in the staged copy, the folder itself is denied.
        std::fs::remove_dir_all(w.project.join(".git")).expect("rm");
        let before = execs(&w).len();
        go(&w, &[]).expect("runs");
        let settings = execs(&w).into_iter().skip(before).find(|e| e.root && e.argv.join(" ").contains(wrapper::SETTINGS_PATH)).expect("settings");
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
            (at("env -i -C"), at("pkill -KILL -u cell"), at(&format!("rm -rf -- {GUEST}/.git")), at(&format!("find -P {GUEST}")), at("chmod -R"), at("copy_out"), at("remove "));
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
