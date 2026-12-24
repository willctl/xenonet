//! Whether a process is running, on every platform the binary is built for,
//! and the commands XenoNet starts in the background, which show no window.

/// Windows gives each console program a window of its own when the program
/// starting it has no console to share, as XenoNet's service, its
/// supervisor and Desktop don't: git, PowerShell and the apps' commands
/// they run in the background would each flash one on the screen.
/// CREATE_NO_WINDOW keeps them hidden.
pub const NO_WINDOW: u32 = 0x0800_0000;

/// A command XenoNet runs in the background, which shows no window of its
/// own on Windows (`NO_WINDOW`), and is unchanged elsewhere. Every command
/// XenoNet starts takes it, but one meant to open a window for you; a
/// tokio command takes it through `as_std_mut`.
pub trait Background {
    fn no_window(&mut self) -> &mut Self;
}

impl Background for std::process::Command {
    fn no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(NO_WINDOW);
        }
        self
    }
}

/// A program XenoNet started and every process it starts in turn, which
/// stop together. On Windows that's a job object, which also ends them all
/// when XenoNet's handle to it closes: a headless turn there can be cmd.exe
/// running a .cmd that runs node, and stopping cmd.exe alone would leave
/// node running. On unix it's the child's process group, when the child
/// leads one (started with `process_group(0)`); otherwise the program
/// itself.
pub struct Tree {
    #[cfg(windows)]
    job: Option<Job>,
    #[cfg(unix)]
    group: Option<libc::pid_t>,
}

impl Tree {
    /// The tree of a child just started. What it starts from now on is in
    /// it too.
    pub fn of(child: &std::process::Child) -> Tree {
        #[cfg(windows)]
        {
            Tree { job: Job::new().filter(|j| j.assign(child)) }
        }
        #[cfg(unix)]
        {
            Tree { group: led_group(child.id()) }
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = child;
            Tree {}
        }
    }

