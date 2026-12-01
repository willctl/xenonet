//! Codex's ChatGPT sign-in, in a throwaway cell: a clone of the prepared cell
//! whose Codex state folder is a tmpfs, so the session Codex writes is in RAM
//! only and never reaches a disk. It starts with an empty tmpfs: the session
//! that was kept is never handed to it (Codex's login revokes what it finds
//! before it asks for a code, so a sign-in that did not finish would leave
//! the old one revoked and kept); the caller revokes it after the new one is
//! kept (`revoke.rs`).
//! The login is `codex login --device-auth` through a root-owned wrapper with
//! fixed arguments; nothing of the person's own Codex (`~/.codex`) is read or
//! touched, and the answers carry the link, the code and the outcome, never a
//! token.

use super::secret::RunSecret;
use super::shared::{as_root, plain, stop_programs, TmpFs, CELL_USER};
use super::{host, on_own_thread, wrapper, CellRunner, Guard};
use adytum::exec::Output;
use adytum::{CellName, CellSpec, Cells, Driver, ExecOpts, Resources, Wall};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use xenonet_adapter::delivery::CellSettingsPlan;
use xenonet_codex::signin::{self, DevicePrompt, Session};
use xenonet_engine::confine::{ConfineError, CELL_HOME, CELL_PATH};

/// How long a device login may take: Codex's own 15 minutes, and a minute for the cell.
const DEADLINE: Duration = Duration::from_mins(16);

/// A sign-in that ended.
pub struct LoggedIn {
    /// The session as one line of JSON, for the credential store.
    pub line: String,
    pub session: Session,
}

impl std::fmt::Debug for LoggedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggedIn").field("line", &"hidden").field("session", &self.session).finish()
    }
}

/// Why a sign-in did not end in a session.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginError {
    /// ChatGPT's "device code login" security setting is off for the account.
    NotEnabled,
    /// In words, with no token in them.
    Failed(String),
}

impl From<ConfineError> for LoginError {
    fn from(e: ConfineError) -> Self {
        LoginError::Failed(e.to_string())
    }
}

/// A clone of the prepared cell, started, with the tmpfs mounted and the
/// ChatGPT-mode settings written: Codex's state folder is in RAM.
struct LoginCell {
    cells: Cells,
    name: CellName,
    driver: Arc<dyn Driver>,
    guard: Guard,
    mounted: Arc<AtomicBool>,
}

impl LoginCell {
    /// Unmounts and removes the cell, however the work in it ended.
    async fn close(mut self) -> Result<(), ConfineError> {
        self.guard.remove(&self.cells).await.map_err(|why| ConfineError::NotRemoved { cell: self.name.to_string(), why, result: "a sign-in".into() })
    }

    async fn root(&self, argv: &[&str]) -> Result<Output, ConfineError> {
        as_root(&*self.driver, &self.name, argv).await
    }

    /// The session Codex left, from a plain file of the cell's user, or none.
    async fn read_session(&self) -> Result<Option<String>, ConfineError> {
        stop_programs(&*self.driver, &self.name).await?;
        let read = self.root(&["find", "-P", SESSION_PATH, "-maxdepth", "0", "-type", "f", "-user", CELL_USER, "-size", "-65k", "-exec", "cat", "{}", "+"]).await?;
        Ok((read.success() && !read.stdout.is_empty()).then(|| String::from_utf8_lossy(&read.stdout).into_owned()))
    }
}

const SESSION_PATH: &str = "/home/cell/xn-codex/.codex/auth.json";

