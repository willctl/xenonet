//! Codex's ChatGPT sign-in and sign-out, in a throwaway cell: a clone of the
//! prepared cell whose Codex state folder is a tmpfs, so the session Codex
//! writes (or is given to revoke) is in RAM only and never reaches a disk.
//! The login is `codex login --device-auth` through a root-owned wrapper with
//! fixed arguments; nothing of the person's own Codex (`~/.codex`) is read or
//! touched, and the answers carry the link, the code and the outcome, never a
//! token.

use super::secret::RunSecret;
use super::shared::{as_root, plain, stop_programs, Hidden, TmpFs, CELL_USER};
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

/// What Codex says on stderr when revoking a refresh token failed: it is only
/// a warning, and `codex logout` and a login's clearing of what was there
/// both exit 0 with it.
const REVOKE_FAILED: &str = "failed to revoke";

/// A sign-in that ended.
pub struct LoggedIn {
    /// The session as one line of JSON, for the credential store.
    pub line: String,
    pub session: Session,
    /// Whether the session that was there before could be revoked, when one was handed in.
    pub old_revoked: Option<bool>,
}

impl std::fmt::Debug for LoggedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggedIn").field("line", &"hidden").field("session", &self.session).field("old_revoked", &self.old_revoked).finish()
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

    /// Puts a session in Codex's home as root, from the stdin of `install`.
    async fn put_session(&self, session: &RunSecret) -> Result<(), ConfineError> {
        let argv = ["install", "-m", "0600", "-o", CELL_USER, "-g", CELL_USER, "/dev/stdin", SESSION_PATH].map(String::from).to_vec();
        let opts = Hidden(ExecOpts { stdin: Some(session.then_prompt(b"").trim_ascii_end().to_vec()), deadline: Some(Duration::from_mins(1)), ..ExecOpts::root() });
        let out = self.driver.exec(&self.name, &argv, opts.0).await.map_err(host)?;
        if out.success() {
            Ok(())
        } else {
            Err(ConfineError::Host(format!("the session could not be put in the cell: {}", plain(out.stderr_lossy().trim()))))
        }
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
    /// `old` is the session that was kept: it is put in the cell first, so the
    /// login's own clearing of what was there revokes it (best effort).
    pub fn chatgpt_login(&self, wall: &Wall, old: Option<&RunSecret>, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        // The thread's own error is the sign-in's own: a panic is a failed sign-in.
        on_own_thread(|| async { Ok(self.login_async(wall, old, on_prompt).await) }).unwrap_or_else(|e| Err(e.into()))
    }

    async fn login_async(&self, wall: &Wall, old: Option<&RunSecret>, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        let cell = self.open_login_cell(wall).await?;
        let ran = self.login_in(&cell, old, on_prompt).await;
        let removed = cell.close().await;
        match (ran, removed) {
            (Ok(done), Ok(())) => Ok(done),
            (Ok(_), Err(e)) => Err(e.into()),
            (Err(e), _) => Err(e),
        }
    }

    async fn login_in(&self, cell: &LoginCell, old: Option<&RunSecret>, on_prompt: &mut (dyn FnMut(DevicePrompt) + Send)) -> Result<LoggedIn, LoginError> {
        if let Some(old) = old {
            cell.put_session(old).await?;
        }
        let argv = [wrapper::CODEX_LOGIN_PATH, "login"].map(String::from).to_vec();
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
        Ok(LoggedIn { line, session, old_revoked: old.map(|_| !said.contains(REVOKE_FAILED)) })
    }

    /// Signs a session out in a throwaway cell, which revokes its refresh
    /// token. True when Codex said nothing of failing to revoke it.
    pub fn chatgpt_logout(&self, wall: &Wall, session: &RunSecret) -> Result<bool, ConfineError> {
        on_own_thread(|| async {
            let cell = self.open_login_cell(wall).await?;
            let ran = async {
                cell.put_session(session).await?;
                let argv = [wrapper::CODEX_LOGIN_PATH, "logout"].map(String::from).to_vec();
                let out = cell.driver.exec(&cell.name, &argv, ExecOpts { deadline: Some(Duration::from_mins(3)), ..ExecOpts::default() }).await.map_err(host)?;
                Ok::<bool, ConfineError>(out.success() && !format!("{}{}", out.stderr_lossy(), out.stdout_lossy()).contains(REVOKE_FAILED))
            }
            .await;
            let removed = cell.close().await;
            match (ran, removed) {
                (Ok(done), Ok(())) => Ok(done),
                (Ok(_), Err(e)) | (Err(e), _) => Err(e),
            }
        })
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
    }

    struct World {
        root: PathBuf,
        driver: FakeDriver,
        runner: Arc<CellRunner>,
        wall: Wall,
        how: Arc<Mutex<How>>,
    }

    fn session(tag: &str) -> String {
        let id = "eyJhbGciOiJub25lIn0.eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9wbGFuX3R5cGUiOiJwbHVzIiwiY2hhdGdwdF91c2VyX2lkIjoidXNlci1tYWRlLXVwLTEiLCJjaGF0Z3B0X2FjY291bnRfaWQiOiJhY2N0LW1hZGUtdXAtMSJ9fQ.bWFkZS11cC1zaWduYXR1cmU";
        serde_json::json!({
            "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
            "tokens": { "id_token": id, "access_token": format!("made-up-access-{tag}"), "refresh_token": format!("made-up-refresh-{tag}"),
                        "oauth_provenance": { "issuer": "https://auth.openai.com", "client_id": "app_EMoamEEZ73f0CkXaXp7hrann" }, "account_id": "acct-made-up-1" },
            "last_refresh": "2026-11-30T09:15:00.5Z",
        })
        .to_string()
    }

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
            if line.ends_with("xenonet-cell-login-codex logout") {
                let how = h.lock().expect("lock").clone();
                return if how.status == 0 { Output { status: Some(0), stderr: how.stderr.into_bytes(), ..Output::default() } } else { failed(how.status, &how.stderr) };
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
        driver.on_stream(move |_argv| {
            let how = h.lock().expect("lock").clone();
            let (ours, mut theirs) = duplex_ending(Output { status: Some(how.status), stderr: how.stderr.clone().into_bytes(), ..Output::default() });
            tokio::spawn(async move {
                let _ = theirs.write_all(how.printed.as_bytes()).await;
            });
            Ok(ours)
        });
        let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
        let runner = Arc::new(
            CellRunner::with_drivers(Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.clone(), CellRunner::apps()).with_prefix("adytum-test-").expect("prefix"),
        );
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:x").unwrap()).expect("wall");
        runner.prepare(&wall).expect("prepared");
        World { root, driver, runner, wall, how }
    }

    fn calls(w: &World) -> Vec<String> {
        w.driver.calls().iter().map(ToString::to_string).collect()
    }

    fn login(w: &World, old: Option<&RunSecret>) -> (Result<LoggedIn, LoginError>, Vec<DevicePrompt>) {
        let mut seen = Vec::new();
        let out = w.runner.chatgpt_login(&w.wall, old, &mut |p| seen.push(p));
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
        let (out, seen) = login(&w, None);
        let done = out.expect("signed in");
        assert_eq!(seen, [DevicePrompt { link: "https://auth.openai.com/codex/device".into(), code: "ABCD-12345".into() }], "the prompt, once");
        assert!(!done.line.contains('\n') && done.line.contains("made-up-refresh-one") && done.old_revoked.is_none());
        assert_eq!((done.session.account_id.as_str(), done.session.plan.as_deref()), ("acct-made-up-1", Some("plus")));
        assert!(!format!("{done:?}").contains("made-up-refresh") && !format!("{done:?}").contains("made-up-access"), "Debug holds no token: {done:?}");
        let lines: Vec<String> = calls(&w).into_iter().skip(before).collect();
        let at = |needle: &str| lines.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle} in {lines:?}"));
        let (mount, stream, umount, remove) = (at("mount -t tmpfs"), at("stream "), at("umount /home/cell/xn-codex/.codex"), at("remove "));
        assert!(mount < stream && stream < umount && umount < remove, "tmpfs, login, unmount, remove: {lines:?}");
        assert!(lines[stream].ends_with("xenonet-cell-login-codex login"), "only the login wrapper, fixed: {}", lines[stream]);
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
        let (out, seen) = login(&w, None);
        assert_eq!(out.expect_err("refused"), LoginError::NotEnabled);
        assert_eq!(seen, Vec::<DevicePrompt>::new());
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 0;
            h.stderr.clear();
            h.printed = PROMPT.replace("{code}", "ABCD-12345").replace("https://auth.openai.com/codex/device", "https://auth.openai.com.evil.example/codex/device");
            h.left = Some(session("one"));
        }
        let (out, seen) = login(&w, None);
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
        let why = match login(&w, None).0 {
            Err(LoginError::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        assert!(why.contains("not a ChatGPT sign-in") && !why.contains("sk-made-up"), "{why}");
        w.how.lock().expect("lock").left = None;
        assert!(matches!(login(&w, None).0, Err(LoginError::Failed(ref why)) if why.contains("left no sign-in")));
        {
            let mut h = w.how.lock().expect("lock");
            h.status = 2;
            h.stderr = "boom with sk-0123456789abcdef0123456789 in it".into();
        }
        let why = match login(&w, None).0 {
            Err(LoginError::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        assert!(why.contains("exit 2") && why.contains("[key]") && !why.contains("sk-0123"), "{why}");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn the_old_session_goes_into_the_tmpfs_first_so_the_login_revokes_it_and_a_failed_revoke_is_said() {
        let w = world("old");
        {
            let mut h = w.how.lock().expect("lock");
            h.printed = PROMPT.replace("{code}", "ABCD-12345");
            h.left = Some(session("new"));
        }
        let old_text = session("old");
        let old = RunSecret::holding(old_text.clone(), vec![]);
        let before = w.driver.calls().len();
        let done = login(&w, Some(&old)).0.expect("signed in");
        assert_eq!(done.old_revoked, Some(true));
        let all: Vec<DriverCall> = w.driver.calls().into_iter().skip(before).collect();
        let put = all.iter().position(|c| matches!(c, DriverCall::Exec(e) if e.root && e.argv.join(" ").contains("/dev/stdin /home/cell/xn-codex/.codex/auth.json"))).expect("put");
        let stream = all.iter().position(|c| matches!(c, DriverCall::Stream { .. })).expect("stream");
        assert!(put < stream, "the old session is in the cell before the login starts");
        if let DriverCall::Exec(e) = &all[put] {
            assert_eq!(String::from_utf8_lossy(&e.stdin), old_text);
        }
        w.how.lock().expect("lock").stderr = "WARN codex_login: failed to revoke auth tokens during logout: 503\n".into();
        assert_eq!(login(&w, Some(&old)).0.expect("signed in").old_revoked, Some(false), "it signed in, and the old one was not revoked: the caller says so");
        let _ = std::fs::remove_dir_all(&w.root);
    }

    #[test]
    fn a_logout_puts_the_session_in_the_tmpfs_runs_codex_logout_and_reads_a_failed_revoke() {
        let w = world("logout");
        let s = RunSecret::holding(session("one"), vec![]);
        let before = w.driver.calls().len();
        assert!(w.runner.chatgpt_logout(&w.wall, &s).expect("logged out"));
        let lines: Vec<String> = calls(&w).into_iter().skip(before).collect();
        let at = |n: &str| lines.iter().position(|l| l.contains(n)).unwrap_or_else(|| panic!("{n} in {lines:?}"));
        assert!(
            at("mount -t tmpfs") < at("/dev/stdin /home/cell/xn-codex/.codex/auth.json")
                && at("/dev/stdin /home/cell/xn-codex/.codex/auth.json") < at("xenonet-cell-login-codex logout")
                && at("xenonet-cell-login-codex logout") < at("umount")
        );
        assert!(!lines.iter().any(|l| l.contains("made-up")));
        w.how.lock().expect("lock").stderr = "WARN codex_login: failed to revoke auth tokens during logout: timeout\n".into();
        assert!(!w.runner.chatgpt_logout(&w.wall, &s).expect("logged out"), "Codex's warning is the failure");
        w.how.lock().expect("lock").status = 1;
        assert!(!w.runner.chatgpt_logout(&w.wall, &s).expect("ran"));
        assert!(w.driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")));
        let _ = std::fs::remove_dir_all(&w.root);
    }

    // ---------- what the service does with them ----------

    use crate::compose::runtime::chatgpt::{self, Kept, KeptSession, SessionLock};
    use crate::compose::runtime::wakes::Secrets;
    use xenonet_actors::secret_store::MemorySecrets;

    const TARGET: &str = "XenoNet/Codex runs";

    fn memory() -> Arc<Secrets> {
        Arc::new(Secrets::Memory(Mutex::new(MemorySecrets::default())))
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
        let flag = Arc::new(AtomicBool::new(false));
        let lock = SessionLock::take(&flag).expect("lock");
        assert!(SessionLock::take(&flag).is_none(), "one at a time");
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, lock);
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
        assert!(SessionLock::take(&flag).is_some(), "the lock is released when it ends");
        assert!(!flow.running());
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
        let flow = chatgpt::begin(w.runner.clone(), w.wall.clone(), secrets.clone(), TARGET, SessionLock::take(&Arc::new(AtomicBool::new(false))).expect("lock"));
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
        let other = session("other").replace("acct-made-up-1", "acct-made-up-2");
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
    }

    #[test]
    fn forgetting_a_session_revokes_it_in_a_cell_then_deletes_it_and_a_key_needs_no_cell() {
        let w = world("forget");
        let secrets = memory();
        chatgpt::write_session(&secrets, TARGET, &session("one"), "x").expect("kept");
        let before = calls(&w).len();
        let out = chatgpt::forget_with_revoke(&w.runner, &w.wall, &secrets, TARGET);
        assert_eq!((out["signedIn"].clone(), out["revoked"].clone()), (serde_json::json!(false), serde_json::json!(true)));
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none() && secrets.get(&format!("{TARGET} 1")).expect("get").is_none());
        assert!(calls(&w).iter().skip(before).any(|l| l.ends_with("xenonet-cell-login-codex logout")));
        // Codex's warning that the revoke failed is said, and the sign-in is deleted all the same.
        chatgpt::write_session(&secrets, TARGET, &session("two"), "x").expect("kept");
        w.how.lock().expect("lock").stderr = "WARN codex_login: failed to revoke auth tokens during logout: 503\n".into();
        let out = chatgpt::forget_with_revoke(&w.runner, &w.wall, &secrets, TARGET);
        assert_eq!(out["revoked"], serde_json::json!(false));
        assert!(out["words"].as_str().is_some_and(|t| t.contains("chatgpt.com") && t.contains("own Codex")), "{out}");
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
        // A key: nothing to revoke, no cell.
        secrets.set(TARGET, "sk-made-up-codex-key-0123456789", "k").expect("key");
        let before = calls(&w).len();
        let out = chatgpt::forget_with_revoke(&w.runner, &w.wall, &secrets, TARGET);
        assert_eq!(out["revoked"], serde_json::Value::Null);
        assert_eq!(calls(&w).len(), before, "no cell was made");
        assert!(chatgpt::read(&secrets, TARGET).expect("read").is_none());
        let _ = KeptSession { json: String::new(), manifest: String::new() };
        let _ = std::fs::remove_dir_all(&w.root);
    }
}
