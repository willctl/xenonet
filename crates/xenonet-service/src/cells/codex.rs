//! A Codex run in a cell: the second app a prepared cell holds. Like Claude
//! Code's (`claude.rs`) it begins from the prepared cell and signs in through
//! a root-owned wrapper; what is Codex's is here: its API key's wrapper, the
//! two TOML files in `/etc/codex`, the folders Codex's own home needs, and how
//! its output ends a run.

use super::secret::RunSecret;
use super::shared::{Guest, Job, SecretFile, Setup, TmpFs};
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
    /// The code-mode host's assets: Codex runs a code-mode-only model's
    /// commands through it, from beside its own binary.
    pub host_aarch64_sha256: &'static str,
    pub host_x86_64_sha256: &'static str,
}

pub const PIN: Pin = Pin {
    version: "0.180.0",
    aarch64_sha256: "4ed8e88d543f90fb5d695303f739f3ec50a515cf1d8cf04f6c24e3d5c9b7409c",
    x86_64_sha256: "5e71d014a798f154f0bf569f7b3b580b6506ddc3981fadbe8c7947c9bb8ea008",
    host_aarch64_sha256: "e8bf862489d767f387807ddfd3b1c2c5fd51ecfba38d9fc432a35c83b92590e8",
    host_x86_64_sha256: "2de8c46ca180946201e04e0ccbdadc595c859b95a4530310ae07b9e6a9636c98",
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

    /// The digest of the code-mode host's asset for `arch`.
    pub fn host_sha256(&self, arch: &str) -> &'static str {
        if arch == "aarch64" {
            self.host_aarch64_sha256
        } else {
            self.host_x86_64_sha256
        }
    }

    /// Where the code-mode host's asset is downloaded from.
    pub fn host_url(&self, arch: &str) -> String {
        format!("https://github.com/openai/codex/releases/download/rust-v{}/codex-code-mode-host-{arch}-unknown-linux-musl.tar.gz", self.version)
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

/// What a Codex run signs in with.
enum CodexSignIn<'a> {
    /// An OpenAI API key, which the wrapper puts in Codex's own environment.
    Key(&'a RunSecret),
    /// A ChatGPT session (the text of an `auth.json`, one line), which goes in
    /// as a file on a tmpfs in Codex's own home and is read back after the run.
    Session(&'a RunSecret),
}

/// A Codex start, ready to run in a cell.
pub struct CodexRun<'a> {
    /// Planned with Codex's wrapper as the program and the prompt as stdin.
    plan: &'a CellPlan,
    sign_in: CodexSignIn<'a>,
    /// What root read back of the session after the run: Codex refreshes it,
    /// and the caller decides whether to keep the new one.
    back: std::sync::Mutex<Option<String>>,
    /// The tokens of what was read back: as secret as the ones handed in, and taken out of what is kept too.
    back_tokens: std::sync::Mutex<Vec<String>>,
}

/// The session file, in Codex's own home on the tmpfs.
const SESSION_PATH: &str = "/home/cell/xn-codex/.codex/auth.json";
/// A file only root put there, which a command must not be able to read.
const CANARY_PATH: &str = "/home/cell/xn-codex/.codex/xn-canary";
const CANARY_TEXT: &str = "xenonet-canary-not-a-secret\n";

impl<'a> CodexRun<'a> {
    /// A run that signs in with an OpenAI API key.
    pub fn key(plan: &'a CellPlan, key: &'a RunSecret) -> Self {
        Self { plan, sign_in: CodexSignIn::Key(key), back: std::sync::Mutex::new(None), back_tokens: std::sync::Mutex::new(Vec::new()) }
    }

    /// A run that signs in with a ChatGPT session.
    pub fn session(plan: &'a CellPlan, session: &'a RunSecret) -> Self {
        Self { plan, sign_in: CodexSignIn::Session(session), back: std::sync::Mutex::new(None), back_tokens: std::sync::Mutex::new(Vec::new()) }
    }

    /// The session as root read it back after the run, if it was there: once.
    pub fn session_back(&self) -> Option<String> {
        self.back.lock().ok().and_then(|mut b| b.take())
    }

    fn secret(&self) -> &RunSecret {
        match self.sign_in {
            CodexSignIn::Key(s) | CodexSignIn::Session(s) => s,
        }
    }

    fn chatgpt(&self) -> bool {
        matches!(self.sign_in, CodexSignIn::Session(_))
    }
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
        self.secret().is_one_line()
    }

    fn stdin(&self) -> Vec<u8> {
        let prompt = self.plan.stdin.as_deref().unwrap_or_default();
        match self.sign_in {
            CodexSignIn::Key(key) => key.then_prompt(prompt),
            // The first line is the word, and the session is the file.
            CodexSignIn::Session(_) => [b"chatgpt\n".as_slice(), prompt].concat(),
        }
    }

    fn redact(&self, text: &str) -> String {
        let mut text = self.secret().redact(text);
        for token in self.back_tokens.lock().map(|t| t.clone()).unwrap_or_default() {
            text = text.replace(token.as_str(), "[key]");
        }
        text
    }

    /// The commands' home and temp folder, and Codex's own home, which
    /// is not under either (see `wrapper::CODEX_HOME_DIR`).
    fn folders(&self) -> Vec<String> {
        let mut dirs = vec![CELL_HOME.to_owned(), wrapper::GUEST_TEMP.to_owned(), wrapper::CODEX_STATE_DIR.to_owned()];
        if self.chatgpt() {
            dirs.extend([xenonet_codex::sandbox::SQLITE_DIR.to_owned(), xenonet_codex::sandbox::LOG_DIR.to_owned()]);
        }
        dirs
    }

    fn tmpfs(&self) -> Vec<TmpFs> {
        if self.chatgpt() {
            vec![TmpFs { path: wrapper::CODEX_STATE_DIR, parent: wrapper::CODEX_HOME_DIR, size: "64m" }]
        } else {
            Vec::new()
        }
    }

    fn secret_files(&self) -> Vec<SecretFile> {
        match self.sign_in {
            CodexSignIn::Session(session) => vec![SecretFile::new(SESSION_PATH, session.then_prompt(b"").trim_ascii_end().to_vec())],
            CodexSignIn::Key(_) => Vec::new(),
        }
    }

    fn take_back(&self, _path: &str, body: Vec<u8>) {
        let text = String::from_utf8_lossy(&body).into_owned();
        if let Ok(mut tokens) = self.back_tokens.lock() {
            tokens.extend(xenonet_codex::signin::tokens_of(&text));
            tokens.push(text.clone());
        }
        if let Ok(mut back) = self.back.lock() {
            *back = Some(text);
        }
    }

    fn setup(&self, guest: &Guest<'_>) -> Result<Vec<Setup>, ConfineError> {
        let chatgpt = self.chatgpt();
        let plan =
            CellSettingsPlan { folder: guest.folder, home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: &[], git_is_folder: guest.git_is_folder, path: CELL_PATH, chatgpt };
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
        steps.push(Setup::checked("Codex's sandbox could not be checked", super::prepare::sandbox_probe(guest.folder, chatgpt), super::prepare::check_proc));
        if chatgpt {
            // A file only root made, in the folder the session will be in: the
            // commands, held by the same profile, must not see it or the folder.
            // Only after this passes is the session itself written.
            let canary = Setup::root_file("the canary could not be written", CANARY_PATH, CANARY_TEXT);
            steps.push(Setup { argv: ["install", "-m", "0600", "-o", "cell", "-g", "cell", "/dev/stdin", CANARY_PATH].map(String::from).to_vec(), ..canary });
            steps.push(Setup::checked("Codex's sandbox could not be checked for the canary", super::prepare::canary_probe(guest.folder), super::prepare::check_canary));
        }
        Ok(steps)
    }
}

