//! What a tunnel runs on: this computer, or a test's stand-in.

use async_trait::async_trait;
use std::time::Duration;
use tokio::io::AsyncReadExt as _;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Debug, Default)]
pub struct RunOut {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// A child tunnel: its pid, the lines it writes (stdout and stderr), how
/// it ended (`it exited with code 1`, `it couldn't start: ENOENT`), and how
/// to stop it.
pub struct Spawned {
    pub pid: Option<u32>,
    pub lines: mpsc::UnboundedReceiver<String>,
    pub exit: oneshot::Receiver<String>,
    pub kill: Box<dyn Fn() + Send + Sync>,
}

#[async_trait]
pub trait TunnelHost: Send + Sync {
    fn exists(&self, file: &str) -> bool;
    async fn run(&self, file: &str, args: &[String], timeout: Duration) -> RunOut;
    fn spawn(&self, file: &str, args: &[String]) -> Result<Spawned, String>;
    fn now(&self) -> f64;
    fn path_var(&self) -> String;
    fn platform(&self) -> &'static str;
    fn kill_pid(&self, _pid: u32) {}
}

/// This computer.
pub struct SystemHost;

#[async_trait]
impl TunnelHost for SystemHost {
    fn exists(&self, file: &str) -> bool {
        std::fs::metadata(file).is_ok_and(|m| m.is_file())
    }
    async fn run(&self, file: &str, args: &[String], timeout: Duration) -> RunOut {
        let mut cmd = tokio::process::Command::new(file);
        cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        xenonet_os::process::Background::no_window(cmd.as_std_mut());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return RunOut { stderr: e.to_string(), ..Default::default() },
        };
        let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        // What it wrote is kept when it takes too long: `tailscale funnel`
        // writes the link that allows Funnel, then waits for the person.
        let done = tokio::time::timeout(timeout, async {
            let read_out = async {
                if let Some(o) = &mut out {
                    let _ = o.read_to_end(&mut stdout).await;
                }
            };
            let read_err = async {
                if let Some(e) = &mut err {
                    let _ = e.read_to_end(&mut stderr).await;
                }
            };
            tokio::join!(read_out, read_err);
            child.wait().await
        })
        .await;
        RunOut {
            ok: matches!(&done, Ok(Ok(s)) if s.success()),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            timed_out: done.is_err(),
        }
    }
    fn spawn(&self, file: &str, args: &[String]) -> Result<Spawned, String> {
        let mut cmd = tokio::process::Command::new(file);
        cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        xenonet_os::process::Background::no_window(cmd.as_std_mut());
        let mut child = cmd.spawn().map_err(|e| xenonet_os::fs::code_of(&e).map_or_else(|| e.to_string(), str::to_string))?;
        let pid = child.id();
        let (tx, lines) = mpsc::unbounded_channel();
        for out in [
            child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
            child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            tokio::spawn(async move {
                let (mut r, mut buf) = (tokio::io::BufReader::new(out), Vec::new());
                while let Some(l) = crate::lines::next_line(&mut r, &mut buf).await {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
            });
        }
        let (done, exit) = oneshot::channel();
        let (kill_tx, mut kill_rx) = mpsc::unbounded_channel::<()>();
        tokio::spawn(async move {
            let status = tokio::select! {
                s = child.wait() => s,
                _ = kill_rx.recv() => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            let code = status.ok().and_then(|s| s.code());
            let _ = done.send(match code {
                Some(c) => format!("it exited with code {c}"),
                None => "it exited".into(),
            });
        });
        Ok(Spawned {
            pid,
            lines,
            exit,
            kill: Box::new(move || {
                let _ = kill_tx.send(());
            }),
        })
    }
    fn now(&self) -> f64 {
        crate::borrowed::now_ms()
    }
    fn path_var(&self) -> String {
        std::env::var("PATH").unwrap_or_default()
    }
    fn platform(&self) -> &'static str {
        crate::borrowed::platform()
    }
    fn kill_pid(&self, pid: u32) {
        #[cfg(unix)]
        #[expect(unsafe_code, reason = "kill(2), which std doesn't wrap, for the JS's process.kill(pid, \"SIGTERM\")")]
        {
            extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            // SAFETY: kill only sends a signal, here SIGTERM to a pid ps
            // has just named as the tool; it touches no memory of ours.
            unsafe {
                kill(pid as i32, 15);
            }
        }
        let _ = pid;
    }
}
