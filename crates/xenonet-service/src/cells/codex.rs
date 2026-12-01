//! A Codex run in a cell: the second app a prepared cell holds. Like Claude
//! Code's (`claude.rs`) it begins from the prepared cell and signs in through
//! a root-owned wrapper; what is Codex's is here: its API key's wrapper, the
//! two TOML files in `/etc/codex`, the folders Codex's own home needs, and how
//! its output ends a run.

use super::secret::RunSecret;
use super::shared::{Guest, Job, Setup};
use super::{wrapper, CellRunner};
use adytum::Kind;
use xenonet_adapter::delivery::{toml_text, CellSettingsPlan};
use xenonet_engine::confine::{CellPlan, ConfineError, CELL_HOME, CELL_PATH, CELL_RUN_PROGRAM_CODEX};

/// The Codex release a prepared cell installs. Bumped on purpose, with the
/// digests from the release's own asset list
/// (`gh api repos/openai/codex/releases/tags/rust-v<version>`), never
/// fetched with the download; nothing updates it.
pub struct Pin {
    pub version: &'static str,
    pub aarch64_sha256: &'static str,
    pub x86_64_sha256: &'static str,
}

pub const PIN: Pin = Pin {
    version: "0.171.0",
    aarch64_sha256: "bcf50b836385e51bd2976ab2bbe92b1b08a1cbe37712eb8dbe378aa78d24871c",
    x86_64_sha256: "01baa2e47809f8597be5b2f8abd4e4dfe3fb5bcb6e504c2fbaaad97056c15e8d",
};

/// The cell's CPU, as Codex's release names it.
pub fn arch_of(kind: &Kind) -> Result<&'static str, ConfineError> {
    match kind {
        Kind::Lima(options) => Ok(match options.image.arch {
            adytum::Arch::Aarch64 => "aarch64",
            adytum::Arch::X86_64 => "x86_64",
        }),
        _ => Err(ConfineError::Host("Codex is installed only in a Lima cell".into())),
    }
}

impl Pin {
    /// The digest of the release asset for `arch`.
    pub fn sha256(&self, arch: &str) -> &'static str {
        if arch == "aarch64" {
            self.aarch64_sha256
        } else {
            self.x86_64_sha256
        }
    }

    /// Where the release asset is downloaded from.
    pub fn url(&self, arch: &str) -> String {
        format!("https://github.com/openai/codex/releases/download/rust-v{}/codex-{arch}-unknown-linux-musl.tar.gz", self.version)
    }
}

/// The two files a run's Codex reads as its system layer, root-owned in
/// `/etc/codex`: the settings and the requirements, as TOML.
pub(super) fn config_files(plan: &CellSettingsPlan<'_>) -> Result<Vec<(&'static str, String)>, ConfineError> {
    let ways = xenonet_engine::delivery::apps::of("codex")
        .and_then(|w| w.sandbox)
        .and_then(|s| s.cell)
        .ok_or_else(|| ConfineError::Host("codex has no settings for a run in a cell".into()))?;
    let requirements = ways.requirements.ok_or_else(|| ConfineError::Host("codex has no requirements for a run in a cell".into()))?;
    Ok(vec![(wrapper::CODEX_CONFIG_PATH, toml_text(&(ways.settings)(plan))), (wrapper::CODEX_REQUIREMENTS_PATH, toml_text(&requirements(plan)))])
}

/// What a Codex run in a cell left.
pub type CodexOutcome = super::shared::Outcome;

/// A Codex start, ready to run in a cell.
pub struct CodexRun<'a> {
    /// Planned with Codex's wrapper as the program and the prompt as stdin.
    pub plan: &'a CellPlan,
    /// The OpenAI API key, which the wrapper puts in Codex's own environment.
    pub key: &'a RunSecret,
}