impl CellRunner {
    async fn open_login_cell(&self, wall: &Wall) -> Result<LoginCell, ConfineError> {
        let (prepared, lock) = self.prepared_for_run(wall, "codex")?;
        let from: CellName = prepared.cell.parse().map_err(host)?;
        let name = self.new_name()?;
        let cells = self.cells()?;
        cells.reconcile().await.map_err(host)?;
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
            clone_from: Some(from),
        };
        cells.create(&spec).await.map_err(host)?;
        drop(lock);
        let mounted = Arc::new(AtomicBool::new(false));
        let guard = Guard {
            drivers: self.drivers.clone(),
            home: self.home.clone(),
            name: name.clone(),
            armed: true,
            mounted: Some((mounted.clone(), vec![wrapper::CODEX_STATE_DIR.to_owned()])),
        };
        let mut cell = LoginCell { driver: cells.driver_of(&name).map_err(host)?, cells, name, guard, mounted };
        if let Err(e) = self.ready_login_cell(&mut cell).await {
            let _ = cell.close().await;
            return Err(e);
        }
        Ok(cell)
    }

    async fn ready_login_cell(&self, cell: &mut LoginCell) -> Result<(), ConfineError> {
        cell.cells.start(&cell.name).await.map_err(host)?;
        // Before a program of the cell's user has run.
        let tmpfs = [TmpFs { path: wrapper::CODEX_STATE_DIR, parent: wrapper::CODEX_HOME_DIR, size: "64m" }];
        self.mount_tmpfs(&*cell.driver, &cell.name, &tmpfs, &cell.mounted).await?;
        // The ChatGPT mode's settings, so a login is held to the same
        // requirements a run is (the file store, ChatGPT only).
        let plan = CellSettingsPlan { folder: "/tmp/xn-in", home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: &[], git_is_folder: false, path: CELL_PATH, chatgpt: true };
        let dirs = cell.root(&["install", "-d", "-m", "0755", "-o", "root", "-g", "root", wrapper::CODEX_ETC_DIR, wrapper::CODEX_XDG_DIR]).await?;
        if !dirs.success() {
            return Err(ConfineError::Host(format!("the folders for Codex's settings could not be made: {}", plain(dirs.stderr_lossy().trim()))));
        }
        for (path, text) in super::codex::config_files(&plan)? {
            let (argv, opts) = super::shared::root_file(path, &text);
            let out = cell.driver.exec(&cell.name, &argv, opts).await.map_err(host)?;
            if !out.success() {
                return Err(ConfineError::Host(format!("Codex's settings could not be written: {}", plain(out.stderr_lossy().trim()))));
            }
        }
        let made = cell
            .driver
            .exec(
                &cell.name,
                &["mkdir", "-p", "--", CELL_HOME, wrapper::GUEST_TEMP, xenonet_codex::sandbox::SQLITE_DIR, xenonet_codex::sandbox::LOG_DIR].map(String::from),
                ExecOpts { deadline: Some(Duration::from_mins(1)), ..ExecOpts::default() },
            )
            .await
            .map_err(host)?;
        if !made.success() {
            return Err(ConfineError::Host(format!("Codex's folders could not be made: {}", plain(made.stderr_lossy().trim()))));
        }
        Ok(())
    }

    /// Signs in to ChatGPT with a device code in a throwaway cell. `on_prompt`
    /// gets the link and the one-time code when Codex prints them, and the
    /// call waits until the code is entered, fails or runs out (15 minutes).
    pub fn chatgpt_login(&self, wall: &Wall, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        // The thread's own error is the sign-in's own: a panic is a failed sign-in.
        on_own_thread(|| async { Ok(self.login_async(wall, on_prompt).await) }).unwrap_or_else(|e| Err(e.into()))
    }

    async fn login_async(&self, wall: &Wall, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        let cell = self.open_login_cell(wall).await?;
        let ran = self.login_in(&cell, on_prompt).await;
        let removed = cell.close().await;
        match (ran, removed) {
            (Ok(done), Ok(())) => Ok(done),
            (Ok(_), Err(e)) => Err(e.into()),
            (Err(e), _) => Err(e),
        }
    }

    async fn login_in(&self, cell: &LoginCell, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        // Under `env -i` from here, so nothing the guest's login left in the environment (or a marker that
        // says the wrapper has cleaned it already) is the wrapper's to trust.
        let argv = ["env", "-i", wrapper::CODEX_LOGIN_PATH].map(String::from).to_vec();
        let mut duplex = cell
            .driver
            .stream(&cell.name, &argv, ExecOpts { deadline: Some(DEADLINE), ..ExecOpts::default() })
            .await
            .map_err(host)
            .map_err(|e| LoginError::Failed(e.to_string()))?;
        let mut errors = duplex.take_stderr();
        let (mut printed, mut said, mut announced) = (String::new(), String::new(), false);
        let mut buf = [0u8; 4096];
        let mut open = true;
        // Codex prints the prompt on standard output and its errors on standard
        // error; read both until it ends.
        while open {
            tokio::select! {
                n = duplex.read(&mut buf) => match n {
                    Ok(0) | Err(_) => open = false,
                    Ok(n) => {
                        printed.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if !announced {
                            match signin::device_prompt(&printed) {
                                Ok(Some(prompt)) => {
                                    announced = true;
                                    on_prompt(prompt);
                                }
                                Ok(None) => {}
                                Err(why) => {
                                    duplex.kill();
                                    let _ = duplex.finish().await;
                                    return Err(LoginError::Failed(why));
                                }
                            }
                        }
                    }
                },
                chunk = async { match errors.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => match chunk {
                    Some(c) => said.push_str(&String::from_utf8_lossy(&c)),
                    None => errors = None,
                },
            }
        }
        let out = duplex.finish().await.map_err(host).map_err(|e| LoginError::Failed(e.to_string()))?;
        said.push_str(&out.stderr_lossy());
        said.push_str(&printed);
        if signin::device_not_enabled(&said) {
            return Err(LoginError::NotEnabled);
        }
        if !out.success() {
            return Err(LoginError::Failed(format!(
                "Codex's login ended with {}: {}",
                out.status.map_or("no exit status".to_owned(), |s| format!("exit {s}")),
                plain(&redact_said(&said))
            )));
        }
        let file = cell.read_session().await?.ok_or_else(|| LoginError::Failed("Codex's login ended, but left no sign-in".into()))?;
        let (line, session) = signin::check_session(&file).map_err(|why| LoginError::Failed(format!("Codex's login left something that is not a ChatGPT sign-in: {why}")))?;
        Ok(LoggedIn { line, session })
    }
}

