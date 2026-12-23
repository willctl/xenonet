//! Running a program as a child of this one, and stopping it with everything it started.

use crate::{start_with, Failure, Kind, Place};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a program that was asked to stop has before it is killed.
const GRACE: Duration = Duration::from_secs(2);
/// How long a short question (`login status`) may take.
const QUESTION: Duration = Duration::from_secs(30);

/// A program as the person has it: no window, a process group of its own, so that stopping it stops
/// what it started too, and the caller's variables.
pub(crate) fn command(place: &Place, program: &Path, args: &[String]) -> Command {
    let mut cmd = on_this_terminal(place, program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// A program the person talks to, on this terminal, so in its process group.
pub(crate) fn on_this_terminal(place: &Place, program: &Path) -> Command {
    let (program, lead) = start_with(program, place);
    let mut cmd = Command::new(program);
    cmd.args(lead).envs(place.env.iter().map(|(k, v)| (k, v)));
    cmd
}

#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// Asks a child and everything it started to stop. On Windows that is final: taskkill has no
/// gentler way for a program with no window.
fn stop(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = child.id().to_string();
        let mut cmd = Command::new("taskkill.exe");
        cmd.args(["/PID", &pid, "/T", "/F"]).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if !cmd.status().is_ok_and(|s| s.success()) {
            let _ = child.kill();
        }
    }
    #[cfg(unix)]
    signal(child, libc::SIGTERM);
}

/// Kills what `stop` did not.
fn kill(child: &mut Child) {
    #[cfg(windows)]
    let _ = child.kill();
    #[cfg(unix)]
    signal(child, libc::SIGKILL);
}

/// Signals a child's process group. The group can outlive the child, so this does not look at
/// whether the child has ended.
#[cfg(unix)]
fn signal(child: &mut Child, signal: libc::c_int) {
    let Ok(pid) = libc::pid_t::try_from(child.id()) else { return };
    // SAFETY: a plain syscall. The group is our own child's (`command` made it), and its number is
    // not given out again while the child is unreaped or anything in the group runs.
    #[expect(unsafe_code, reason = "std has no call that signals a process group")]
    let sent = unsafe { libc::kill(-pid, signal) };
    if sent != 0 {
        let _ = child.kill();
    }
}

/// How a child ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Exit(i32),
    /// By a signal, ours or another's.
    Killed,
    NotFound,
    NotStarted,
}

pub(crate) struct Ran {
    pub end: End,
    pub timed_out: bool,
    pub stderr: String,
    pub ms: i64,
}

impl Ran {
    /// The failure of a call that was stopped, before anything it said counts.
    pub fn stopped(&self, abort: &AtomicBool, timeout: Duration) -> Option<Failure> {
        if abort.load(Ordering::SeqCst) {
            return Some(Failure::new(Kind::Aborted, "stopped while the model was running", self.ms));
        }
        self.timed_out.then(|| Failure::new(Kind::TimedOut, format!("the model did not answer within {}s", timeout.as_secs_f64()), self.ms))
    }

    /// The kind of failure, when the program's words (`said`) are all there is to go by.
    pub fn kind(&self, said: &str) -> Kind {
        match crate::classify(said) {
            _ if self.end == End::NotFound => Kind::NotInstalled,
            Kind::Other if said.trim().is_empty() || !matches!(self.end, End::Exit(_)) => Kind::Crashed,
            k => k,
        }
    }

    /// Why it ended, for the person: the first of `said` with words in it, the last line of its
    /// stderr, or its exit code.
    pub fn message(&self, program: &str, said: &str) -> String {
        let last_line = self.stderr.trim().lines().next_back().unwrap_or_default();
        match [said, last_line].into_iter().find(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => match self.end {
                End::Exit(code) => format!("{program} exited with code {code}"),
                _ => format!("{program} was stopped"),
            },
        }
    }
}

fn epoch_ms(t: Duration) -> i64 {
    i64::try_from(t.as_millis()).unwrap_or(i64::MAX)
}

/// Runs `cmd` with `input` on its stdin, handing each line of its output to `on_line`, until it
/// ends, `abort` is set, `on_line` returns false (it has what it wanted) or time runs out. It
/// returns soon after any of these, whatever the program and its children do about being stopped.
pub(crate) fn run(mut cmd: Command, input: &str, timeout: Duration, abort: &AtomicBool, mut on_line: impl FnMut(&str) -> bool) -> Ran {
    let start = Instant::now();
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let end = if e.kind() == ErrorKind::NotFound { End::NotFound } else { End::NotStarted };
            return Ran { end, timed_out: false, stderr: e.to_string(), ms: epoch_ms(start.elapsed()) };
        }
    };
    let (tx, lines) = mpsc::channel::<String>();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            let mut line = vec![];
            while out.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                if tx.send(String::from_utf8_lossy(&line).trim().to_string()).is_err() {
                    break;
                }
                line.clear();
            }
        });
    }
    let stderr = Arc::new(Mutex::new(String::new()));
    let errors = child.stderr.take().map(|e| keep(e, stderr.clone()));
    if let Some(mut stdin) = child.stdin.take() {
        // On a thread, since a program may talk before it has read all of a long prompt.
        let input = input.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let (mut timed_out, mut stopped, mut killed) = (false, None::<Instant>, false);
    let status = loop {
        let mut output_ended = false;
        match lines.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                if stopped.is_none() && !on_line(&line) {
                    stopped = Some(Instant::now());
                    stop(&mut child);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => output_ended = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Reaped only once its output ended, so that until then its group's number stays its own.
        if output_ended {
            if let Ok(Some(s)) = child.try_wait() {
                break Some(s);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        match stopped {
            None if abort.load(Ordering::SeqCst) || start.elapsed() > timeout => {
                timed_out = !abort.load(Ordering::SeqCst);
                stopped = Some(Instant::now());
                stop(&mut child);
            }
            Some(t) if !killed && t.elapsed() > GRACE => {
                killed = true;
                kill(&mut child);
            }
            // Something it started left its group and still holds its output: that is not waited for.
            Some(t) if t.elapsed() > GRACE * 2 => break child.try_wait().ok().flatten(),
            _ => {}
        }
    };
    if let Some(errors) = errors {
        let ended = Instant::now();
        while !errors.is_finished() && ended.elapsed() < GRACE {
            std::thread::sleep(Duration::from_millis(5));
        }
        if !errors.is_finished() {
            kill(&mut child); // a child of its own, left behind with its stderr open
        }
    }
    let stderr = std::mem::take(&mut *stderr.lock().unwrap_or_else(PoisonError::into_inner));
    let end = status.and_then(|s| s.code()).map_or(End::Killed, End::Exit);
    Ran { end, timed_out, stderr, ms: epoch_ms(start.elapsed()) }
}

/// Keeps the start of a stream, and reads the rest so the program never waits on a full pipe.
fn keep(mut from: impl Read + Send + 'static, to: Arc<Mutex<String>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = from.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let mut kept = to.lock().unwrap_or_else(PoisonError::into_inner);
            if kept.len() < 64_000 {
                kept.push_str(&String::from_utf8_lossy(&chunk[..n]));
            }
        }
    })
}

