//! macOS's application firewall across the service's updates. The service
//! is signed ad hoc, and the firewall knows such a program by its code's
//! hash as well as its path, so a new build at the same path (`active`)
//! loses the allow the person gave the last one, though `--listapps` still
//! lists the path as allowed. XenoNet keeps `service/firewall`: the build
//! (active/.from's mark) the firewall was last known to let in. When the
//! firewall is on and lets `active` in by name but knew an earlier build,
//! `refresh` asks macOS to let the new one in: one administrator prompt
//! that removes the path and adds it again. A program the person blocked,
//! or never let in, stays as it was. The doctor's firewall check reads the
//! same file (`stale`).

use crate::supervisor::{Files, Ran, Runner};
use regex::Regex;
use std::sync::OnceLock;
use xenonet_os::nodepath::Style;

// A Mac's paths, whatever machine reads them (the doctor's tests run on
// Windows too).
const MAC: Style = Style::Posix;

/// macOS's application firewall's command.
pub const SOCKETFILTERFW: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";

/// The file, in the service's folder, naming the build the firewall was
/// last known to let in.
pub const RECORD: &str = "firewall";

/// What macOS shows above its password or Touch ID prompt.
pub const PROMPT: &str = "XenoNet was updated. Allow the new XenoNet Service through the macOS firewall so your other machines can reach this one.";

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a fixed pattern"))
}

/// What `--getglobalstate` says: its State, 0 off, 1 on, 2 on and blocking
/// every incoming connection. None when it doesn't say.
pub fn global_state(text: &str) -> Option<f64> {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"State\s*=\s*([0-9]+)").captures(text).and_then(|c| c[1].parse().ok())
}

/// The programs `--listapps` lists, each with whether it may accept
/// incoming connections: after `Total number of apps = N`, each is
/// `N : <path>`, and `(Allow incoming connections)` or `(Block incoming
/// connections)` after it. None when it isn't that.
pub fn listed(text: &str) -> Option<Vec<(String, bool)>> {
    static TOTAL: OnceLock<Regex> = OnceLock::new();
    static ENTRY: OnceLock<Regex> = OnceLock::new();
    static SAYS: OnceLock<Regex> = OnceLock::new();
    if !re(&TOTAL, r"Total number of apps\s*=\s*[0-9]+").is_match(text) {
        return None;
    }
    let says = re(&SAYS, r"\(\s*(Allow|Block) incoming connections\s*\)");
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let rest = re(&ENTRY, r"^\s*[0-9]+\s*:\s(.*)$").captures(line).map(|c| c[1].to_string());
        let (line, entry) = match rest {
            Some(rest) => (rest, true),
            None => (line.to_string(), false),
        };
        let verdict = says.captures(&line).map(|c| (c.get(0).map_or(0, |m| m.start()), &c[1] == "Allow"));
        if entry {
            name = Some(line[..verdict.map_or(line.len(), |(at, _)| at)].trim_end().to_string());
        }
        if let (Some(n), Some((_, allow))) = (&name, verdict) {
            out.push((n.clone(), allow));
            name = None;
        }
    }
    Some(out)
}

/// The service's folder (`<runtime>/components/service`) of the program
/// at `<it>/active/bin/xenonet`.
pub fn service_dir_of(exe: &str) -> String {
    MAC.dirname(&MAC.dirname(&MAC.dirname(exe)))
}

fn mark_of(files: &dyn Files, dir: &str) -> Option<String> {
    files.read(&MAC.join(&[dir, crate::install::ACTIVE, ".from"])).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn record_of(files: &dyn Files, dir: &str) -> Option<String> {
    files.read(&MAC.join(&[dir, RECORD])).map(|t| t.trim().to_string())
}

/// Before a switch replaces `active` in `dir`: with no record yet, the
/// build being replaced is the one the firewall knew, so it's kept as that.
pub fn keep_previous(dir: &str, files: &mut dyn Files) {
    if record_of(files, dir).is_some() {
        return;
    }
    if let Some(mark) = mark_of(files, dir) {
        let _ = files.write(&MAC.join(&[dir, RECORD]), &format!("{mark}\n"));
    }
}

/// Whether the firewall may still know an earlier build than the one in
/// `active`: the record names another. None when there's no record.
pub fn stale(dir: &str, files: &dyn Files) -> Option<bool> {
    stale_of(record_of(files, dir).as_deref(), mark_of(files, dir).as_deref())
}

/// `stale` from the record's text and active/.from's.
pub fn stale_of(record: Option<&str>, mark: Option<&str>) -> Option<bool> {
    let record = record?.trim();
    Some(mark.map(str::trim).is_some_and(|m| !m.is_empty() && m != record))
}

/// The files `stale_of` reads, for the service in `dir`: the record and
/// active/.from.
pub fn files_of(dir: &str) -> (String, String) {
    (MAC.join(&[dir, RECORD]), MAC.join(&[dir, crate::install::ACTIVE, ".from"]))
}

/// What `refresh` came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to do: not a Mac, the firewall off or blocking everything,
    /// `active` not let in by name, or no `active`.
    Skipped,
    /// The firewall already knows this build.
    Current,
    /// macOS let the new build in.
    Allowed,
    /// The prompt was declined, or couldn't be shown: what it said.
    Declined(String),
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The commands, run as administrator, that let `exe` in again.
pub fn allow_script(exe: &str) -> String {
    let p = sh_quote(exe);
    format!("F={SOCKETFILTERFW}; \"$F\" --remove {p}; \"$F\" --add {p} && \"$F\" --unblockapp {p}")
}

/// osascript's arguments that run `script` as administrator, after the
/// system's own prompt with `prompt` above it.
pub fn prompt_args<'a>(script: &'a str, prompt: &'a str) -> [&'a str; 8] {
    ["-e", "on run argv", "-e", "do shell script (item 1 of argv) with prompt (item 2 of argv) with administrator privileges", "-e", "end run", script, prompt]
}