/// What Codex said, with anything shaped like a key or token out of it.
fn redact_said(text: &str) -> String {
    let tail: String = text.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
    RunSecret::new(String::new()).redact(&tail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adytum::testing::{duplex_ending, failed, ok, DriverCall, Exec, FakeDriver};
    use adytum::{Arch, ImagePin, Kind, LimaOptions};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use tokio::io::AsyncWriteExt;
    use xenonet_engine::confine::wall_for_identity;

    const PROMPT: &str = include_str!("../../../../adapters/codex/tests/golden/device-prompt-0.171.0.txt");

    /// What the fake cell does when Codex's login runs.
    #[derive(Default, Clone)]
    struct How {
        /// What Codex prints on stdout, and its exit status and stderr.
        printed: String,
        status: i32,
        stderr: String,
        /// What root reads of the session afterwards.
        left: Option<String>,
        /// Whether Codex keeps waiting for the code after it prints it: the login does not end until `parked` is cleared.
        wait: bool,
    }

    struct World {
        root: PathBuf,
        driver: FakeDriver,
        runner: Arc<CellRunner>,
        wall: Wall,
        how: Arc<Mutex<How>>,
        parked: Arc<Mutex<Vec<tokio::io::DuplexStream>>>,
    }

    use crate::cells::testing::{session, session_for};

    fn world(tag: &str) -> World {
        xenonet_platforms::install();
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-login-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("home");
        let driver = FakeDriver::new();
        let how = Arc::new(Mutex::new(How { status: 0, ..How::default() }));
        let h = how.clone();
        driver.on_exec(move |e: &Exec| {
            let line = e.argv.join(" ");
            if line.contains("ptrace_scope") {
                return ok("1\n");
            }
            if e.root && line.starts_with("find -P /home/cell/xn-codex/.codex/auth.json") {
                return match &h.lock().expect("lock").left {
                    Some(t) => ok(t),
                    None => failed(1, ""),
                };
            }
            if e.argv.first().is_some_and(|a| a == "pgrep") {
                return failed(1, "");
            }
            if line.contains("cat /proc/swaps") {
                return ok("Filename Type Size Used Priority\n");
            }
            if let Some(said) = crate::cells::prepare::fake_codex_answer(&line) {
                return said;
            }
            if line.contains("--version") {
                return ok("2.1.999 (Claude Code)\n");
            }
            ok("")
        });
        let h = how.clone();
        let parked: Arc<Mutex<Vec<tokio::io::DuplexStream>>> = Arc::new(Mutex::new(Vec::new()));
        let park = parked.clone();
        driver.on_stream(move |_argv| {
            let how = h.lock().expect("lock").clone();
            let park = park.clone();
            let (ours, mut theirs) = duplex_ending(Output { status: Some(how.status), stderr: how.stderr.clone().into_bytes(), ..Output::default() });
            tokio::spawn(async move {
                let _ = theirs.write_all(how.printed.as_bytes()).await;
                if how.wait {
                    // The far end stays open, so the login does not end, until the test lets go.
                    park.lock().expect("lock").push(theirs);
                }
            });
            Ok(ours)
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner = Arc::new(
            CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.clone(), CellRunner::apps()).with_prefix("adytum-test-").expect("prefix"),
        );
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall");
        runner.prepare(&wall).expect("prepared");
        World { root, driver, runner, wall, how, parked }
    }

    fn calls(w: &World) -> Vec<String> {
        w.driver.calls().iter().map(ToString::to_string).collect()
    }

    fn login(w: &World) -> (Result<LoggedIn, LoginError>, Vec<DevicePrompt>) {
        let mut seen = Vec::new();
        let out = w.runner.chatgpt_login(&w.wall, &mut |p| seen.push(p));
        (out, seen)
    }

    #[test]
    fn a_device_login_gives_the_link_and_code_then_the_session_and_leaves_no_cell() {
        let w = world("ok");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(serde_json::to_string_pretty(&serde_json::from_str::<serde_json::Value>(&session("one")).expect("json")).expect("pretty"));
        }
        let before = calls(&w).len();
        let (out, seen) = login(&w);
        let done = out.expect("signed in");
        assert_eq!(seen, [DevicePrompt { link: "https://auth.openai.com/codex/device".into(), code: "ABCD-12345".into() }], "the prompt, once");
        assert!(!done.line.contains('\n') && done.line.contains("made-up-refresh-one"));
        assert_eq!((done.session.account_id.as_str(), done.session.plan.as_deref()), ("acct-made-up-1", Some("plus")));
        assert!(!format!("{done:?}").contains("made-up-refresh") && !format!("{done:?}").contains("made-up-access"), "Debug holds no token: {done:?}");
        let lines: Vec<String> = calls(&w).into_iter().skip(before).collect();
        let at = |needle: &str| lines.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle} in {lines:?}"));
        let (mount, stream, umount, remove) = (at("mount -t tmpfs"), at("stream "), at("umount /home/cell/xn-codex/.codex"), at("remove "));
        assert!(mount < stream && stream < umount && umount < remove, "tmpfs, login, unmount, remove: {lines:?}");
        assert!(
            lines[stream].ends_with("env -i /usr/local/libexec/xenonet-cell-login-codex"),
            "only the login wrapper, fixed, under env -i whatever the guest left: {}",
            lines[stream]
        );
        assert!(!lines[stream].contains("(root)"), "as the cell's user");
        assert!(!lines.iter().any(|l| l.contains("CODEX_HOME=") && !l.contains("/home/cell/xn-codex/.codex")), "never a Codex home but the tmpfs");
        assert!(lines.iter().take(mount).all(|l| !l.starts_with("exec") || l.contains("(root)")), "nothing of the cell's user before the tmpfs: {lines:?}");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "{:?}", w.driver.cells());
        for l in &lines {
            assert!(!l.contains("made-up"), "{l}");
        }
        // The ChatGPT mode's settings were written, so the login is held to the same requirements.
        let wrote: Vec<Exec> = w.driver.calls().into_iter().skip(before).filter_map(|c| if let DriverCall::Exec(e) = c { Some(e) } else { None }).collect();
        let req = wrote.iter().find(|e| e.argv.join(" ").contains("/dev/stdin /etc/codex/requirements.toml")).expect("requirements");
        assert!(String::from_utf8_lossy(&req.stdin).contains("allowed_login_methods = [\"chatgpt\"]"));
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_404_for_the_code_is_the_security_setting_and_a_foreign_link_is_refused_and_nothing_is_kept() {
        let w = world("refused");
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 1;
            h.stderr = "Error logging in with device code: device code login is not enabled for this Codex server. Use the browser login or verify the server URL.\n".into();
        }
        let (out, seen) = login(&w);
        assert_eq!(out.expect_err("refused"), LoginError::NotEnabled);
        assert_eq!(seen, Vec::<DevicePrompt>::new());
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 0;
            h.stderr.clear();
            h.printed = PROMPT.replace("{code}", "ABCD-12345").replace("https://auth.openai.com/codex/device", "https://auth.openai.com.evil.example/codex/device");
            h.left = Some(session("one"));
        }
        let (out, seen) = login(&w);
        assert!(matches!(out, Err(LoginError::Failed(ref why)) if why.contains("not shown")), "{out:?}");
        assert!(seen.is_empty(), "a link that is not OpenAI's is never shown");
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the cell is gone either way");
        assert!(calls(&w).iter().filter(|l| l.contains("umount")).count() >= 2);
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_login_that_leaves_something_else_or_nothing_is_a_failure_with_no_token_in_its_words() {
        let w = world("bad");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(serde_json::json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "sk-made-up-codex-key-0123456789" }).to_string());
        }
        let why = match login(&w).0 {
            Err(LoginError::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        assert!(why.contains("not a ChatGPT sign-in") && !why.contains("sk-made-up"), "{why}");
        w.how.lock().expect("lock").left = None;
        assert!(matches!(login(&w).0, Err(LoginError::Failed(ref why)) if why.contains("left no sign-in")));
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 2;
            h.stderr = "boom with sk-0123456789abcdef0123456789 in it".into();
        }
        let why = match login(&w).0 {
            Err(LoginError::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        assert!(why.contains("exit 2") && why.contains("[key]") && !why.contains("sk-0123"), "{why}");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    // ---------- what the service does with them ----------

    use crate::compose::runtime::chatgpt::{self, Kept, KeptSession, Revoke, SessionLock};
    use crate::compose::runtime::wakes::Secrets;
    use xenonet_actors::secret_store::MemorySecrets;

    const TARGET: &str = "XenoNet/Codex runs";

    fn memory() -> Arc<Secrets> {
        Arc::new(Secrets::Memory(Mutex::new(MemorySecrets::default())))
    }

    /// A revoke that is told which sessions it was asked for, and answers as it is told.
    fn revoker(answer: Result<(), &'static str>) -> (Revoke, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        (
            Arc::new(move |json: &str| {
                seen.lock().expect("lock").push(json.to_owned());
                answer.map_err(str::to_owned)
            }),
            asked,
        )
    }

    fn lock_in(root: &std::path::Path) -> SessionLock {
        SessionLock::take_at(&root.join("locks/session.lock")).expect("lock")
    }

    #[test]
    fn a_device_sign_in_answers_with_the_link_and_code_then_keeps_the_session_in_place_of_a_key() {
        let w = world("flow");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("one"));
        }
        let secrets = memory();
        secrets.set(TARGET, "sk-made-up-codex-key-0123456789", "a key").expect("key");
        let (revoke, asked) = revoker(Ok(()));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        let prompt = flow.prompt(Duration::from_secs(30)).expect("the prompt");
        assert_eq!((prompt["link"].as_str(), prompt["code"].as_str(), prompt["minutes"].as_u64()), (Some("https://auth.openai.com/codex/device"), Some("ABCD-12345"), Some(15)));
        assert!(!prompt.to_string().contains("made-up-refresh"), "the answer carries no token");
        let out = flow.outcome(Duration::from_secs(30), "the store").expect("the outcome");
        assert_eq!((out["signedIn"].clone(), out["kind"].clone(), out["plan"].clone()), (serde_json::json!(true), serde_json::json!("chatgpt"), serde_json::json!("plus")));
        assert!(!out.to_string().contains("made-up"), "{out}");
        match chatgpt::read(&secrets, TARGET).expect("read") {
            Some(Kept::Session(k)) => assert!(k.json.contains("made-up-refresh-one")),
            other => panic!("the session replaced the key: {other:?}"),
        }
        assert!(asked.lock().expect("lock").is_empty(), "a key is nothing to revoke");
        assert!(!flow.running());
        assert!(SessionLock::take_at(&w.root.join("locks/session.lock")).is_some(), "the lock is released when it ends");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_sign_in_that_does_not_finish_leaves_the_old_session_kept_and_unrevoked_and_a_finished_one_revokes_it_after_it_is_kept() {
        let w = world("flow-old");
        let secrets = memory();
        let old = chatgpt::read(&secrets, TARGET).expect("read");
        assert!(old.is_none());
        chatgpt::write_session(&secrets, TARGET, &session("old"), "x").expect("kept");
        // It ends in a failure: the old session is kept, still, and nothing was revoked.
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 1;
            h.stderr = "Error logging in with device code: device code request failed with status 500\n".into();
        }
        let (revoke, asked) = revoker(Ok(()));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        assert!(flow.outcome(Duration::from_secs(30), "x").is_err());
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(k)) if k.json.contains("made-up-refresh-old")));
        assert!(asked.lock().expect("lock").is_empty());
        // The login's cell was never given the old session: not as a file, not on any stdin.
        for call in w.driver.calls() {
            if let DriverCall::Exec(e) = call {
                assert!(
                    !String::from_utf8_lossy(&e.stdin).contains("made-up-refresh-old") && !e.argv.join(" ").contains("/dev/stdin /home/cell/xn-codex/.codex/auth.json"),
                    "{}",
                    e.argv.join(" ")
                );
            }
        }
        // It finishes: the new one is kept, and only then is the old one revoked.
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 0;
            h.stderr.clear();
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("new"));
        }
        let seen_kept = Arc::new(Mutex::new(Vec::<bool>::new()));
        let (inner, asked) = revoker(Ok(()));
        let (s2, seen) = (secrets.clone(), seen_kept.clone());
        let revoke: Revoke = Arc::new(move |json: &str| {
            seen.lock().expect("lock").push(matches!(chatgpt::read(&s2, TARGET), Ok(Some(Kept::Session(k))) if k.json.contains("made-up-refresh-new")));
            inner(json)
        });
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        let out = flow.outcome(Duration::from_secs(30), "x").expect("signed in");
        assert!(out.get("words").is_none(), "{out}");
        assert_eq!(*seen_kept.lock().expect("lock"), [true], "the new session was already kept when the old one was revoked");
        let asked = asked.lock().expect("lock").clone();
        assert!(asked.len() == 1 && asked[0].contains("made-up-refresh-old"), "{asked:?}");
        // A revoke OpenAI refuses is said, and the sign-in still stands.
        chatgpt::write_session(&secrets, TARGET, &session("older"), "x").expect("kept");
        let (revoke, _) = revoker(Err("OpenAI answered 400 Bad Request to the revoke"));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        let out = flow.outcome(Duration::from_secs(30), "x").expect("signed in");
        assert!(out["words"].as_array().is_some_and(|w| w.iter().any(|t| t.as_str().is_some_and(|t| t.contains("chatgpt.com")))), "{out}");
        assert!(!out.to_string().contains("made-up"));
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_sign_in_that_is_waiting_for_its_code_holds_the_lock_so_no_run_or_second_sign_in_can_take_it() {
        let w = world("flow-lock");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("one"));
            h.wait = true;
        }
        let secrets = memory();
        let (revoke, _) = revoker(Ok(()));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        flow.prompt(Duration::from_secs(30)).expect("the prompt");
        assert!(flow.running());
        let path = w.root.join("locks/session.lock");
        assert!(SessionLock::take_at(&path).is_none(), "a run, a sign-out or a second sign-in is refused while the code is awaited");
        // It ends when the code is entered, and the lock is free.
        w.parked.lock().expect("lock").clear();
        flow.outcome(Duration::from_secs(30), "x").expect("signed in");
        assert!(SessionLock::take_at(&path).is_some());
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_device_sign_in_that_is_refused_says_the_setting_in_words_and_keeps_nothing() {
        let w = world("flow-404");
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 1;
            h.stderr = "Error logging in with device code: device code login is not enabled for this Codex server.\n".into();
        }
        let secrets = memory();
        let (revoke, _) = revoker(Ok(()));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        let why = flow.prompt(Duration::from_secs(30)).expect_err("no prompt");
        assert!(why.contains("device code login") && why.contains("security settings") && why.contains("chatgpt.com"), "{why}");
        assert_eq!(flow.outcome(Duration::from_secs(5), "x").expect_err("ended"), why);
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_refreshed_session_is_swapped_in_only_when_it_is_the_same_login_and_nobody_replaced_it_and_a_dropped_one_is_revoked() {
        let secrets = memory();
        let one = session("one");
        chatgpt::write_session(&secrets, TARGET, &one, "x").expect("kept");
        let handed = match chatgpt::read(&secrets, TARGET).expect("read") {
            Some(Kept::Session(k)) => k,
            other => panic!("{other:?}"),
        };
        let revoked = Mutex::new(Vec::<String>::new());
        let revoke = |json: &str| {
            revoked.lock().expect("lock").push(json.to_owned());
            true
        };
        let kept_now = || match chatgpt::read(&secrets, TARGET).expect("read") {
            Some(Kept::Session(k)) => k.json,
            other => panic!("{other:?}"),
        };
        // Not refreshed, none written back, and not a sign-in at all: the kept one stands, nothing revoked.
        for back in [None, Some(one.clone()), Some("not json".to_owned())] {
            let said = chatgpt::settle(&secrets, TARGET, &handed, back, &revoke);
            assert!(!said.contains("made-up"), "{said}");
            assert_eq!(kept_now(), one);
        }
        assert!(revoked.lock().expect("lock").is_empty());
        // Another account's: dropped and revoked, never kept in its place.
        let other = session_for("acct-made-up-2", "user-made-up-1", "other");
        assert!(chatgpt::settle(&secrets, TARGET, &handed, Some(other.clone()), &revoke).contains("another account"));
        assert_eq!((kept_now(), revoked.lock().expect("lock").clone()), (one.clone(), vec![other]));
        revoked.lock().expect("lock").clear();
        // The refreshed copy of the same login replaces it while the store holds what was handed in.
        let two = session("two");
        assert!(chatgpt::settle(&secrets, TARGET, &handed, Some(two.clone()), &revoke).contains("is kept"));
        assert_eq!(kept_now(), two);
        // But not once the person signed in again meanwhile: dropped, and revoked.
        let (three, four) = (session("three"), session("four"));
        chatgpt::write_session(&secrets, TARGET, &three, "x").expect("signed in again");
        assert!(chatgpt::settle(&secrets, TARGET, &handed, Some(four.clone()), &revoke).contains("changed while the run was going"));
        assert_eq!((kept_now(), revoked.lock().expect("lock").clone()), (three, vec![four]));
        let _ = KeptSession { json: String::new(), manifest: String::new() };
    }

    #[test]
    fn forgetting_a_session_revokes_it_at_openai_then_deletes_it_and_a_refused_revoke_is_said_and_a_key_needs_none() {
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let (revoke, asked) = revoker(Ok(()));
        let out = chatgpt::forget_with_revoke(&secrets, TARGET, &revoke).expect("forgotten");
        assert_eq!((out["signedIn"].clone(), out["revoked"].clone()), (serde_json::json!(false), serde_json::json!(true)));
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
        assert!(asked.lock().expect("lock")[0].contains("made-up-refresh-one"), "the kept session is what is revoked");
        // OpenAI refuses: said in words with the reason, no token in them, and the sign-in is deleted all the same.
        chatgpt::write_session(&secrets, TARGET, &session("two"), "x").expect("kept");
        let (revoke, _) = revoker(Err("OpenAI answered 400 Bad Request to the revoke"));
        let out = chatgpt::forget_with_revoke(&secrets, TARGET, &revoke).expect("forgotten");
        assert_eq!(out["revoked"], serde_json::json!(false));
        assert!(out["words"].as_str().is_some_and(|t| t.contains("chatgpt.com") && t.contains("own Codex") && t.contains("400") && !t.contains("made-up")), "{out}");
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
        // A key: nothing to revoke.
        secrets.set(TARGET, "sk-made-up-codex-key-0123456789", "k").expect("key");
        let (revoke, asked) = revoker(Ok(()));
        let out = chatgpt::forget_with_revoke(&secrets, TARGET, &revoke).expect("forgotten");
        assert_eq!(out["revoked"], serde_json::Value::Null);
        assert!(asked.lock().expect("lock").is_empty());
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
    }

    #[test]
    fn pasting_a_key_over_a_session_revokes_it_and_the_answer_carries_whether_that_went_through() {
        xenonet_platforms::install();
        let log = |_: &str| {};
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let (revoke, asked) = revoker(Ok(()));
        let out = chatgpt::paste_key(&secrets, TARGET, "sk-made-up-codex-key-0123456789", &revoke, &log).expect("kept");
        assert_eq!((out["kind"].clone(), out["revoked"].clone()), (serde_json::json!("api-key"), serde_json::json!(true)), "{out}");
        assert_eq!(asked.lock().expect("lock").len(), 1);
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Key(_))));
        // A refused revoke is in the answer, in words, and the key is kept all the same.
        chatgpt::write_session(&secrets, TARGET, &session("two"), "x").expect("kept");
        let (revoke, _) = revoker(Err("OpenAI answered 503 Service Unavailable to the revoke"));
        let out = chatgpt::paste_key(&secrets, TARGET, "sk-made-up-codex-key-0123456789", &revoke, &log).expect("kept");
        assert_eq!(out["revoked"], serde_json::json!(false));
        assert!(out["words"].as_str().is_some_and(|t| t.contains("503") && t.contains("chatgpt.com") && !t.contains("made-up")), "{out}");
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Key(_))));
        // A key that is not one revokes nothing, and a key over a key has nothing to say of revoking.
        chatgpt::write_session(&secrets, TARGET, &session("three"), "x").expect("kept");
        let (revoke, asked) = revoker(Ok(()));
        assert!(chatgpt::paste_key(&secrets, TARGET, "not a key", &revoke, &log).is_err());
        assert!(asked.lock().expect("lock").is_empty() && matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(_))));
        secrets.set(TARGET, "sk-made-up-codex-key-0123456789", "k").expect("key");
        let out = chatgpt::paste_key(&secrets, TARGET, "sk-made-up-other-key-9876543210", &revoke, &log).expect("kept");
        assert!(out.get("revoked").is_none());
    }

    #[test]
    fn two_holders_of_one_sign_in_cannot_exist_whoever_asks() {
        let dir = std::env::temp_dir().join(format!("xn-lock-{}", std::process::id()));
        let path = dir.join("session.lock");
        let first = SessionLock::take_at(&path).expect("the first holder");
        assert!(SessionLock::take_at(&path).is_none(), "a second, from the same process or another XenoNet's, is refused");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).expect("file").permissions().mode() & 0o777, 0o600, "the person's alone");
        }
        drop(first);
        assert!(SessionLock::take_at(&path).is_some(), "released when dropped");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_session_is_forgotten_with_revoked_false_and_words_and_a_delete_the_store_refuses_is_an_error() {
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let piece = secrets.memory_targets().into_iter().find(|t| t.ends_with(" 1")).expect("a piece");
        secrets.remove(&piece).expect("remove");
        let (revoke, asked) = revoker(Ok(()));
        let out = chatgpt::forget_with_revoke(&secrets, TARGET, &revoke).expect("forgotten");
        assert_eq!(out["revoked"], serde_json::json!(false), "a session was there and was never revoked: {out}");
        assert!(out["words"].as_str().is_some_and(|t| t.contains("damaged") && t.contains("chatgpt.com")), "{out}");
        assert!(asked.lock().expect("lock").is_empty() && secrets.memory_targets().is_empty());
        // The store refuses the delete: that is not "signed out".
        chatgpt::write_session(&secrets, TARGET, &session("two"), "x").expect("kept");
        secrets.refuse("XenoNet");
        let (revoke, _) = revoker(Ok(()));
        let (status, why) = chatgpt::forget_with_revoke(&secrets, TARGET, &revoke).expect_err("refused");
        assert!(status >= 500 && why.contains("didn't delete") && !why.contains("made-up"), "{status} {why}");
        secrets.accept_all();
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(_))), "it is still kept");
    }

    /// How many writes a full write of `json` takes over a kept `before`.
    fn writes_of(before: &str, json: &str) -> usize {
        let scratch = memory();
        chatgpt::write_session(&scratch, TARGET, before, "x").expect("kept");
        let n = scratch.writes();
        chatgpt::write_session(&scratch, TARGET, json, "x").expect("kept");
        scratch.writes() - n
    }

    #[test]
    fn a_sweep_the_store_refuses_after_the_manifest_is_not_a_failed_write_and_the_next_write_cleans_up() {
        let (old, new) = (session("old"), session("new"));
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &old, "x").expect("kept");
        secrets.refuse_after_writes(writes_of(&old, &new) - 1);
        chatgpt::write_session(&secrets, TARGET, &new, "x").expect("the session is kept: only the sweep was refused");
        secrets.accept_all();
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(k)) if k.json == new));
        let index = || secrets.get(&format!("{TARGET} index")).expect("get").expect("an index");
        assert!(index().contains(','), "the index still lists the old generation, whose sweep was refused: {}", index());
        chatgpt::write_session(&secrets, TARGET, &new, "x").expect("kept again");
        assert!(!index().contains(','), "the next write left only the current generation: {}", index());
    }

    #[test]
    fn a_sign_in_whose_sweep_is_refused_is_still_a_sign_in_and_still_revokes_the_old_session() {
        let w = world("flow-sweep");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("new"));
        }
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("old"), "x").expect("kept");
        secrets.refuse_after_writes(writes_of(&session("old"), &session("new")) - 1);
        let (revoke, asked) = revoker(Ok(()));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock_in(&w.root), revoke);
        let out = flow.outcome(Duration::from_secs(30), "x").expect("signed in");
        assert_eq!(out["signedIn"], serde_json::json!(true), "{out}");
        secrets.accept_all();
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(k)) if k.json.contains("made-up-refresh-new")));
        assert_eq!(asked.lock().expect("lock").len(), 1, "the old session was revoked all the same");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_swap_whose_sweep_is_refused_is_a_kept_session() {
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let handed = match chatgpt::read(&secrets, TARGET).expect("read") {
            Some(Kept::Session(k)) => k,
            other => panic!("{other:?}"),
        };
        secrets.refuse_after_writes(writes_of(&session("one"), &session("two")) - 1);
        let said = chatgpt::settle(&secrets, TARGET, &handed, Some(session("two")), &|_| true);
        secrets.accept_all();
        assert!(said.contains("is kept"), "{said}");
        assert!(matches!(chatgpt::read(&secrets, TARGET).expect("read"), Some(Kept::Session(k)) if k.json.contains("made-up-refresh-two")));
    }

    #[test]
    fn a_read_back_that_did_not_come_says_the_kept_session_may_need_a_new_sign_in() {
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let handed = match chatgpt::read(&secrets, TARGET).expect("read") {
            Some(Kept::Session(k)) => k,
            other => panic!("{other:?}"),
        };
        let said = chatgpt::settle(&secrets, TARGET, &handed, None, &|_| true);
        assert!(said.contains("sign in again") && !said.contains("stands"), "{said}");
    }

    #[test]
    fn a_sign_in_thread_that_panics_ends_the_flow_in_words_and_lets_go_of_the_lock() {
        let w = world("flow-panic");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("new"));
        }
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("old"), "x").expect("kept");
        let revoke: Revoke = Arc::new(|_| panic!("this test's revoke panics"));
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets, TARGET, lock_in(&w.root), revoke);
        let why = flow.outcome(Duration::from_secs(30), "x").expect_err("ended, not wedged");
        assert!(why.contains("stopped unexpectedly") && why.contains("sign in again"), "{why}");
        assert!(!flow.running());
        assert!(SessionLock::take_at(&w.root.join("locks/session.lock")).is_some(), "the lock is free");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_damaged_read_outside_the_lock_waits_for_it_a_moment_and_reads_again_and_no_home_is_no_lock() {
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let piece = secrets.memory_targets().into_iter().find(|t| t.ends_with(" 1")).expect("a piece");
        let whole = secrets.get(&piece).expect("get").expect("piece");
        secrets.remove(&piece).expect("remove");
        assert!(chatgpt::read(&secrets, TARGET).is_err(), "torn: a writer is in the middle of it");
        let dir = std::env::temp_dir().join(format!("xn-settled-{}", std::process::id()));
        let path = dir.join("session.lock");
        let held = SessionLock::take_at(&path).expect("a writer's lock");
        let secrets = Arc::new(secrets);
        let writer = {
            let secrets = secrets.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                secrets.set(&piece, &whole, "x").expect("the writer finishes");
                drop(held);
            })
        };
        let kept = chatgpt::read_settled(&secrets, TARGET, &path, Duration::from_secs(5)).expect("read after the writer ended");
        writer.join().expect("writer");
        assert!(matches!(kept, Some(Kept::Session(_))));
        // Damaged for good: still an error, after the wait.
        let piece = secrets.memory_targets().into_iter().find(|t| t.ends_with(" 1")).expect("a piece");
        secrets.remove(&piece).expect("remove");
        assert!(chatgpt::read_settled(&secrets, TARGET, &path, Duration::from_millis(300)).expect_err("damaged").contains("damaged"));
        let _ = std::fs::remove_dir_all(dir);
        // With no folder to put it in there is no lock, and the words say so.
        let why = SessionLock::path_in(None).expect_err("no home");
        assert!(why.contains("ADYTUM_HOME") && why.contains("HOME"), "{why}");
        assert!(SessionLock::path_in(Some(PathBuf::from("/x/adytum"))).is_ok_and(|p| p == std::path::Path::new("/x/adytum/xn-codex-session.lock")));
    }
}