    /// Whether any process in it still runs besides the child itself, which
    /// its starter waits on: none outside Windows.
    pub fn others(&self) -> bool {
        #[cfg(windows)]
        {
            self.job.as_ref().is_some_and(|j| j.active() > 0)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Stops it all, at once: the job on Windows (or the child, if it has
    /// none), the child's whole process group on unix when it leads one
    /// (SIGKILL), else the child alone.
    pub fn kill(&self, child: &mut std::process::Child) {
        #[cfg(windows)]
        {
            if let Some(j) = &self.job {
                j.kill();
            }
        }
        #[cfg(unix)]
        if let Some(g) = self.group {
            kill_group(g);
        }
        let _ = child.kill();
    }
}

/// `pid`'s process group, if `pid` leads it: what a child started with
/// `process_group(0)` does. A child that shares its starter's group is
/// not one to signal as a group, which would reach the starter too.
#[cfg(unix)]
#[expect(unsafe_code, reason = "getpgid(2), which std doesn't wrap")]
fn led_group(pid: u32) -> Option<libc::pid_t> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: getpgid takes a plain pid and reads nothing of ours.
    (unsafe { libc::getpgid(pid) } == pid).then_some(pid)
}

#[cfg(unix)]
#[expect(unsafe_code, reason = "killpg(2), which std doesn't wrap")]
fn kill_group(group: libc::pid_t) {
    // SAFETY: killpg takes a plain group id; one with no members left
    // answers ESRCH, which is ignored.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

/// A program started on unix with a descriptor of its own at a number it
/// is told (`Held::start`), which Adytum's `exec::Spawned` has no way to
/// pass: the run's sign-in comes this way, so it is in no environment.
/// Like `Spawned` it leads its own process group, has a deadline that
/// stops the group, and is polled rather than waited on.
///
/// The descriptor is a pipe, which Claude Code can open as `/dev/fd/N` (a
/// socket can't be on Linux), and the program has descriptors 0 to 3 and no
/// other. The line goes into the pipe only after the program has started,
/// and XenoNet's end is closed right after, so what holds the read end
/// early holds an empty pipe. What is left: on macOS a pipe's two ends are
/// made close-on-exec by a second call (there is no `pipe2`), so a process
/// forked by another thread of the service in the microseconds between the
/// two calls holds the read end too and could read the line before the
/// program does. On Linux `pipe2` makes both ends close-on-exec at once, and
/// there is no such gap.
#[cfg(unix)]
pub struct Held {
    child: std::process::Child,
    group: libc::pid_t,
    started: std::time::Instant,
    deadline: Option<std::time::Duration>,
    ended: bool,
    code: Option<i32>,
    timed_out: bool,
    pub stdin: Option<std::process::ChildStdin>,
    pub stdout: Option<std::process::ChildStdout>,
    pub stderr: Option<std::process::ChildStderr>,
}

/// The process group of a program an earlier XenoNet started, which this one
/// can only look at and stop: it isn't its child, so how it ends isn't told.
/// There are none on Windows, where a run's job object ends it with the
/// XenoNet that started it.
pub struct Left {
    #[cfg(unix)]
    group: libc::pid_t,
}

/// How far a process's start may be from when XenoNet noted it was starting
/// it: the two are read from clocks that can be moved apart a little.
#[cfg(unix)]
const START_SLACK_MS: f64 = 10e3;

impl Left {
    /// The group `pid` leads, when that is still the program started at `at`
    /// (ms, UTC). A process id is given to another process once its own has
    /// ended, so the number alone may name one that has nothing to do with
    /// XenoNet, and None is the answer then, as it is once the program itself
    /// is gone.
    #[cfg(unix)]
    pub fn find(pid: u32, at: f64) -> Option<Left> {
        let group = led_group(pid).filter(|g| *g > 1)?;
        ((started_ms(group)? - at).abs() < START_SLACK_MS).then_some(Left { group })
    }

    #[cfg(not(unix))]
    pub fn find(_pid: u32, _at: f64) -> Option<Left> {
        None
    }

    /// Whether anything in the group still runs.
    pub fn running(&self) -> bool {
        #[cfg(unix)]
        {
            group_running(self.group)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Kills everything in the group now, and what it started in a group of
    /// its own.
    pub fn kill(&self) {
        #[cfg(unix)]
        {
            crate::tree::kill_tree(self.group.unsigned_abs());
            kill_group(self.group);
        }
    }
}

/// When a process started, in ms (UTC): on Linux from its ticks since boot
/// (/proc/<pid>/stat, 100 a second) and how long the machine has been up.
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "clock_gettime(2) of the time since boot, which std doesn't wrap")]
fn started_ms(pid: libc::pid_t) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name is in parentheses and may hold anything, so the fields are
    // counted from after the last ")".
    let ticks: f64 = stat[stat.rfind(')')? + 1..].split_whitespace().nth(19)?.parse().ok()?;
    let mut up = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime writes one timespec, a local that outlives it.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &raw mut up) } != 0 {
        return None;
    }
    let up = up.tv_sec as f64 * 1e3 + up.tv_nsec as f64 / 1e6;
    Some(xenonet_text::time::now_ms() - (up - ticks * 10.0))
}

/// The same on macOS, which keeps the time itself.
#[cfg(target_os = "macos")]
#[expect(unsafe_code, reason = "proc_pidinfo(3), which std doesn't wrap")]
fn started_ms(pid: libc::pid_t) -> Option<f64> {
    let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: a struct of plain numbers, for which zeros are a value;
    // proc_pidinfo writes at most the size it is told.
    let (info, wrote) = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let wrote = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (info, wrote)
    };
    (wrote == size).then_some(info.pbi_start_tvsec as f64 * 1e3 + info.pbi_start_tvusec as f64 / 1e3)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn started_ms(_pid: libc::pid_t) -> Option<f64> {
    None
}

/// Whether anything in `group` still runs: signal 0 sends nothing, and a
/// member that has exited but isn't reaped counts.
#[cfg(unix)]
#[expect(unsafe_code, reason = "killpg(2) with signal 0, which std doesn't wrap")]
fn group_running(group: libc::pid_t) -> bool {
    // SAFETY: killpg takes a plain group id and a signal; 0 sends none.
    unsafe { libc::killpg(group, 0) == 0 }
}

/// A line a `Held` is given on a descriptor of its own, at the number `at`.
#[cfg(unix)]
pub struct Give<'a> {
    pub line: &'a str,
    pub at: i32,
}

/// How a `Held` ended: its exit code (None if a signal ended it), and
/// whether its deadline stopped it.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldExit {
    pub code: Option<i32>,
    pub timed_out: bool,
}

