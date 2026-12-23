//! A Claude Code run in a cell: the runner's second way in, beside the
//! plain program of [`CellRunner::run`](super::CellRunner). It begins from the
//! prepared cell, signs in through the wrapper, and brings the result back
//! with what changed against what was staged. The steps every app's run
//! shares are in `shared`; this is what is Claude Code's: its wrapper, its
//! settings and its sign-in.

use super::secret::RunSecret;
pub use super::shared::{Changes, Entry, Manifest};
use super::shared::{Guest, Job, Setup};
use super::{wrapper, CellRunner};
use xenonet_adapter::delivery::CellSettingsPlan;
use xenonet_engine::confine::{CellPlan, ConfineError, CELL_HOME, CELL_PATH, CELL_RUN_PROGRAM};

/// What a Claude Code run in a cell left.
pub type ClaudeOutcome = super::shared::Outcome;

/// A Claude Code start, ready to run in a cell.
pub struct ClaudeRun<'a> {
    /// Planned with the wrapper as the program and the prompt as stdin.
    pub plan: &'a CellPlan,
    pub token: &'a RunSecret,
    /// The domains the run's commands may reach: none unless named.
    pub domains: &'a [String],
}

impl Job for ClaudeRun<'_> {
    fn plan(&self) -> &CellPlan {
        self.plan
    }

    fn app(&self) -> &'static str {
        "claude"
    }

    fn wrapper(&self) -> &'static str {
        CELL_RUN_PROGRAM
    }

    fn signed_in(&self) -> bool {
        self.token.is_one_line()
    }

    fn stdin(&self) -> Vec<u8> {
        self.token.then_prompt(self.plan.stdin.as_deref().unwrap_or_default())
    }

    fn redact(&self, text: &str) -> String {
        self.token.redact(text)
    }

    fn folders(&self) -> Vec<String> {
        vec![CELL_HOME.to_owned(), wrapper::GUEST_TEMP.to_owned()]
    }

    fn setup(&self, guest: &Guest<'_>) -> Result<Vec<Setup>, ConfineError> {
        let plan = self.plan;
        let make = xenonet_engine::delivery::apps::of(&plan.app)
            .and_then(|w| w.sandbox)
            .and_then(|s| s.cell)
            .map(|c| c.settings)
            .ok_or_else(|| ConfineError::Host(format!("{} has no settings for a run in a cell", plan.app)))?;
        let settings = make(&CellSettingsPlan {
            folder: guest.folder,
            home: CELL_HOME,
            temp: wrapper::GUEST_TEMP,
            domains: self.domains,
            git_is_folder: guest.git_is_folder,
            path: CELL_PATH,
            chatgpt: false,
        });
        let text = |v: &serde_json::Value| format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default());
        let (settings_text, mcp_text) = (text(&settings), text(&serde_json::json!({ "mcpServers": {} })));
        Ok(vec![
            Setup::root_file("the run's settings could not be written", wrapper::SETTINGS_PATH, &settings_text),
            Setup::root_file("the run's settings could not be written", wrapper::MCP_PATH, &mcp_text),
        ])
    }
}

impl CellRunner {
    /// Runs the plan in a clone of the prepared cell: the program is the
    /// wrapper, the sign-in goes in first on standard input and then the
    /// prompt, and what comes back is the result folder, the manifest and
    /// the changes. The cell, called `cell`, is removed however this ends.
    pub fn run_claude(&self, run: &ClaudeRun<'_>, cell: &adytum::CellName) -> Result<ClaudeOutcome, ConfineError> {
        self.run_job(run, cell)
    }
}