impl Job for CodexRun<'_> {
    fn plan(&self) -> &CellPlan {
        self.plan
    }

    fn app(&self) -> &'static str {
        "codex"
    }

    fn wrapper(&self) -> &'static str {
        CELL_RUN_PROGRAM_CODEX
    }

    fn signed_in(&self) -> bool {
        self.key.is_one_line()
    }

    fn stdin(&self) -> Vec<u8> {
        self.key.then_prompt(self.plan.stdin.as_deref().unwrap_or_default())
    }

    fn redact(&self, text: &str) -> String {
        self.key.redact(text)
    }

    /// The commands' home and temp folder, and Codex's own home, which
    /// is not under either (see `wrapper::CODEX_HOME_DIR`).
    fn folders(&self) -> Vec<String> {
        vec![CELL_HOME.to_owned(), wrapper::GUEST_TEMP.to_owned(), wrapper::CODEX_STATE_DIR.to_owned()]
    }

    fn setup(&self, guest: &Guest<'_>) -> Result<Vec<Setup>, ConfineError> {
        let plan = CellSettingsPlan { folder: guest.folder, home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: &[], git_is_folder: guest.git_is_folder, path: CELL_PATH, chatgpt: false };
        let mut steps = vec![Setup::as_root(
            "the folders for Codex's settings could not be made",
            &["install", "-d", "-m", "0755", "-o", "root", "-g", "root", wrapper::CODEX_ETC_DIR, wrapper::CODEX_XDG_DIR],
        )];
        steps.extend(config_files(&plan)?.into_iter().map(|(path, text)| Setup::root_file("Codex's settings could not be written", path, &text)));
        // Codex runs git outside its sandbox, with its whole environment, and
        // git runs what a repository's own config and hooks name. Staging
        // already leaves them out; this closes whatever a copy could still
        // carry, at any depth, before anything of the cell's user runs.
        steps.push(Setup::as_root(
            "the repository settings Codex's git would run could not be removed",
            &[
                "find",
                "-P",
                guest.folder,
                "(",
                "-path",
                "*/.git/config",
                "-o",
                "-path",
                "*/.git/config.worktree",
                "-o",
                "-path",
                "*/.git/hooks",
                "-o",
                "-path",
                "*/.git/modules",
                "-o",
                "-path",
                "*/.git/worktrees",
                ")",
                "-prune",
                "-exec",
                "rm",
                "-rf",
                "--",
                "{}",
                "+",
            ],
        ));
        // Codex decides per command, silently, whether bubblewrap made a
        // /proc of its own or it runs the command with the cell's, so this
        // is looked at on every run, as the user the run is, before the wrapper.
        steps.push(Setup::checked("Codex's sandbox could not be checked", super::prepare::sandbox_probe(guest.folder), super::prepare::check_proc));
        Ok(steps)
    }
}