#[cfg(unix)]
impl Held {
    /// Starts `cmd` with its standard input, output and error as pipes, in
    /// a process group of its own. With `give`, the program has the read end
    /// of a pipe at `give.at`, and every other descriptor of ours that
    /// isn't close-on-exec is closed in it (std makes ours close-on-exec,
    /// but a library may not). The line and a newline go into the pipe once
    /// the program has started, and our end is closed.
    pub fn start(mut cmd: std::process::Command, deadline: Option<std::time::Duration>, give: Option<Give<'_>>) -> std::io::Result<Held> {
        use std::os::fd::{AsRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
        // Looked at before the pipe is made, so its ends aren't in it.
        let mut ends: Option<(OwnedFd, OwnedFd)> = None;
        if let Some(g) = &give {
            let strays = left_open();
            let ceiling = fd_ceiling();
            let (read, write) = std::io::pipe()?;
            let (read, write): (OwnedFd, OwnedFd) = (read.into(), write.into());
            give_fd(&mut cmd, read.as_raw_fd(), g.at, strays, ceiling);
            ends = Some((read, write));
        }
        let mut child = cmd.spawn()?;
        let group = libc::pid_t::try_from(child.id()).map_err(|_| std::io::Error::other("a process id too large for a group"));
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let group = match group {
            Ok(g) => g,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let held = Held { child, group, started: std::time::Instant::now(), deadline, ended: false, code: None, timed_out: false, stdin, stdout, stderr };
        if let (Some((read, write)), Some(g)) = (ends, &give) {
            // The program has its own copy of the read end.
            drop(read);
            let mut write = std::fs::File::from(write);
            // A failure leaves the run to be stopped by its drop. A program
            // that ended before it read its line is no failure to start: how
            // it ended and what it printed say more.
            match std::io::Write::write_all(&mut write, g.line.as_bytes()).and_then(|()| std::io::Write::write_all(&mut write, b"\n")) {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e),
                _ => {}
            }
        }
        Ok(held)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Whether anything in the child's group still runs.
    pub fn group_running(&self) -> bool {
        group_running(self.group)
    }

    /// Whether the child has ended, without waiting. Past the deadline the
    /// group is killed, as `Spawned::try_wait` does.
    pub fn try_wait(&mut self) -> std::io::Result<Option<HeldExit>> {
        if !self.ended {
            if let Some(status) = self.child.try_wait()? {
                self.ended = true;
                self.code = status.code();
            }
        }
        let late = self.deadline.is_some_and(|d| self.started.elapsed() >= d);
        if late && (!self.ended || self.group_running()) {
            self.kill_group();
            self.timed_out = true;
            self.ended = true;
        }
        Ok(self.ended.then_some(HeldExit { code: self.code, timed_out: self.timed_out }))
    }

    /// Kills the child, what it started and its group now, and reaps the
    /// child. What it started goes with it even in a group of its own, where
    /// Claude Code puts each command (`tree`).
    pub fn kill_group(&mut self) {
        if !self.ended {
            crate::tree::kill_tree(self.child.id());
        }
        kill_group(self.group);
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        if !self.ended && !matches!(self.child.try_wait(), Ok(Some(_))) {
            self.kill_group();
        }
    }
}

#[cfg(unix)]
#[expect(unsafe_code, reason = "pre_exec, which std marks unsafe")]
fn give_fd(cmd: &mut std::process::Command, from: libc::c_int, at: libc::c_int, strays: Vec<libc::c_int>, ceiling: libc::c_int) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure makes only dup2, fcntl and syscall calls,
    // which are async-signal-safe, and touches no memory of the parent's but
    // the list it owns.
    unsafe {
        cmd.pre_exec(move || {
            place(from, at)?;
            shut(&strays, at, ceiling);
            Ok(())
        });
    }
}

/// The descriptors of ours from 4 up that don't close on exec, by what the
/// process holds open now. Read before the pipe is made.
#[cfg(unix)]
#[expect(unsafe_code, reason = "fcntl(2), which std doesn't wrap")]
fn left_open() -> Vec<libc::c_int> {
    let Ok(dir) = std::fs::read_dir("/dev/fd") else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<libc::c_int>().ok())
        .filter(|&fd| {
            // SAFETY: F_GETFD on a number reads only the flags; one that isn't open answers -1.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            fd >= 4 && flags >= 0 && flags & libc::FD_CLOEXEC == 0
        })
        .collect()
}

/// The soft limit on open files to ask for in place of `soft`, or None when
/// it's high enough: 10,240 (macOS's OPEN_MAX), or the hard limit under
/// that. No higher anywhere, since the programs XenoNet starts take the
/// limit from it, and some look at every descriptor up to it.
#[cfg(unix)]
fn raised(soft: libc::rlim_t, hard: libc::rlim_t) -> Option<libc::rlim_t> {
    let want = hard.min(10_240);
    (want > soft).then_some(want)
}