#[cfg(test)]
mod tests {
    use super::super::shared::{plain, Hidden};
    use super::*;
    use adytum::testing::{failed, ok, Exec, FakeDriver};
    use adytum::{Arch, CellName, ImagePin, Kind, LimaOptions};
    use adytum::{CellSpec, ExecOpts};
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};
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
        /// What a failing claude writes to standard error, when it is not the fixed words.
        stderr: Option<String>,
        /// What a succeeding claude writes to standard output instead of its events.
        stdout: Option<String>,
        /// What `find` says it found in the guest folder.
        found: String,
        /// The guest folder is not what the run was given (a link, or not the
        /// cell's own): the check of its owner finds nothing.
        swapped: bool,
        /// How many times `pgrep` still finds a process of the cell's user.
        survivors: usize,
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
            if let Some(said) = crate::cells::prepare::fake_codex_answer(&line) {
                return said;
            }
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
                    return failed(1, how.stderr.as_deref().unwrap_or("this test's claude fails"));
                }
                let guest = d.folder(&e.cell, GUEST).expect("a folder driver");
                std::fs::write(guest.join("notes.md"), "new").expect("a new file");
                std::fs::write(guest.join("src/lib.rs"), "changed").expect("a changed file");
                std::fs::remove_file(guest.join("old.txt")).expect("a removed file");
                if let Some(said) = &how.stdout {
                    return ok(said);
                }
                return ok(
                    "{\"type\":\"system\",\"session_id\":\"0190d3e0-0000-7000-8000-00000000c001\"}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Tidied atlas.\",\"permission_denials\":[{\"tool_name\":\"WebFetch\"}]}\n",
                );
            }
            if e.root && line.starts_with("find -P") && line.contains("-maxdepth 0") {
                return if h.lock().expect("lock").swapped { ok("") } else { ok(&format!("{}\n", e.argv[2])) };
            }
            if e.argv.first().is_some_and(|a| a == "pgrep") {
                let mut how = h.lock().expect("lock");
                return if how.survivors > 0 {
                    how.survivors -= 1;
                    ok("4242\n")
                } else {
                    failed(1, "")
                };
            }
            if e.root && line.starts_with("find ") {
                return ok(&h.lock().expect("lock").found);
            }
            ok("")
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let mut apps = CellRunner::apps();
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
        let token = RunSecret::new(TOKEN.into());
        let plan = make_plan(w, "claude", "tidy atlas");
        w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains }, &w.runner.new_name().expect("a name"))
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
        let token = RunSecret::new(TOKEN.into());
        let plan = make_plan(&w, "claude", "tidy atlas");
        let before = w.driver.calls().len();
        let out = w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains: &[] }, &w.runner.new_name().expect("a name")).expect("runs");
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
        let token = RunSecret::new(TOKEN.into());
        let plan = make_plan(&w, "fake-agent", "tidy atlas");
        let err = w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains: &[] }, &w.runner.new_name().expect("a name")).expect_err("refused");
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
        let (run, kill, rm, find, chmod, copy, remove) = (
            at("env -i -C"),
            at("runuser -u cell -- kill -KILL -1"),
            at(&format!("rm -rf -- {GUEST}/.git")),
            at(&format!("find -P {GUEST} -mindepth 0")),
            at("-exec chmod"),
            at("copy_out"),
            at("remove "),
        );
        assert!(run < kill && kill < rm && rm < find && find < chmod && chmod < copy && copy < remove, "{calls:?}");
        for c in [kill, rm, find, chmod] {
            assert!(calls[c].starts_with("exec ") && calls[c].contains("(root)"), "as root: {}", calls[c]);
        }
        assert!(calls.iter().any(|c| c.contains("pgrep -u cell")), "it looks for what is left: {calls:?}");
        assert!(!calls.iter().any(|c| c.contains("chmod -R") || c.contains("pkill")), "no recursive chmod that follows a link, no one pass of pkill: {calls:?}");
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
    fn the_guest_folder_is_made_by_root_inside_a_root_owned_folder_before_anything_is_copied_in() {
        let w = world("owner");
        prepared(&w);
        let before = w.driver.calls().len();
        go(&w, &[]).expect("runs");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        let at = |needle: &str| calls.iter().position(|c| c.contains(needle)).unwrap_or_else(|| panic!("{needle} in {calls:?}"));
        let (top, own, copy) = (at("install -d -o root -g root -m 0755 /tmp/xn-in"), at(&format!("install -d -o cell -g cell -m 0755 {GUEST}")), at("copy_in"));
        assert!(top < own && own < copy, "{calls:?}");
        for c in [top, own] {
            assert!(calls[c].contains("(root)"), "as root: {}", calls[c]);
        }
        cleanup(&w);
    }

    #[test]
    fn a_guest_folder_that_is_no_longer_the_cells_own_directory_is_refused_before_root_touches_it() {
        let w = world("swapped");
        prepared(&w);
        w.how.lock().expect("lock").swapped = true;
        let before = w.driver.calls().len();
        let err = go(&w, &[]).expect_err("refused");
        assert!(err.to_string().contains("is not a plain folder owned by cell"), "{err}");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        let stop = calls.iter().position(|c| c.contains("kill -KILL")).expect("the cell's programs are stopped first");
        let refused = calls.iter().position(|c| c.contains("-maxdepth 0") && c.contains(GUEST)).expect("the guest is checked");
        assert!(stop < refused, "{calls:?}");
        for after in &calls[refused..] {
            assert!(!after.contains("rm -rf") && !after.contains("chmod") && !after.starts_with("copy_out"), "root touched it after the check failed: {after}");
        }
        cleanup(&w);
    }

    #[test]
    fn the_cells_programs_are_killed_by_the_kernel_until_none_is_left_and_a_survivor_refuses_the_copy_out() {
        let w = world("kill");
        prepared(&w);
        w.how.lock().expect("lock").survivors = 3;
        let before = w.driver.calls().len();
        go(&w, &[]).expect("runs once they are gone");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        assert_eq!(calls.iter().filter(|c| c.contains("runuser -u cell -- kill -KILL -1")).count(), 4, "again until pgrep finds none: {calls:?}");
        let last_kill = calls.iter().rposition(|c| c.contains("kill -KILL")).expect("kill");
        assert!(calls[last_kill..].iter().position(|c| c.contains("pgrep")).is_some(), "{calls:?}");
        // One that keeps coming back is not waited for forever.
        w.how.lock().expect("lock").survivors = 1000;
        let before = w.driver.calls().len();
        let err = go(&w, &[]).expect_err("refused");
        assert!(err.to_string().contains("could not all be stopped"), "{err}");
        let calls: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        assert_eq!(calls.iter().filter(|c| c.contains("kill -KILL")).count(), 10, "bounded: {calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("copy_out")), "nothing is copied out of a cell that still runs a program");
        cleanup(&w);
    }

    #[test]
    fn a_prepared_cell_whose_wrapper_or_settings_differ_from_what_the_code_writes_now_is_refused_naming_prepare() {
        let w = world("stale");
        prepared(&w);
        let record = w.root.join("adytum/xn-ready").join(format!("{}.json", w.wall));
        let original = std::fs::read_to_string(&record).expect("the record");
        let v: serde_json::Value = serde_json::from_str(&original).expect("json");
        let claude = v["apps"].as_array().and_then(|a| a.iter().position(|e| e["app"] == "claude")).expect("claude's entry");
        assert_eq!(v["apps"][claude]["wrapperSha256"].as_str().map(str::len), Some(64), "{v}");
        assert_eq!(v["apps"][claude]["settingsSha256"].as_str().map(str::len), Some(64), "{v}");
        for field in ["wrapperSha256", "settingsSha256"] {
            let mut stale = v.clone();
            stale["apps"][claude][field] = serde_json::json!("0".repeat(64));
            std::fs::write(&record, stale.to_string()).expect("write");
            let before = w.driver.calls().len();
            let err = go(&w, &[]).expect_err("refused");
            assert!(err.to_string().contains("xenonet cells prepare") && err.to_string().contains("differs"), "{field}: {err}");
            assert_eq!(w.driver.calls().len(), before, "nothing was made");
        }
        // A record from before the apps were kept is stale too.
        let mut old = v.clone();
        old.as_object_mut().expect("object").remove("apps");
        std::fs::write(&record, old.to_string()).expect("write");
        assert!(go(&w, &[]).expect_err("refused").to_string().contains("xenonet cells prepare"));
        std::fs::write(&record, original).expect("restore");
        go(&w, &[]).expect("runs when it matches");
        cleanup(&w);
    }

    #[test]
    fn the_stderr_the_record_keeps_has_neither_the_token_nor_anything_shaped_like_a_key() {
        let w = world("stderr");
        prepared(&w);
        {
            let mut how = w.how.lock().expect("lock");
            how.fails = true;
            how.stderr = Some(format!("401: bad credential {TOKEN} (also sk-proj-{} and sk-ant-{})", "a1".repeat(12), "b2".repeat(12)));
        }
        let out = go(&w, &[]).expect("a failed claude is a result");
        assert!(out.stderr.contains("401") && out.stderr.contains("[key]"), "{}", out.stderr);
        assert!(!out.stderr.contains("made-up") && !out.stderr.contains("sk-proj") && !out.stderr.contains("sk-ant"), "{}", out.stderr);
        cleanup(&w);
    }

    #[test]
    fn the_output_the_record_keeps_has_neither_the_token_nor_anything_shaped_like_a_key() {
        let w = world("stdout");
        prepared(&w);
        w.how.lock().expect("lock").stdout = Some(format!("{{\"type\":\"result\",\"result\":\"I was given {TOKEN} and sk-proj-{}\"}}\n", "a1".repeat(12)));
        let out = go(&w, &[]).expect("runs");
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(said.contains("I was given [key] and [key]"), "{said}");
        assert!(!said.contains("made-up") && !said.contains("sk-proj"), "{said}");
        cleanup(&w);
    }

    #[test]
    fn a_name_with_an_invisible_formatting_character_is_shown_without_it() {
        let shown = plain("src/evil\u{202e}txt.rs\u{2066}\u{200b}\ncontrol\u{7}");
        assert!(!shown.chars().any(|c| c.is_control() || matches!(c, '\u{202e}' | '\u{2066}' | '\u{200b}')), "{shown:?}");
        assert!(shown.contains("evil") && shown.contains("txt.rs"));
    }

    #[test]
    fn the_tokens_options_say_nothing_of_it_and_no_other_code_formats_exec_options() {
        let hidden = Hidden(ExecOpts { stdin: Some(TOKEN.as_bytes().to_vec()), ..ExecOpts::default() });
        let shown = format!("{hidden:?} {:?}", Some(&hidden));
        assert!(!shown.contains("made-up") && !shown.contains("115, 107"), "{shown}");
        // What the runner builds is never printed: Adytum's own `Debug` shows the bytes.
        for (file, text) in [
            ("claude.rs", include_str!("claude.rs")),
            ("shared.rs", include_str!("shared.rs")),
            ("../cells.rs", include_str!("../cells.rs")),
            ("prepare.rs", include_str!("prepare.rs")),
        ] {
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            for bad in ["{opts", "opts:?", "{:?}\", opts", "dbg!(opts", "format!(\"{opts"] {
                assert!(!code.contains(bad), "{file} formats an ExecOpts: {bad}");
            }
        }
    }

    #[test]
    fn a_large_file_is_hashed_in_blocks_with_its_size() {
        let d = std::env::temp_dir().join(format!("xn-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("dir");
        // More than one block, and not a whole number of them.
        let big: Vec<u8> = (0..(64 * 1024 * 2 + 17)).map(|i| (i % 251) as u8).collect();
        std::fs::write(d.join("big.bin"), &big).expect("file");
        let m = Manifest::of(&d).expect("manifest");
        let want = Sha256::digest(&big).iter().fold(String::new(), |mut h, b| {
            let _ = write!(h, "{b:02x}");
            h
        });
        assert_eq!((m.files[0].size, m.files[0].sha256.as_str()), (big.len() as u64, want.as_str()));
        let _ = std::fs::remove_dir_all(&d);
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

    /// The fake, but a run's program changes a file and then never ends.
    #[derive(Clone)]
    struct Hangs(FakeDriver);

    #[async_trait::async_trait]
    impl adytum::Driver for Hangs {
        async fn create(&self, spec: &CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.0.create(spec, id).await
        }
        async fn start(&self, name: &CellName) -> adytum::Result<()> {
            self.0.start(name).await
        }
        async fn exec(&self, name: &CellName, argv: &[String], opts: ExecOpts) -> adytum::Result<adytum::exec::Output> {
            let out = self.0.exec(name, argv, opts).await?;
            if argv.iter().take(2).eq(["env", "-i"]) {
                std::future::pending::<()>().await;
            }
            Ok(out)
        }
        async fn stream(&self, name: &CellName, argv: &[String], opts: ExecOpts) -> adytum::Result<adytum::exec::Duplex> {
            self.0.stream(name, argv, opts).await
        }
        async fn copy_in(&self, name: &CellName, host: &Path, guest: &str, owner: Option<&adytum::GuestUser>) -> adytum::Result<()> {
            self.0.copy_in(name, host, guest, owner).await
        }
        async fn copy_out(&self, name: &CellName, guest: &str, host: &Path) -> adytum::Result<()> {
            self.0.copy_out(name, guest, host).await
        }
        async fn stop(&self, name: &CellName) -> adytum::Result<()> {
            self.0.stop(name).await
        }
        async fn remove(&self, name: &CellName, id: &adytum::CellId) -> adytum::Result<()> {
            self.0.remove(name, id).await
        }
        async fn list(&self) -> adytum::Result<Vec<adytum::Listed>> {
            self.0.list().await
        }
        async fn clone_cell(&self, from: &CellName, to: &CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.0.clone_cell(from, to, id).await
        }
    }

    impl adytum::Drivers for Hangs {
        fn driver(&self, _kind: adytum::KindName, _host: adytum::Host) -> adytum::Result<Arc<dyn adytum::Driver>> {
            Ok(Arc::new(self.clone()))
        }
        fn machine_kinds(&self) -> Vec<adytum::KindName> {
            vec![adytum::KindName::Lima]
        }
    }

    #[test]
    fn a_stopped_run_ends_mid_command_keeps_what_it_changed_and_leaves_no_cell() {
        use xenonet_engine::delivery::limits::Ended;
        let mut w = world("stopped");
        prepared(&w);
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        w.runner = CellRunner::with_drivers(Arc::new(Hangs(w.driver.clone())), Kind::Lima(LimaOptions::new(image)), w.root.join("adytum"), CellRunner::apps())
            .with_prefix("adytum-test-")
            .expect("prefix");
        let (name, other) = (w.runner.new_name().expect("a name"), w.runner.new_name().expect("a name"));
        let (token, plan) = (RunSecret::new(TOKEN.into()), make_plan(&w, "claude", "tidy atlas"));
        let run = |cell: &CellName| w.runner.run_claude(&ClaudeRun { plan: &plan, token: &token, domains: &[] }, cell);
        let out = std::thread::scope(|s| {
            let ran = s.spawn(|| run(&name));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !execs(&w).iter().any(|e| e.cell == name && e.argv.iter().take(2).eq(["env", "-i"])) {
                assert!(!ran.is_finished() && std::time::Instant::now() < end, "the program began");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // Another cell's stop is not this one's.
            w.runner.stop(other.as_str(), Ended::Stopped);
            std::thread::sleep(std::time::Duration::from_millis(600));
            assert!(!ran.is_finished(), "it goes on until it is the one that is stopped");
            w.runner.stop(name.as_str(), Ended::Stopped);
            ran.join().expect("no panic")
        })
        .expect("what it had done is brought back");
        assert_eq!((out.status, out.timed_out), (None, false));
        assert!(out.changes.added.contains(&"notes.md".to_owned()) && out.removed, "{:?}", out.changes);
        let after: Vec<String> = execs(&w).iter().skip_while(|e| !(e.cell == name && e.argv.iter().take(2).eq(["env", "-i"]))).map(|e| e.argv.join(" ")).collect();
        assert!(after.iter().any(|l| l.contains("kill -KILL -1")), "its programs were killed in the cell: {after:?}");
        assert_eq!(w.runner.settle_stop(name.as_str()), Some(Ended::Stopped));
        // Asked to stop before its program began, it never does.
        let err = run(&other).expect_err("stopped");
        assert!(err.to_string().contains("stopped before its program began"), "{err}");
        assert!(!execs(&w).iter().any(|e| e.cell == other && e.argv.iter().take(2).eq(["env", "-i"])), "it never ran");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        cleanup(&w);
    }
}