/// Asks a program a short question (`login status`): whether it exited well, and all it printed.
pub(crate) fn ask(cmd: Command) -> (bool, String) {
    let mut said = String::new();
    let ran = run(cmd, "", QUESTION, &AtomicBool::new(false), |line| {
        said.push_str(line);
        said.push('\n');
        true
    });
    said.push_str(&ran.stderr);
    (ran.end == End::Exit(0), said)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        command(&Place::default(), Path::new("/bin/sh"), &["-c".into(), script.into()])
    }

    fn alive(pid: &str) -> bool {
        // A killed process nobody has reaped yet has a pid still; its state says it is over.
        let state = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        !state.is_empty() && !state.starts_with('Z')
    }

    #[test]
    fn a_program_that_ignores_being_stopped_is_killed_with_its_children() {
        // Both the shell and the one it starts ignore SIGTERM, and the child holds the output open.
        let script = "trap '' TERM; (while :; do sleep 0.2; done) & echo $!; echo $$; while :; do sleep 0.2; done";
        let mut pids = vec![];
        let t0 = Instant::now();
        let ran = run(sh(script), "", Duration::from_millis(600), &AtomicBool::new(false), |l| {
            pids.push(l.to_string());
            true
        });
        assert!(ran.timed_out);
        assert_eq!(ran.end, End::Killed);
        assert!(t0.elapsed() >= GRACE, "it had its grace: {:?}", t0.elapsed());
        assert!(t0.elapsed() < GRACE * 3, "{:?}", t0.elapsed());
        assert_eq!(pids.len(), 2);
        std::thread::sleep(Duration::from_millis(100));
        for p in &pids {
            assert!(!alive(p), "{p} still runs");
        }
        assert_eq!(
            ran.stopped(&AtomicBool::new(false), Duration::from_millis(600)).map(|f| (f.kind, f.message)),
            Some((Kind::TimedOut, "the model did not answer within 0.6s".into()))
        );
        assert_eq!(ran.stopped(&AtomicBool::new(true), Duration::ZERO).map(|f| f.kind), Some(Kind::Aborted));
    }

    #[test]
    fn one_that_stops_when_asked_is_not_waited_on() {
        let t0 = Instant::now();
        let ran = run(sh("echo here; sleep 30"), "", Duration::from_secs(20), &AtomicBool::new(false), |_| false);
        assert!(!ran.timed_out && t0.elapsed() < GRACE, "{:?}", t0.elapsed());
    }

    #[test]
    fn a_child_left_behind_holds_nothing_up() {
        // The program is long gone; what it started still has its output.
        let t0 = Instant::now();
        let ran = run(sh("sleep 30 & echo done"), "", Duration::from_millis(500), &AtomicBool::new(false), |_| true);
        assert!(ran.timed_out && t0.elapsed() < GRACE * 3, "{:?}", t0.elapsed());
        let t0 = Instant::now();
        let ran = run(sh("sleep 30 >/dev/null & echo done"), "", Duration::from_secs(20), &AtomicBool::new(false), |_| true);
        assert!(ran.end == End::Exit(0) && t0.elapsed() < GRACE * 3, "{:?}", t0.elapsed());
    }

    #[test]
    fn its_input_output_and_end_come_back() {
        let mut lines = vec![];
        let ran = run(sh("cat; echo oops >&2; exit 3"), "a\nb\n", Duration::from_secs(20), &AtomicBool::new(false), |l| {
            lines.push(l.to_string());
            true
        });
        assert_eq!((lines.join(","), ran.end, ran.stderr.trim()), ("a,b".into(), End::Exit(3), "oops"));
        assert_eq!((ran.message("it", ""), ran.kind("oops"), ran.kind("")), ("oops".into(), Kind::Other, Kind::Crashed));
        let gone = run(command(&Place::default(), Path::new("/nowhere/agent"), &[]), "", Duration::from_secs(1), &AtomicBool::new(false), |_| true);
        assert_eq!((gone.end, gone.kind(&gone.stderr)), (End::NotFound, Kind::NotInstalled));
        assert_eq!(ask(sh("echo yes; exit 1")), (false, "yes\n".into()));
    }
}