/// Raises how many files this process may have open, for a service that
/// holds many connections. Left as it is where the system refuses.
#[cfg_attr(unix, expect(unsafe_code, reason = "getrlimit(2) and setrlimit(2), which std doesn't wrap"))]
pub fn raise_open_files() {
    #[cfg(unix)]
    {
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: getrlimit writes only the struct it's given.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut lim) } != 0 {
            return;
        }
        if let Some(n) = raised(lim.rlim_cur, lim.rlim_max) {
            lim.rlim_cur = n;
            // SAFETY: setrlimit reads only the struct it's given.
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const lim) };
        }
    }
}

/// How far up the child looks for descriptors to keep from the exec: the
/// soft limit on open files, read in the parent, capped so a huge limit
/// doesn't make every start slow.
#[cfg(unix)]
#[expect(unsafe_code, reason = "getrlimit(2), which std doesn't wrap")]
fn fd_ceiling() -> libc::c_int {
    const CAP: libc::c_int = 65_536;
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes only the struct it's given.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut lim) } != 0 {
        return CAP;
    }
    libc::c_int::try_from(lim.rlim_cur).map_or(CAP, |n| n.min(CAP))
}

/// In the child, after `place`: no descriptor but 0 to `at` goes through the
/// exec. On Linux every one from `at` + 1 up is marked close-on-exec with
/// close_range. Elsewhere (or on a Linux without it) each one from `at` + 1
/// up to `ceiling`, and any `left_open` found above that, is marked
/// close-on-exec where it isn't already. Marking rather than closing never
/// touches the pipe std reports a failed exec on (it is close-on-exec
/// already), even when another thread closed a listed number and std's pipe
/// took it, and it covers descriptors opened after `left_open` looked.
#[cfg(unix)]
#[expect(unsafe_code, reason = "close_range(2) and fcntl(2), which std doesn't wrap")]
fn shut(strays: &[libc::c_int], at: libc::c_int, ceiling: libc::c_int) {
    #[cfg(target_os = "linux")]
    {
        const CLOSE_RANGE_CLOEXEC: libc::c_uint = 1 << 2;
        let first = libc::c_uint::try_from(at + 1).unwrap_or(4);
        // SAFETY: a plain syscall with numbers; it touches no memory.
        if unsafe { libc::syscall(libc::SYS_close_range, first, libc::c_uint::MAX, CLOSE_RANGE_CLOEXEC) } == 0 {
            return;
        }
    }
    let keep = |fd: libc::c_int| {
        // SAFETY: F_GETFD and F_SETFD on a number read and set only its
        // flags; one that isn't open answers -1, which is skipped.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    };
    for fd in (at + 1)..ceiling {
        keep(fd);
    }
    for &fd in strays {
        if fd >= ceiling {
            keep(fd);
        }
    }
}

/// In the child, between fork and exec: `from` at the number `at`, without
/// close-on-exec. When it already has that number it only loses the flag.
#[cfg(unix)]
#[expect(unsafe_code, reason = "dup2(2) and fcntl(2), which std doesn't wrap")]
fn place(from: libc::c_int, at: libc::c_int) -> std::io::Result<()> {
    // SAFETY: plain descriptor numbers; both calls are async-signal-safe.
    unsafe {
        if from == at {
            let flags = libc::fcntl(at, libc::F_GETFD);
            if flags < 0 || libc::fcntl(at, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error());
            }
        } else if libc::dup2(from, at) < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// A Windows job object whose processes end when its last handle closes
/// (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).
#[cfg(windows)]
struct Job(isize);

#[cfg(windows)]
#[expect(unsafe_code, reason = "job objects, which std doesn't wrap")]
impl Job {
    fn handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0 as windows_sys::Win32::Foundation::HANDLE
    }

    fn new() -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: a job with no name and the default security; its limits
        // are read from a local that outlives the call, with its own size.
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let job = Job(h as isize);
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            (SetInformationJobObject(h, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) != 0).then_some(job)
        }
    }

    fn assign(&self, child: &std::process::Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: both handles are open: the job's is this Job's own, and the
        // child's is std's, which it holds until the child is dropped.
        unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.handle(), child.as_raw_handle().cast()) != 0 }
    }

    /// How many of its processes still run.
    fn active(&self) -> u32 {
        use windows_sys::Win32::System::JobObjects::{JobObjectBasicAccountingInformation, QueryInformationJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION};
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let size = size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32;
        // SAFETY: the job's handle is open, and the answer goes to a local
        // of the size given.
        let ok = unsafe { QueryInformationJobObject(self.handle(), JobObjectBasicAccountingInformation, (&raw mut info).cast(), size, std::ptr::null_mut()) != 0 };
        if ok {
            info.ActiveProcesses
        } else {
            0
        }
    }

    fn kill(&self) {
        // SAFETY: the job's handle is open.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.handle(), 1);
        }
    }
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "closing the job's handle, which std doesn't wrap")]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is this Job's own and closed once, here.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle());
        }
    }
}

