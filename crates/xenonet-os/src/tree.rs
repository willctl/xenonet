//! Ending a process and everything below it, on unix (Windows has job
//! objects: `process::Tree`).
//!
//! A process group isn't enough. Claude Code starts each command in a session
//! of its own (seen with 2.1.357: the shell leads its own group), so a signal
//! to the run's group ends Claude Code and leaves the command it was running
//! to go on, with nobody watching it. So what is below the process is found by
//! parent, and each is ended with the group it leads.
//!
//! What this doesn't reach is a process that has already cut itself off: one
//! whose parent ended before this looked is init's child, and no longer below.
#![cfg(unix)]

use std::collections::BTreeSet;

type Pid = libc::pid_t;

/// How many times the tree is looked at again for what started meanwhile.
/// Each look stops what it found, so a second look nearly always finds none.
const LOOKS: usize = 16;

/// Everything below `root` in a table of (process, parent), nearest first.
fn below(table: &[(Pid, Pid)], root: Pid) -> Vec<Pid> {
    let mut found = vec![root];
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        for (pid, _) in table.iter().filter(|(pid, up)| *up == parent && *pid > 1) {
            if !found.contains(pid) {
                found.push(*pid);
            }
        }
        at += 1;
    }
    found.remove(0);
    found
}

/// Every process here with its parent.
#[cfg(target_os = "linux")]
fn table() -> Vec<(Pid, Pid)> {
    let Ok(all) = std::fs::read_dir("/proc") else { return Vec::new() };
    all.flatten()
        .filter_map(|e| {
            let pid: Pid = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            // The name is in parentheses and may hold anything: the state and
            // the parent come after the last ")".
            let up = stat[stat.rfind(')')? + 1..].split_whitespace().nth(1)?.parse().ok()?;
            Some((pid, up))
        })
        .collect()
}

/// Every process here with its parent.
#[cfg(not(target_os = "linux"))]
fn table() -> Vec<(Pid, Pid)> {
    let Ok(out) = std::process::Command::new("/bin/ps").args(["-axo", "pid=,ppid="]).stdin(std::process::Stdio::null()).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?))
        })
        .collect()
}

#[expect(unsafe_code, reason = "kill(2), which std doesn't wrap for a process that isn't our child")]
fn signal(pid: Pid, sig: libc::c_int) {
    // SAFETY: kill takes a plain id and a signal; one that is gone answers
    // ESRCH, which is ignored.
    unsafe {
        libc::kill(pid, sig);
    }
}

/// Ends the group `pid` leads, if it leads one.
#[expect(unsafe_code, reason = "getpgid(2) and killpg(2), which std doesn't wrap")]
fn end_group(pid: Pid) {
    // SAFETY: both take plain ids and read nothing of ours.
    unsafe {
        if libc::getpgid(pid) == pid {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
}

/// Ends `root`, everything below it, and the groups they lead. Each is
/// stopped as it is found, and the tree is looked at until nothing new is in
/// it: a stopped process starts nothing and can't end, so its id is still its
/// own when it is killed.
pub fn kill_tree(root: u32) {
    let Some(root) = Pid::try_from(root).ok().filter(|p| *p > 1) else { return };
    let mut known: BTreeSet<Pid> = BTreeSet::from([root]);
    signal(root, libc::SIGSTOP);
    for _ in 0..LOOKS {
        let new: Vec<Pid> = below(&table(), root).into_iter().filter(|p| known.insert(*p)).collect();
        if new.is_empty() {
            break;
        }
        for p in new {
            signal(p, libc::SIGSTOP);
        }
    }
    for p in known {
        end_group(p);
        signal(p, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn what_is_below_a_process_is_found_by_parent_at_any_depth_and_nothing_else() {
        let table = [(10, 1), (11, 10), (12, 11), (13, 12), (20, 1), (21, 20), (10, 10)];
        assert_eq!(below(&table, 10), [11, 12, 13]);
        assert_eq!(below(&table, 13), Vec::<Pid>::new());
        assert_eq!(below(&[(1, 5), (5, 1), (6, 5)], 5), [6], "never init, and a loop ends");
    }

    #[test]
    fn a_command_in_a_session_of_its_own_ends_with_the_run_that_started_it() {
        use std::os::unix::process::CommandExt;
        let dir = std::env::temp_dir().join(format!("xenonet-tree-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("pid");
        // As Claude Code runs a command: a shell that leads its own group,
        // with a program below it. `set -m` gives each job its own group.
        let script = format!("set -m; sh -c 'echo $$ > {0}.part; mv {0}.part {0}; sleep 300; true' & wait", note.display());
        let mut child = std::process::Command::new("bash").args(["-c", &script]).process_group(0).spawn().unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !note.exists() {
            assert!(Instant::now() < end, "the command didn't start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let command: Pid = std::fs::read_to_string(&note).unwrap().trim().parse().unwrap();
        #[expect(unsafe_code, reason = "getpgid(2)")]
        // SAFETY: getpgid takes a plain id.
        let group = unsafe { libc::getpgid(command) };
        assert_eq!(group, command, "the command leads a group that isn't the run's");
        kill_tree(child.id());
        let _ = child.wait();
        // Killed and not collected by init yet counts as gone.
        let there = || {
            std::fs::read_to_string(format!("/proc/{command}/stat"))
                .map_or(cfg!(not(target_os = "linux")) && crate::process::running(command as u32, true), |s| !s.contains(") Z "))
        };
        while there() {
            assert!(Instant::now() < end, "the command outlived its run");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