fn said(run: &mut dyn Runner, args: &[&str]) -> Option<String> {
    let r: Ran = run.run(SOCKETFILTERFW, args);
    r.ok().then_some(r.out)
}

/// After the service in `dir` was switched, or as Desktop starts: when
/// the firewall lets `active` in by name but last knew another build, it
/// asks macOS to let this one in (`PROMPT`), and records it when macOS
/// did. With no record, the firewall's allow is taken as this build's.
pub fn refresh(dir: &str, platform: &str, files: &mut dyn Files, run: &mut dyn Runner) -> Outcome {
    if platform != "darwin" {
        return Outcome::Skipped;
    }
    let Some(mark) = mark_of(files, dir) else { return Outcome::Skipped };
    if said(run, &["--getglobalstate"]).as_deref().and_then(global_state) != Some(1.0) {
        return Outcome::Skipped;
    }
    let exe = MAC.join(&[dir, crate::install::ACTIVE, "bin", "xenonet"]);
    let apps = said(run, &["--listapps"]).as_deref().and_then(listed).unwrap_or_default();
    if !apps.iter().any(|(p, allow)| *p == exe && *allow) {
        return Outcome::Skipped;
    }
    let record = MAC.join(&[dir, RECORD]);
    match record_of(files, dir) {
        Some(r) if r != mark => {}
        Some(_) => return Outcome::Current,
        None => {
            let _ = files.write(&record, &format!("{mark}\n"));
            return Outcome::Current;
        }
    }
    let script = allow_script(&exe);
    let r = run.run("/usr/bin/osascript", &prompt_args(&script, PROMPT));
    if r.code.is_none() && r.err.is_empty() {
        return Outcome::Declined("no answer within 5 minutes".into());
    }
    if !r.ok() {
        return Outcome::Declined(r.said());
    }
    let _ = files.write(&record, &format!("{mark}\n"));
    Outcome::Allowed
}

/// The machine's own programs: the firewall's command for 20 s at most,
/// and the administrator prompt for five minutes, the time a person gets
/// to answer it.
pub struct Mac;