/// Ties a child to this process on Windows, where a child outlives its
/// parent: it ends when this process does, however it ends, through a job
/// this process holds open until it exits. Readers the service keeps
/// running (system.rs) would otherwise pile up, one more each restart.
/// True when it was tied.
#[cfg(windows)]
#[expect(unsafe_code, reason = "AssignProcessToJobObject, which std doesn't wrap")]
pub fn end_with_this_process(child: std::os::windows::io::RawHandle) -> bool {
    static JOB: std::sync::OnceLock<Option<Job>> = std::sync::OnceLock::new();
    let Some(job) = JOB.get_or_init(Job::new) else { return false };
    // SAFETY: the job's handle is open for as long as this process runs,
    // and the child's is its owner's, open while the child is held.
    unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(job.handle(), child.cast()) != 0 }
}

/// Whether `pid` is a running process. On unix that's kill(pid, 0), which
/// sends nothing; on Windows, a process it can open that hasn't exited, as
/// libuv's uv_kill(pid, 0) checks. A process that's there but another
/// user's (EPERM, or access denied on Windows) counts only with `others`.
pub fn running(pid: u32, others: bool) -> bool {
    pid != 0 && check(pid, others)
}

#[cfg(unix)]
#[expect(unsafe_code, reason = "kill(2) with signal 0, which std doesn't wrap")]
fn check(pid: u32, others: bool) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    // SAFETY: kill with signal 0 sends nothing; it only checks that the
    // process exists and may be signalled.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    others && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "OpenProcess and GetExitCodeProcess, which std doesn't wrap")]
fn check(pid: u32, others: bool) -> bool {
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn GetExitCodeProcess(process: isize, code: *mut u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    // SAFETY: OpenProcess takes plain values; the handle it gives is asked
    // one question, through a local that outlives the call, then closed.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | SYNCHRONIZE, 0, pid);
        if h == 0 {
            return others && std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &raw mut code) != 0 && code == STILL_ACTIVE;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(any(unix, windows)))]