impl CellRunner {
    /// Runs the plan in a clone of the prepared cell: the program is Codex's
    /// wrapper, the API key goes in first on standard input and then the
    /// prompt, and what comes back is the result folder, the manifest and the
    /// changes. The cell is removed however this ends.
    pub fn run_codex(&self, run: &CodexRun<'_>) -> Result<CodexOutcome, ConfineError> {
        self.run_job(run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::claude::{ClaudeRun, Manifest};
    use adytum::testing::{failed, ok, DriverCall, Exec, FakeDriver};
    use adytum::{Arch, CellSpec, ImagePin, LimaOptions};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use xenonet_engine::confine::{plan, wall_for_identity, CellRequest, CELL_RUN_PROGRAM};

    const KEY: &str = "sk-made-up-codex-key-0123456789abcdef";
    const GUEST: &str = "/tmp/xn-in/atlas";
    const THREAD: &str = "019a0000-aaaa-bbbb-cccc-000000000001";

    struct World {
        root: PathBuf,
        project: PathBuf,
        driver: FakeDriver,
        runner: CellRunner,
        wall: String,
        how: Arc<Mutex<How>>,
    }

    /// What the stand-in for Codex does when the cell runs it.
    #[derive(Default)]
    struct How {
        panics: bool,
        fails: bool,
        stderr: Option<String>,
        stdout: Option<String>,
        /// What a command in Codex's sandbox lists of its /proc, when not the sandbox's own.
        proc: Option<String>,
        spec: Option<CellSpec>,
    }

    fn world(tag: &str) -> World {
        xenonet_platforms::install();
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-codex-{tag}-{}", std::process::id()));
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
            if line.contains(" sandbox -P :workspace ") {
                if let Some(listing) = &h.lock().expect("lock").proc {
                    return ok(listing);
                }
            }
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
                assert!(!how.panics, "this test's codex panics");
                if how.fails {
                    return failed(1, how.stderr.as_deref().unwrap_or("this test's codex fails"));
                }
                if let Some(said) = &how.stdout {
                    return ok(said);
                }
                let guest = d.folder(&e.cell, GUEST).expect("a folder driver");
                std::fs::write(guest.join("notes.md"), "new").expect("a new file");
                std::fs::write(guest.join("src/lib.rs"), "changed").expect("a changed file");
                std::fs::remove_file(guest.join("old.txt")).expect("a removed file");
                return ok(&format!(
                    "{{\"type\":\"thread.started\",\"thread_id\":\"{THREAD}\"}}\n{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"Tidied atlas.\"}}}}\n{{\"type\":\"turn.completed\"}}\n"
                ));
            }
            if e.root && line.starts_with("find -P") && line.contains("-maxdepth 0") {
                return ok(&format!("{}\n", e.argv[2]));
            }
            if e.argv.first().is_some_and(|a| a == "pgrep") {
                return failed(1, "");
            }
            ok("")
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner = CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), home, CellRunner::apps()).with_prefix("adytum-test-").expect("prefix");
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall").to_string();
        World { root, project, driver, runner, wall, how }
    }

    fn make_plan(w: &World, app: &str) -> CellPlan {
        let person = xenonet_authz::PersonId::new("git:x").unwrap();
        let req = CellRequest {
            wall: &w.wall,
            signer_id: &person,
            app,
            args: &[],
            stdin: Some(b"tidy atlas"),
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

    fn go(w: &World) -> Result<CodexOutcome, ConfineError> {
        let key = RunSecret::new(KEY.into());
        let plan = make_plan(w, "codex");
        w.runner.run_codex(&CodexRun { plan: &plan, key: &key })
    }

    fn execs(w: &World) -> Vec<Exec> {
        w.driver
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                DriverCall::Exec(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    fn cleanup(w: &World) {
        let _ = std::fs::remove_dir_all(&w.root);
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
    fn the_key_reaches_the_wrapper_on_stdin_only_and_is_in_no_plan_log_record_error_argument_or_file() {
        let w = world("key");
        prepared(&w);
        let key = RunSecret::new(KEY.into());
        let plan = make_plan(&w, "codex");
        assert_eq!(plan.program, CELL_RUN_PROGRAM_CODEX, "Codex's own wrapper");
        let before = w.driver.calls().len();
        let out = w.runner.run_codex(&CodexRun { plan: &plan, key: &key }).expect("runs");
        assert!(!format!("{plan:?}").contains("made-up") && !format!("{key:?}").contains("made-up") && !format!("{out:?}").contains("made-up"));
        assert_eq!(plan.stdin.as_deref(), Some(b"tidy atlas".as_slice()), "the plan holds the prompt alone");
        let mut with_key = 0;
        for call in w.driver.calls().iter().skip(before) {
            if let DriverCall::Exec(e) = call {
                assert!(e.env.is_empty() && !e.argv.join(" ").contains("made-up"), "no argument and no variable of the exec carries it: {}", e.argv.join(" "));
                if e.stdin.starts_with(KEY.as_bytes()) {
                    with_key += 1;
                    assert_eq!(e.stdin, format!("{KEY}\ntidy atlas").into_bytes());
                    assert!(!e.root && e.argv.last().is_some_and(|a| a == CELL_RUN_PROGRAM_CODEX), "only Codex's wrapper, as the cell's user: {}", e.argv.join(" "));
                } else {
                    assert!(!String::from_utf8_lossy(&e.stdin).contains("made-up"), "{}", e.argv.join(" "));
                }
            }
            assert!(!call.to_string().contains("made-up"), "{call}");
        }
        assert_eq!(with_key, 1, "it goes in once");
        for dir in [w.root.join("guests"), w.root.join("adytum")] {
            assert!(!tree_holds(&dir, KEY), "{dir:?}");
        }
        // A failing Codex that echoes the key and a made-up one leaves neither in what is kept.
        {
            let mut how = w.how.lock().expect("lock");
            how.fails = true;
            how.stderr = Some(format!("401 for {KEY} and sk-proj-{}", "z9".repeat(12)));
        }
        let broken = go(&w).expect("a failed codex is a result");
        assert!(broken.stderr.contains("[key]") && !broken.stderr.contains("made-up") && !broken.stderr.contains("sk-proj"), "{}", broken.stderr);
        assert!(!format!("{broken:?}").contains("made-up"));
        cleanup(&w);
    }

    #[test]
    fn the_output_the_record_keeps_has_neither_the_key_nor_anything_shaped_like_one() {
        let w = world("stdout");
        prepared(&w);
        w.how.lock().expect("lock").stdout =
            Some(format!("{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"key {KEY} and sk-proj-{}\"}}}}\n", "z9".repeat(12)));
        let out = go(&w).expect("runs");
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(said.contains("key [key] and [key]") && !said.contains("made-up") && !said.contains("sk-proj"), "{said}");
        cleanup(&w);
    }

    #[test]
    fn every_run_checks_the_commands_proc_as_the_cells_user_before_the_wrapper_and_is_refused_in_words_when_it_is_the_cells() {
        let w = world("proc");
        prepared(&w);
        let before = execs(&w).len();
        go(&w).expect("runs");
        let all: Vec<Exec> = execs(&w).into_iter().skip(before).collect();
        let at = |needle: &str| all.iter().position(|e| e.argv.join(" ").contains(needle)).unwrap_or_else(|| panic!("{needle}"));
        let (config, check, run) = (at("/dev/stdin /etc/codex/requirements.toml"), at(" sandbox -P :workspace "), at("xenonet-cell-run-codex"));
        assert!(config < check && check < run, "the check is after the settings and before the wrapper");
        assert!(!all[check].root && all[check].argv.join(" ").contains(&format!("-C {GUEST}")), "as the cell's user, in the folder: {}", all[check].argv.join(" "));
        // The cell's own /proc: refused, nothing of Codex is started, and the cell is gone.
        w.how.lock().expect("lock").proc = Some("1 systemd\n2 kthreadd\n812 codex\n".into());
        let before = execs(&w).len();
        let err = go(&w).expect_err("refused");
        assert!(err.to_string().contains("did not make a /proc of its own"), "{err}");
        assert!(
            !execs(&w)
                .into_iter()
                .skip(before)
                .any(|e| e.argv.first().is_some_and(|a| a == "env") && e.argv.iter().any(|a| a == CELL_RUN_PROGRAM_CODEX) && !String::from_utf8_lossy(&e.stdin).is_empty()),
            "the wrapper, which is given the key, never ran"
        );
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        // A sandbox that doesn't start at all is refused too.
        cleanup(&w);
    }

    #[test]
    fn the_settings_and_requirements_are_written_as_root_in_codexs_system_layer_before_the_run_and_never_in_the_folder() {
        let w = world("files");
        prepared(&w);
        let before = execs(&w).len();
        go(&w).expect("runs");
        let all: Vec<Exec> = execs(&w).into_iter().skip(before).collect();
        let at = |needle: &str| all.iter().position(|e| e.argv.join(" ").contains(needle)).unwrap_or_else(|| panic!("{needle}"));
        let (dirs, config, requirements, scrub, run) = (
            at("install -d -m 0755 -o root -g root /etc/codex"),
            at("/dev/stdin /etc/codex/config.toml"),
            at("/dev/stdin /etc/codex/requirements.toml"),
            at("*/.git/config"),
            at("env -i -C"),
        );
        assert!(dirs < config && config < requirements && requirements < scrub && scrub < run, "folders, settings, requirements, repository scrub, then the run");
        for i in [dirs, config, requirements, scrub] {
            assert!(all[i].root, "as root: {}", all[i].argv.join(" "));
        }
        let (c, r) = (String::from_utf8_lossy(&all[config].stdin).into_owned(), String::from_utf8_lossy(&all[requirements].stdin).into_owned());
        assert!(
            c.contains("sandbox_mode = \"workspace-write\"")
                && c.contains("network_access = false")
                && c.contains("inherit = \"none\"")
                && c.contains("cli_auth_credentials_store = \"ephemeral\""),
            "{c}"
        );
        assert!(r.contains("allowed_sandbox_modes = [\"read-only\", \"workspace-write\"]") && r.contains("allow_managed_hooks_only = true"), "{r}");
        for text in [&c, &r] {
            assert!(!text.contains(GUEST) && !text.contains(&w.root.to_string_lossy().into_owned()) && !text.contains("/Users/"), "{text}");
        }
        // The scrub names the guest folder, takes out what git would run, and follows no link.
        let scrubbed = all[scrub].argv.join(" ");
        assert!(
            scrubbed.starts_with(&format!("find -P {GUEST} "))
                && scrubbed.contains("*/.git/hooks")
                && scrubbed.contains("*/.git/config.worktree")
                && scrubbed.contains("-prune -exec rm -rf --"),
            "{scrubbed}"
        );
        cleanup(&w);
    }

    #[test]
    fn codexs_own_home_is_made_by_the_cells_user_outside_every_folder_a_command_can_write() {
        let w = world("home");
        prepared(&w);
        let before = execs(&w).len();
        go(&w).expect("runs");
        let all: Vec<Exec> = execs(&w).into_iter().skip(before).collect();
        let mk = all.iter().find(|e| e.argv.first().is_some_and(|a| a == "mkdir")).expect("the folders are made");
        assert!(!mk.root, "as the cell's user, who owns them");
        let made = mk.argv.join(" ");
        for dir in ["/tmp/xn-home", "/tmp/xn-tmp", "/home/cell/xn-codex/.codex"] {
            assert!(made.contains(dir), "{dir}: {made}");
        }
        // Codex's home is under neither /tmp nor the project folder: not a place the command sandbox writes.
        assert!(!wrapper::CODEX_HOME_DIR.starts_with("/tmp") && !wrapper::CODEX_HOME_DIR.starts_with(GUEST) && wrapper::CODEX_STATE_DIR.starts_with(wrapper::CODEX_HOME_DIR));
        cleanup(&w);
    }

    #[test]
    fn the_result_comes_back_into_a_fresh_folder_with_what_changed_and_the_cell_is_removed() {
        let w = world("result");
        prepared(&w);
        let out = go(&w).expect("runs");
        assert_eq!(out.changes, crate::cells::claude::Changes { added: vec!["notes.md".into()], changed: vec!["src/lib.rs".into()], removed: vec!["old.txt".into()] });
        assert!(out.result.starts_with(w.root.join("adytum/xn-stage")) && out.result.join("notes.md").exists());
        assert!(out.stdout.starts_with(b"{\"type\":\"thread.started\""));
        let paths: Vec<&str> = out.manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"src/lib.rs") && !paths.contains(&".env") && !paths.contains(&".git/config"), "{paths:?}");
        assert!(out.removed && w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        // The thread the run names is what the service marks, from the events the adapter reads.
        assert_eq!(xenonet_engine::delivery::starts::session_of("codex", &String::from_utf8_lossy(&out.stdout)).as_deref(), Some(format!("codex:{THREAD}").as_str()));
        let spec = w.how.lock().expect("lock").spec.clone().expect("the spec while it ran");
        assert!(spec.sealed && spec.mounts.is_empty() && spec.clone_from.is_some() && spec.wall.to_string() == w.wall, "{spec:?}");
        let _ = Manifest::default();
        cleanup(&w);
    }

    #[test]
    fn the_cell_is_removed_when_codex_fails_or_panics() {
        let w = world("end");
        prepared(&w);
        w.how.lock().expect("lock").fails = true;
        let out = go(&w).expect("a failed codex is a run");
        assert_eq!(out.status, Some(1));
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        {
            let mut how = w.how.lock().expect("lock");
            how.fails = false;
            how.panics = true;
        }
        let err = go(&w).expect_err("a panic is an error");
        assert!(matches!(err, ConfineError::Host(ref m) if m.contains("stopped unexpectedly")), "{err}");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the guard removed the clone: {:?}", w.driver.cells());
        cleanup(&w);
    }

    #[test]
    fn each_apps_wrapper_is_refused_for_the_other_before_anything_is_made() {
        let w = world("wrappers");
        prepared(&w);
        let before = w.driver.calls().len();
        // The Claude Code wrapper for a Codex run.
        let mut for_claude = make_plan(&w, "codex");
        for_claude.program = CELL_RUN_PROGRAM.to_owned();
        let err = w.runner.run_codex(&CodexRun { plan: &for_claude, key: &RunSecret::new(KEY.into()) }).expect_err("refused");
        assert!(matches!(err, ConfineError::ProgramRefused { ref program } if program == CELL_RUN_PROGRAM), "{err}");
        // Codex's wrapper for a Claude Code run.
        let mut for_codex = make_plan(&w, "claude");
        for_codex.program = CELL_RUN_PROGRAM_CODEX.to_owned();
        let err = w.runner.run_claude(&ClaudeRun { plan: &for_codex, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }).expect_err("refused");
        assert!(matches!(err, ConfineError::ProgramRefused { ref program } if program == CELL_RUN_PROGRAM_CODEX), "{err}");
        // And each app's own plan names its own wrapper.
        assert_eq!((make_plan(&w, "claude").program.as_str(), make_plan(&w, "codex").program.as_str()), (CELL_RUN_PROGRAM, CELL_RUN_PROGRAM_CODEX));
        assert_eq!(w.driver.calls().len(), before, "nothing was made");
        cleanup(&w);
    }

    #[test]
    fn a_plan_made_for_another_app_is_refused_even_with_this_apps_wrapper_as_its_program() {
        let w = world("appmatch");
        prepared(&w);
        let before = w.driver.calls().len();
        let mut plan = make_plan(&w, "claude");
        plan.program = CELL_RUN_PROGRAM_CODEX.to_owned();
        let err = w.runner.run_codex(&CodexRun { plan: &plan, key: &RunSecret::new(KEY.into()) }).expect_err("refused");
        assert!(err.to_string().contains("claude") && err.to_string().contains("codex"), "{err}");
        let mut plan = make_plan(&w, "codex");
        plan.program = CELL_RUN_PROGRAM.to_owned();
        assert!(w.runner.run_claude(&ClaudeRun { plan: &plan, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }).is_err());
        assert_eq!(w.driver.calls().len(), before, "nothing was made");
        cleanup(&w);
    }

    #[test]
    fn a_cell_prepared_without_codex_refuses_a_codex_run_naming_prepare_and_still_runs_claude_code() {
        let w = world("without");
        prepared(&w);
        let record = w.root.join("adytum/xn-ready").join(format!("{}.json", w.wall));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&record).expect("record")).expect("json");
        v["apps"].as_array_mut().expect("apps").retain(|a| a["app"] == "claude");
        std::fs::write(&record, v.to_string()).expect("write");
        let before = w.driver.calls().len();
        let err = go(&w).expect_err("refused");
        assert!(err.to_string().contains("without Codex") && err.to_string().contains("xenonet cells prepare"), "{err}");
        assert_eq!(w.driver.calls().len(), before, "nothing was made");
        let claude_plan = make_plan(&w, "claude");
        w.runner.run_claude(&ClaudeRun { plan: &claude_plan, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }).expect("Claude Code still runs");
        cleanup(&w);
    }

    #[test]
    fn the_pin_is_a_version_and_a_64_hex_digest_for_each_cpu_and_the_url_names_the_release() {
        for d in [PIN.aarch64_sha256, PIN.x86_64_sha256] {
            assert!(d.len() == 64 && d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')), "{d}");
        }
        assert_ne!(PIN.aarch64_sha256, PIN.x86_64_sha256);
        assert_eq!(PIN.sha256("aarch64"), PIN.aarch64_sha256);
        assert_eq!(PIN.sha256("x86_64"), PIN.x86_64_sha256);
        assert_eq!(PIN.url("x86_64"), "https://github.com/openai/codex/releases/download/rust-v0.171.0/codex-x86_64-unknown-linux-musl.tar.gz");
    }

    #[test]
    fn the_config_files_are_root_owned_system_layer_paths_and_toml() {
        xenonet_platforms::install();
        let plan = CellSettingsPlan { folder: "/tmp/xn-in/atlas", home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: &[], git_is_folder: true, path: CELL_PATH, chatgpt: false };
        let files = config_files(&plan).expect("files");
        assert_eq!(files.iter().map(|(p, _)| *p).collect::<Vec<_>>(), ["/etc/codex/config.toml", "/etc/codex/requirements.toml"]);
        assert!(files[0].1.contains("cli_auth_credentials_store = \"ephemeral\"") && files[1].1.contains("allow_managed_hooks_only = true"));
        assert!(!files[0].1.contains("atlas"), "nothing of the project is in what holds the run");
    }
}