impl Runner for Mac {
    fn run(&mut self, program: &str, args: &[&str]) -> Ran {
        let ms = if program.ends_with("osascript") { 300_000 } else { 20_000 };
        crate::supervisor::run_program(program, args, &[], ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const DIR: &str = "/Users/ada/Library/Application Support/XenoNet/runtime/components/service";

    #[derive(Default)]
    struct Mem(HashMap<String, String>);

    impl Files for Mem {
        fn read(&self, file: &str) -> Option<String> {
            self.0.get(file).cloned()
        }
        fn write(&mut self, file: &str, text: &str) -> Result<(), String> {
            self.0.insert(file.into(), text.into());
            Ok(())
        }
        fn remove(&mut self, file: &str) -> Result<(), String> {
            self.0.remove(file);
            Ok(())
        }
    }

    struct Fake {
        state: &'static str,
        apps: String,
        answer: Option<i32>,
        calls: Vec<String>,
    }

    impl Runner for Fake {
        fn run(&mut self, program: &str, args: &[&str]) -> Ran {
            self.calls.push(format!("{program} {}", args.first().copied().unwrap_or_default()));
            let out = match args.first().copied() {
                Some("--getglobalstate") => format!("Firewall is enabled. (State = {})", self.state),
                Some("--listapps") => self.apps.clone(),
                _ => String::new(),
            };
            let code = if program.ends_with("osascript") { self.answer } else { Some(0) };
            Ran { code, out, err: if code == Some(1) { "User canceled. (-128)".into() } else { String::new() } }
        }
    }

    fn active() -> String {
        format!("{DIR}/active/bin/xenonet")
    }

    fn listing(allow: bool) -> String {
        let says = if allow { "Allow" } else { "Block" };
        format!("ALF: total number of apps = 1 \n\nTotal number of apps = 1 \n\n1 : {} \n \t ({says} incoming connections) \n", active())
    }

    fn mem(record: Option<&str>) -> Mem {
        let mut m = Mem::default();
        m.0.insert(format!("{DIR}/active/.from"), "0.8.4-bbb".into());
        if let Some(r) = record {
            m.0.insert(format!("{DIR}/firewall"), format!("{r}\n"));
        }
        m
    }

    fn fake(state: &'static str, allow: Option<bool>, answer: Option<i32>) -> Fake {
        Fake { state, apps: allow.map_or_else(|| "Total number of apps = 0 \n".into(), listing), answer, calls: vec![] }
    }

    #[test]
    fn a_new_build_the_firewall_let_in_by_name_is_asked_for_once_and_recorded() {
        let (mut files, mut run) = (mem(Some("0.8.3-aaa")), fake("1", Some(true), Some(0)));
        assert_eq!(stale(DIR, &files), Some(true));
        assert_eq!(refresh(DIR, "darwin", &mut files, &mut run), Outcome::Allowed);
        assert_eq!(run.calls.last().map(String::as_str), Some("/usr/bin/osascript -e"));
        assert_eq!(files.0[&format!("{DIR}/firewall")], "0.8.4-bbb\n");
        assert_eq!(stale(DIR, &files), Some(false));
        let mut again = fake("1", Some(true), Some(0));
        assert_eq!(refresh(DIR, "darwin", &mut files, &mut again), Outcome::Current);
        assert!(again.calls.iter().all(|c| !c.contains("osascript")));
    }

    #[test]
    fn a_declined_prompt_keeps_the_record_so_the_next_start_asks_again() {
        let (mut files, mut run) = (mem(Some("0.8.3-aaa")), fake("1", Some(true), Some(1)));
        assert_eq!(refresh(DIR, "darwin", &mut files, &mut run), Outcome::Declined("User canceled. (-128)".into()));
        assert_eq!(stale(DIR, &files), Some(true));
    }

    #[test]
    fn nothing_is_asked_off_a_mac_with_the_firewall_off_or_for_a_program_not_let_in() {
        for (platform, state, allow) in [("win32", "1", Some(true)), ("darwin", "0", Some(true)), ("darwin", "2", Some(true)), ("darwin", "1", Some(false)), ("darwin", "1", None)]
        {
            let (mut files, mut run) = (mem(Some("0.8.3-aaa")), fake(state, allow, Some(0)));
            assert_eq!(refresh(DIR, platform, &mut files, &mut run), Outcome::Skipped, "{platform} {state} {allow:?}");
            assert!(run.calls.iter().all(|c| !c.contains("osascript")));
        }
    }

    #[test]
    fn with_no_record_the_allow_is_taken_as_this_builds_and_a_switch_keeps_the_one_it_replaces() {
        let (mut files, mut run) = (mem(None), fake("1", Some(true), Some(0)));
        assert_eq!(stale(DIR, &files), None);
        assert_eq!(refresh(DIR, "darwin", &mut files, &mut run), Outcome::Current);
        assert_eq!(files.0[&format!("{DIR}/firewall")], "0.8.4-bbb\n");
        // A switch with no record yet keeps the build it replaces; one
        // with a record leaves it.
        let mut files = mem(None);
        keep_previous(DIR, &mut files);
        assert_eq!(files.0[&format!("{DIR}/firewall")], "0.8.4-bbb\n");
        let mut files = mem(Some("0.8.2-zzz"));
        keep_previous(DIR, &mut files);
        assert_eq!(files.0[&format!("{DIR}/firewall")], "0.8.2-zzz\n");
    }

    #[test]
    fn the_prompt_runs_the_three_commands_on_the_quoted_path() {
        let s = allow_script("/Users/o'neil/Library/Application Support/x/active/bin/xenonet");
        let p = "'/Users/o'\\''neil/Library/Application Support/x/active/bin/xenonet'";
        assert_eq!(s, format!("F={SOCKETFILTERFW}; \"$F\" --remove {p}; \"$F\" --add {p} && \"$F\" --unblockapp {p}"));
        assert_eq!(prompt_args(&s, PROMPT)[6], s);
        assert_eq!(service_dir_of(&active()), DIR);
    }
}