fn check(_pid: u32, _others: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::running;
    #[cfg(unix)]
    use super::Tree;

    #[cfg(unix)]
    #[test]
    fn a_low_limit_on_open_files_is_raised_and_a_high_one_left() {
        assert_eq!(super::raised(256, libc::RLIM_INFINITY), Some(10_240));
        assert_eq!(super::raised(1024, 4096), Some(4096));
        assert_eq!(super::raised(4096, 4096), None);
        assert_eq!(super::raised(65_536, 1 << 20), None);
    }

    #[test]
    fn this_process_runs_and_nothing_else_is_made_up() {
        assert!(running(std::process::id(), false));
        assert!(running(std::process::id(), true));
        assert!(!running(0, true));
        assert!(!running(u32::MAX - 1, true));
    }

    #[cfg(unix)]
    #[test]
    fn killing_a_group_leader_kills_what_it_started_too() {
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};
        // The shell starts a grandchild that prints its pid, then both wait.
        let mut child = Command::new("sh").args(["-c", "sleep 300 & echo $!; wait"]).stdout(Stdio::piped()).process_group(0).spawn().expect("sh starts");
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().expect("piped")), &mut line).expect("the grandchild's pid");
        let grandchild: u32 = line.trim().parse().expect("a pid");
        assert!(running(grandchild, false));
        let tree = Tree::of(&child);
        tree.kill(&mut child);
        let _ = child.wait();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // A killed grandchild is reparented to init, which reaps it; wait for that.
        while running(grandchild, false) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!running(grandchild, false), "the grandchild is still running");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_left_running_is_known_by_its_start_and_not_by_its_number_alone() {
        use super::Left;
        use std::os::unix::process::CommandExt as _;
        let at = xenonet_text::time::now_ms();
        let mut child = std::process::Command::new("sleep").arg("300").process_group(0).spawn().expect("sleep starts");
        assert!(Left::find(child.id(), at - 3600e3).is_none(), "another process has that number now");
        let left = Left::find(child.id(), at).expect("the program started at that time");
        assert!(left.running());
        left.kill();
        let _ = child.wait();
        assert!(!left.running() && Left::find(child.id(), at).is_none());
        // One that leads no group shares its starter's, which is never signalled.
        let mut child = std::process::Command::new("sleep").arg("300").spawn().expect("sleep starts");
        assert!(Left::find(child.id(), xenonet_text::time::now_ms()).is_none());
        let _ = child.kill();
        let _ = child.wait();
    }

    #[cfg(unix)]
    #[test]
    fn a_child_in_the_starters_group_is_killed_alone() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("sleep").arg("300").stdout(Stdio::null()).spawn().expect("sleep starts");
        let tree = Tree::of(&child);
        assert!(tree.group.is_none(), "the test's own group must never be signalled");
        tree.kill(&mut child);
        assert!(child.wait().is_ok());
    }

    /// Runs `script` under `sh -c` as a held run, with `line` on descriptor 3,
    /// and returns what it printed.
    #[cfg(unix)]
    fn held(script: &str, line: Option<&str>) -> String {
        use std::io::Read as _;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", script]);
        let give = line.map(|line| super::Give { line, at: 3 });
        let mut h = super::Held::start(cmd, Some(std::time::Duration::from_secs(20)), give).expect("sh starts");
        let mut out = String::new();
        h.stdout.take().expect("piped").read_to_string(&mut out).expect("output");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while h.try_wait().expect("waits").is_none() {
            assert!(std::time::Instant::now() < until, "the run ended");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        out
    }

    /// The line is longer than a pipe holds, so it is still being written when
    /// the program ends.
    #[cfg(unix)]
    #[test]
    fn a_program_that_ends_before_it_reads_its_line_is_told_by_how_it_ended() {
        assert_eq!(held("echo said; exit 7", Some(&"x".repeat(1 << 20))), "said\n");
    }

    /// The numbers from 4 up that `sh` finds open (a path in /dev/fd exists
    /// for each descriptor the process holds).
    #[cfg(unix)]
    const OPEN_FROM_4: &str = "n=4; while [ $n -lt 120 ]; do [ -e /dev/fd/$n ] && echo \"open $n\"; n=$((n+1)); done; echo done";

    #[cfg(unix)]
    #[test]
    #[expect(unsafe_code, reason = "fcntl(2) on a descriptor the test owns")]
    fn a_held_run_has_descriptors_0_to_3_and_nothing_a_service_left_open() {
        use std::os::fd::AsRawFd;
        // A descriptor some code of the service made without close-on-exec,
        // and one it did make close-on-exec.
        let stray = std::fs::File::open("/dev/null").expect("opens");
        // SAFETY: fcntl on a descriptor this test owns, clearing its close-on-exec flag.
        unsafe {
            let flags = libc::fcntl(stray.as_raw_fd(), libc::F_GETFD);
            assert!(flags >= 0 && libc::fcntl(stray.as_raw_fd(), libc::F_SETFD, flags & !libc::FD_CLOEXEC) == 0);
        }
        let careful = std::fs::File::open("/dev/null").expect("opens");
        let out = held(&format!("[ -e /dev/fd/3 ] && echo three; {OPEN_FROM_4}"), Some("made-up-token-nova"));
        drop((stray, careful));
        assert_eq!(out, "three\ndone\n", "descriptors 0-3 and no other: {out}");
        let out = held(OPEN_FROM_4, None);
        assert_eq!(out, "done\n", "a held run without a descriptor to give has none either: {out}");
    }

    #[cfg(unix)]
    #[test]
    fn a_held_run_reads_its_line_from_dev_fd_3_and_then_the_end() {
        // As Claude Code reads it on Linux: by opening /dev/fd/3, a pipe (a
        // socket can't be opened that way), one line and then the end, which
        // comes only because XenoNet closed its end after writing.
        let out = held("IFS= read -r tok < /dev/fd/3; rest=$(cat < /dev/fd/3); echo \"len: ${#tok} rest: ${#rest}\"", Some("made-up-token-nova"));
        assert_eq!(out, "len: 18 rest: 0\n");
    }
}