impl CellRunner {
    /// Runs the plan in a clone of the prepared cell: the program is Codex's
    /// wrapper, the API key goes in first on standard input and then the
    /// prompt, and what comes back is the result folder, the manifest and the
    /// changes. The cell, called `cell`, is removed however this ends.
    pub fn run_codex(&self, run: &CodexRun<'_>, cell: &adytum::CellName) -> Result<CodexOutcome, ConfineError> {
        self.run_job(run, cell)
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
        /// What the canary probe prints, when not its all-clear.
        canary: Option<String>,
        /// What /proc/swaps says, when not just its header.
        swaps: Option<String>,
        /// The session file root reads back after the run, when Codex refreshed it.
        back: Option<String>,
        /// Whether a program of the cell's user can't be stopped.
        stuck: bool,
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
            if line.contains(" sandbox -P xn-cell ") && line.contains("canary-checked") {
                return ok(h.lock().expect("lock").canary.as_deref().unwrap_or("canary-checked\n"));
            }
            if line.contains("cat /proc/swaps") {
                return ok(h.lock().expect("lock").swaps.as_deref().unwrap_or("Filename Type Size Used Priority\n"));
            }
            if e.root && line.starts_with("find -P /home/cell/xn-codex/.codex/auth.json") && line.contains("-exec cat") {
                return match &h.lock().expect("lock").back {
                    Some(text) => ok(text),
                    None => failed(1, ""),
                };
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
                if how.panics {
                    // Let go of the lock first, so that a panic does not poison what the rest of the run reads.
                    drop(how);
                    panic!("this test's codex panics");
                }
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
                return if h.lock().expect("lock").stuck { ok("812\n") } else { failed(1, "") };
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
        w.runner.run_codex(&CodexRun::key(&plan, &key), &w.runner.new_name().expect("a name"))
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
        let out = w.runner.run_codex(&CodexRun::key(&plan, &key), &w.runner.new_name().expect("a name")).expect("runs");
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
        let err = w.runner.run_codex(&CodexRun::key(&for_claude, &RunSecret::new(KEY.into())), &w.runner.new_name().expect("a name")).expect_err("refused");
        assert!(matches!(err, ConfineError::ProgramRefused { ref program } if program == CELL_RUN_PROGRAM), "{err}");
        // Codex's wrapper for a Claude Code run.
        let mut for_codex = make_plan(&w, "claude");
        for_codex.program = CELL_RUN_PROGRAM_CODEX.to_owned();
        let err = w
            .runner
            .run_claude(&ClaudeRun { plan: &for_codex, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }, &w.runner.new_name().expect("a name"))
            .expect_err("refused");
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
        let err = w.runner.run_codex(&CodexRun::key(&plan, &RunSecret::new(KEY.into())), &w.runner.new_name().expect("a name")).expect_err("refused");
        assert!(err.to_string().contains("claude") && err.to_string().contains("codex"), "{err}");
        let mut plan = make_plan(&w, "codex");
        plan.program = CELL_RUN_PROGRAM.to_owned();
        assert!(w
            .runner
            .run_claude(&ClaudeRun { plan: &plan, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }, &w.runner.new_name().expect("a name"))
            .is_err());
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
        w.runner
            .run_claude(&ClaudeRun { plan: &claude_plan, token: &RunSecret::new("sk-ant-made-up-token-0123456789".into()), domains: &[] }, &w.runner.new_name().expect("a name"))
            .expect("Claude Code still runs");
        cleanup(&w);
    }

    use crate::cells::testing::session as made_up;

    /// A made-up ChatGPT session as Codex writes it, and what a refresh of it looks like.
    fn session(refresh: &str) -> String {
        made_up(refresh.trim_start_matches("made-up-refresh-"))
    }

    const STATE: &str = "/home/cell/xn-codex/.codex";

    fn go_session(w: &World, file: &str) -> (CodexRun<'static>, Result<CodexOutcome, ConfineError>) {
        let secret: &'static RunSecret = Box::leak(Box::new(RunSecret::holding(file.to_owned(), xenonet_codex::signin::tokens_of(file))));
        let plan: &'static CellPlan = Box::leak(Box::new(make_plan(w, "codex")));
        let run = CodexRun::session(plan, secret);
        let out = w.runner.run_codex(&run, &w.runner.new_name().expect("a name"));
        (run, out)
    }

    fn session_execs(w: &World) -> Vec<String> {
        execs(w).into_iter().map(|e| e.argv.join(" ")).collect()
    }

    #[test]
    fn a_chatgpt_run_mounts_a_tmpfs_before_anything_of_the_cells_user_and_the_session_goes_in_only_as_roots_install_stdin() {
        let w = world("chatgpt-in");
        prepared(&w);
        let before = execs(&w).len();
        let file = session("made-up-refresh-one-0123");
        let (_, out) = go_session(&w, &file);
        let out = out.expect("runs");
        let all: Vec<Exec> = execs(&w).into_iter().skip(before).collect();
        let at = |needle: &str| {
            all.iter().position(|e| e.argv.join(" ").contains(needle)).unwrap_or_else(|| panic!("{needle} in {:?}", all.iter().map(|e| e.argv.join(" ")).collect::<Vec<_>>()))
        };
        let (swapoff, swaps, dirs, mount, chown, mkdir) = (
            at("swapoff -a"),
            at("cat /proc/swaps"),
            at("install -d -o cell -g cell -m 0700 /home/cell/xn-codex"),
            at("mount -t tmpfs"),
            at("chown cell:cell /home/cell/xn-codex/.codex"),
            at("mkdir -p"),
        );
        assert!(swapoff < swaps && swaps < dirs && dirs < mount && mount < chown && chown < mkdir, "swap off and checked, then the folders, the tmpfs, then the cell's user");
        for i in [swapoff, swaps, dirs, mount, chown] {
            assert!(all[i].root, "as root: {}", all[i].argv.join(" "));
        }
        assert!(all[..mkdir].iter().all(|e| e.root), "nothing of the cell's user ran before the tmpfs was there");
        let m = all[mount].argv.join(" ");
        assert!(
            m.contains("size=64m") && m.contains("mode=0700") && m.contains("nosuid") && m.contains("nodev") && m.contains("noexec") && m.ends_with(&format!("tmpfs {STATE}")),
            "{m}"
        );
        let (canary, check, auth, run) =
            (at("/dev/stdin /home/cell/xn-codex/.codex/xn-canary"), at("canary-checked"), at("/dev/stdin /home/cell/xn-codex/.codex/auth.json"), at("xenonet-cell-run-codex"));
        assert!(canary < check && check < auth && auth < run, "the canary, its check, then the session, then Codex");
        assert!(all[canary].root && all[auth].root && !all[check].root && !all[run].root);
        assert!(all[check].argv.join(" ").contains("--include-managed-config"), "the profile is the requirements': the check must read them: {}", all[check].argv.join(" "));
        // The file is the stdin of root's install and nothing else carries it.
        assert_eq!(all[auth].argv.join(" "), format!("install -m 0600 -o cell -g cell /dev/stdin {STATE}/auth.json"));
        assert_eq!(String::from_utf8_lossy(&all[auth].stdin), file);
        assert_eq!(all[run].stdin, b"chatgpt\ntidy atlas".to_vec(), "the wrapper's first line is the word, never a token");
        for e in &all {
            assert!(e.env.is_empty() && !e.argv.join(" ").contains("made-up"), "{}", e.argv.join(" "));
            if !std::ptr::eq(e, &raw const all[auth]) {
                assert!(!String::from_utf8_lossy(&e.stdin).contains("made-up-refresh"), "{}", e.argv.join(" "));
            }
        }
        assert!(!format!("{out:?}").contains("made-up"));
        for call in w.driver.calls() {
            assert!(!call.to_string().contains("made-up"), "{call}");
        }
        for dir in [w.root.join("guests"), w.root.join("adytum")] {
            assert!(!tree_holds(&dir, "made-up-refresh"), "{dir:?}");
        }
        // The config is the ChatGPT mode's, in both files.
        let (c, r) = (
            String::from_utf8_lossy(&all[at("/dev/stdin /etc/codex/config.toml")].stdin).into_owned(),
            String::from_utf8_lossy(&all[at("/dev/stdin /etc/codex/requirements.toml")].stdin).into_owned(),
        );
        assert!(c.contains("forced_login_method = \"chatgpt\"") && !c.contains("sandbox_mode") && r.contains("[permissions.xn-cell]"), "{c}\n{r}");
        cleanup(&w);
    }

    #[test]
    fn the_tmpfs_is_unmounted_before_the_cell_is_removed_on_success_failure_and_panic() {
        let w = world("chatgpt-unmount");
        prepared(&w);
        let file = session("made-up-refresh-one-0123");
        for how in ["ok", "fails", "panics"] {
            {
                let mut h = w.how.lock().expect("lock");
                (h.fails, h.panics) = (how == "fails", how == "panics");
            }
            let before = w.driver.calls().len();
            let (_, out) = go_session(&w, &file);
            assert_eq!(out.is_ok(), how != "panics", "{how}");
            let lines: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
            let umount = lines.iter().position(|l| l.contains("umount /home/cell/xn-codex/.codex")).unwrap_or_else(|| panic!("{how}: no umount in {lines:?}"));
            let removed = lines.iter().position(|l| l.starts_with("remove ")).unwrap_or_else(|| panic!("{how}: no remove in {lines:?}"));
            let mounted = lines.iter().position(|l| l.contains("mount -t tmpfs")).expect("mounted");
            assert!(mounted < umount && umount < removed, "{how}: mount, unmount, remove: {lines:?}");
            assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{how}");
        }
        cleanup(&w);
    }

    #[test]
    fn what_codex_wrote_back_is_read_by_root_from_a_regular_file_of_the_cells_user_and_kept_for_the_caller_only() {
        let w = world("chatgpt-back");
        prepared(&w);
        let (one, two) = (session("made-up-refresh-one-0123"), session("made-up-refresh-two-0123"));
        w.how.lock().expect("lock").back = Some(two.clone());
        let before = execs(&w).len();
        let (run, out) = go_session(&w, &one);
        let out = out.expect("runs");
        let all: Vec<Exec> = execs(&w).into_iter().skip(before).collect();
        let read = all.iter().position(|e| e.argv.join(" ").starts_with(&format!("find -P {STATE}/auth.json"))).expect("read back");
        let (umount, stop, copy) = (
            all.iter().position(|e| e.argv.join(" ").contains("umount")).expect("umount"),
            all.iter().position(|e| e.argv.first().is_some_and(|a| a == "pgrep")).expect("stop"),
            all.iter().position(|e| e.argv.join(" ").contains("chmod u+rwX")).expect("readable"),
        );
        assert!(stop < read && read < umount && umount < copy, "after the programs are stopped, before the tmpfs goes, before the copy out");
        let line = all[read].argv.join(" ");
        assert!(
            all[read].root
                && line.contains("-maxdepth 0")
                && line.contains("-type f")
                && line.contains("-user cell")
                && line.contains("-size -65k")
                && line.ends_with("-exec cat {} +"),
            "{line}"
        );
        assert_eq!(run.session_back().as_deref(), Some(two.as_str()));
        assert!(run.session_back().is_none(), "taken once");
        assert!(!format!("{out:?}").contains("made-up") && !String::from_utf8_lossy(&out.stdout).contains("made-up"));
        // No read-back (the file is gone): none, and not an error.
        w.how.lock().expect("lock").back = None;
        let (run, out) = go_session(&w, &one);
        assert!(out.is_ok() && run.session_back().is_none());
        // One the code is not given a session by: a key run has no session to take back.
        cleanup(&w);
    }

    #[test]
    fn a_canary_the_commands_can_read_refuses_the_run_before_any_session_is_written() {
        let w = world("chatgpt-canary");
        prepared(&w);
        let file = session("made-up-refresh-one-0123");
        for printed in ["CANARY-READ\ncanary-checked\n", "CODEX-HOME-LISTED\ncanary-checked\n", "FD-OPEN /home/cell/xn-codex/.codex/auth.json\ncanary-checked\n", ""] {
            w.how.lock().expect("lock").canary = Some(printed.into());
            let before = execs(&w).len();
            let (run, out) = go_session(&w, &file);
            let why = out.expect_err(printed).to_string();
            assert!(why.contains("Codex's sandbox") && why.contains("canary") && !why.contains("made-up"), "{printed}: {why}");
            let all = session_execs(&w);
            let mine = &all[before..];
            assert!(!mine.iter().any(|l| l.contains("auth.json") && l.contains("install")), "no session was written: {mine:?}");
            assert!(!mine.iter().any(|l| l.contains("xenonet-cell-run-codex")), "Codex never ran");
            assert!(mine.iter().any(|l| l.contains("umount")), "and the tmpfs was unmounted");
            assert!(run.session_back().is_none());
        }
        cleanup(&w);
    }

    #[test]
    fn swap_is_off_and_checked_before_a_session_goes_to_ram_and_a_cell_with_swap_is_refused() {
        let w = world("chatgpt-swap");
        prepared(&w);
        let file = session("made-up-refresh-one-0123");
        w.how.lock().expect("lock").swaps = Some("Filename Type Size Used Priority\n/swapfile file 1048572 0 -2\n".into());
        let before = session_execs(&w).len();
        let (_, out) = go_session(&w, &file);
        let why = out.expect_err("refused").to_string();
        assert!(why.contains("swap") && !why.contains("made-up"), "{why}");
        let mine = &session_execs(&w)[before..];
        assert!(!mine.iter().any(|l| l.contains("mount -t tmpfs") || l.contains("auth.json")), "nothing was mounted or written: {mine:?}");
        cleanup(&w);
    }

    #[test]
    fn a_key_run_has_no_tmpfs_no_session_and_no_read_back() {
        let w = world("chatgpt-none");
        prepared(&w);
        let before = session_execs(&w).len();
        go(&w).expect("runs");
        let mine = &session_execs(&w)[before..];
        assert!(!mine.iter().any(|l| l.contains("tmpfs") || l.contains("auth.json") || l.contains("umount") || l.contains("swap")), "{mine:?}");
        cleanup(&w);
    }

    #[test]
    fn the_sessions_tokens_are_taken_out_of_what_a_run_keeps() {
        let w = world("chatgpt-redact");
        prepared(&w);
        let file = session("made-up-refresh-one-0123");
        let access = serde_json::from_str::<serde_json::Value>(&file).expect("json")["tokens"]["access_token"].as_str().expect("an access token").to_owned();
        w.how.lock().expect("lock").stdout =
            Some(format!("{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"token made-up-refresh-one-0123 and {access}\"}}}}\n"));
        let (_, out) = go_session(&w, &file);
        let said = String::from_utf8_lossy(&out.expect("runs").stdout).into_owned();
        assert!(said.contains("token [key] and [key]") && !said.contains("made-up"), "{said}");
        cleanup(&w);
    }

    #[test]
    fn what_codex_refreshed_is_read_back_on_every_end_after_the_wrapper_started_a_panic_and_a_program_that_cannot_be_stopped_included() {
        let w = world("chatgpt-every-end");
        prepared(&w);
        let (one, two) = (session("made-up-refresh-one-0123"), session("made-up-refresh-two-0123"));
        w.how.lock().expect("lock").back = Some(two.clone());
        // The run panics: the file is still read, and the tmpfs is still unmounted, before the cell is removed.
        w.how.lock().expect("lock").panics = true;
        let before = w.driver.calls().len();
        let (run, out) = go_session(&w, &one);
        assert!(matches!(out, Err(ConfineError::Host(ref m)) if m.contains("stopped unexpectedly")), "{out:?}");
        assert_eq!(run.session_back().as_deref(), Some(two.as_str()), "the refreshed session was read back after a panic");
        let lines: Vec<String> = w.driver.calls().iter().skip(before).map(ToString::to_string).collect();
        let at = |n: &str| lines.iter().position(|l| l.contains(n)).unwrap_or_else(|| panic!("{n} in {lines:?}"));
        assert!(at("find -P /home/cell/xn-codex/.codex/auth.json") < at("umount") && at("umount") < at("remove "), "{lines:?}");
        // A program of the cell's user that will not stop: the run is an error, and the file is read all the same.
        {
            let mut h = w.how.lock().expect("lock");
            h.panics = false;
            h.stuck = true;
        }
        let (run, out) = go_session(&w, &one);
        assert!(matches!(out, Err(ConfineError::Host(ref m)) if m.contains("could not all be stopped")), "{out:?}");
        assert_eq!(run.session_back().as_deref(), Some(two.as_str()), "read back though a program was still there");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        cleanup(&w);
    }

    #[test]
    fn the_tokens_of_what_was_read_back_are_taken_out_of_what_a_run_keeps_as_well_as_the_ones_it_was_handed() {
        let w = world("chatgpt-redact-back");
        prepared(&w);
        let (one, two) = (session("made-up-refresh-one-0123"), session("made-up-refresh-two-0123"));
        let new_access = serde_json::from_str::<serde_json::Value>(&two).expect("json")["tokens"]["access_token"].as_str().expect("an access token").to_owned();
        {
            let mut h = w.how.lock().expect("lock");
            h.back = Some(two.clone());
            h.stdout = Some(format!("{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"new {new_access} and made-up-refresh-two-0123\"}}}}\n"));
        }
        let (_, out) = go_session(&w, &one);
        let said = String::from_utf8_lossy(&out.expect("runs").stdout).into_owned();
        assert!(said.contains("new [key] and [key]") && !said.contains("made-up") && !said.contains("eyJ"), "{said}");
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
        assert_eq!(PIN.url("x86_64"), format!("https://github.com/openai/codex/releases/download/rust-v{}/codex-x86_64-unknown-linux-musl.tar.gz", PIN.version));
        // Its record, which npm run integrations -- outdated reads.
        let record: serde_json::Value = serde_json::from_str(include_str!("../../../../integrations/adytum/integration.json")).expect("the record");
        let codex = record["upstream"].as_array().and_then(|u| u.iter().find(|u| u["name"] == "openai/codex")).expect("Codex's release");
        assert_eq!(codex["verified"], PIN.version, "integrations/adytum says the version a cell installs");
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
