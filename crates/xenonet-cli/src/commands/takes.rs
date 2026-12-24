//! What each command takes: the words that come first after it, and its own
//! flags. The parser (args.rs) takes any flag, so `check` refuses one the
//! command doesn't have before the command acts, and the completion offers
//! what's here.

use crate::args::{camel, Flags};
use crate::out::Fail;
use serde_json::Value;

/// A command's own words and flags, the flags without their dashes.
#[derive(Default)]
pub struct Takes {
    pub words: &'static [&'static str],
    pub flags: &'static [&'static str],
}

/// Flags every command takes: which XenoNet, how it answers, and the go-ahead.
pub const GLOBAL: [&str; 9] = ["json", "dev", "demo", "port", "color", "yes", "help", "version", "launcher"];

/// Commands programs call by lines written long ago (the apps' settings) or
/// that come with this very binary's caller (Desktop, a supervisor), which
/// read what they know and leave the rest.
const LENIENT: [&str; 4] = ["hook", "mcp", "components", "console"];

/// What people type for a flag that has another name here.
const MEANT: [(&str, &str); 7] = [("folder", "in"), ("dir", "in"), ("cwd", "in"), ("machine", "on"), ("host", "on"), ("dryRun", "check"), ("output", "out")];

pub fn takes(command: &str) -> Takes {
    let (words, flags): (&[&str], &[&str]) = match command {
        "actor" => (
            &["list", "show", "observe", "register", "heartbeat", "status", "event", "targets", "inbox", "listen", "send", "leave", "remove", "wake"],
            &[
                "name",
                "slug",
                "capabilities",
                "heartbeat",
                "product",
                "token-file",
                "force",
                "presence",
                "status",
                "instance",
                "cwd",
                "pid",
                "target",
                "path",
                "count",
                "paths",
                "platform",
                "subject",
                "ref",
                "app",
                "add",
                "remove",
                "replace",
                "wait",
                "exec",
                "reply-to",
            ],
        ),
        "agents" => (&[], &["repo"]),
        "assistant" => (&["list", "audit", "revoke", "disable"], &["grant", "limit"]),
        "cells" => (&["status", "prepare", "check", "runs", "diff", "apply", "discard"], &["seen", "with-hidden", "leave-held-out"]),
        "completion" => (&["zsh", "bash"], &[]),
        "connect" => (&[], &["here"]),
        "decide" => (&["status", "key", "forget"], &[]),
        "diagnose" => (&[], &["ask", "app", "model", "out"]),
        "doctor" => (&[], &["only", "live"]),
        "drift" => (&[], &["all", "exit-code"]),
        "film" => (&[], &["instance", "keep", "names", "out", "seconds", "size", "theme", "tokens"]),
        "folders" => (&["list", "add", "remove"], &[]),
        "gateway" => (&["tunnels", "on", "off", "check", "repair", "address", "token", "revoke"], &["tunnel", "host", "name"]),
        "identity" => (&["rule", "check", "hook"], &["git", "push", "claude", "chatgpt", "mode", "clear"]),
        "install" => (&[], &["dir", "force"]),
        "intent" => (&["list", "make", "cancel"], &["on", "project", "app", "delegation", "arbiter", "network", "hours"]),
        "live" => (&["pause", "resume", "allow", "disallow", "grant", "revoke", "audit"], &["hours", "remote"]),
        "logs" => (&[], &["all", "code", "component", "errors", "since", "summary"]),
        "net" => (
            &["create", "join", "invite", "status", "hosts", "remove", "replace", "leave", "set", "share", "relay", "mailbox", "rekey", "approve"],
            &["network", "name", "host", "relay", "mdns", "at", "window", "force", "mine", "titles-only", "share-load", "start", "wake", "on", "approve", "op"],
        ),
        "refusals" => (&["list", "show", "export", "capture", "context", "scan"], &["all", "context", "out", "provider", "scrub", "since", "with-context"]),
        "root" => (&[], &["check", "reset"]),
        "runs" => (&["list", "stop", "limits", "status", "sign-in", "forget", "domains", "signs"], &["app", "api-key", "all", "minutes", "steps"]),
        "script" => (&["record", "run"], &["instance", "last", "clear", "hidden"]),
        "search" => (&[], &["limit"]),
        "service" => (&["start", "status", "stop", "install", "uninstall"], &["force"]),
        "start" => (&[], &["on", "in", "app", "mode", "network", "confine", "allow", "sandbox"]),
        "svc" => (&["publish", "unpublish", "list"], &["paths"]),
        "uninstall" => (&[], &["dir"]),
        "update" => (&["service", "tools", "all"], &["check"]),
        _ => (&[], &[]),
    };
    Takes { words, flags }
}

/// Said when a command's first word isn't one of its own.
pub fn unknown_word(command: &str, word: &str) -> Fail {
    let words: Vec<String> = takes(command).words.iter().map(ToString::to_string).collect();
    Fail::new(format!("xenonet {command} doesn't know {word}: {}", super::words::listed(&words, "or")), 2)
}

/// Refuses a flag the command doesn't have: ignored, `xenonet update all
/// --dry-run` would install.
pub fn check(command: &str, flags: &Flags) -> Result<(), Fail> {
    if LENIENT.contains(&command) {
        return Ok(());
    }
    let own = takes(command).flags;
    let known = || own.iter().chain(&GLOBAL);
    let Some((key, value)) = flags.0.iter().find(|(k, _)| !known().any(|f| camel(f) == **k)) else { return Ok(()) };
    // As it was typed: --no-<name> is stored as the name, false.
    let typed = format!("--{}{}", if *value == Value::Bool(false) { "no-" } else { "" }, kebab(key));
    let meant = MEANT.iter().find(|(said, f)| said == key && own.contains(f)).map(|(_, f)| *f);
    let near = || known().map(|f| (distance(&kebab(key), f), *f)).filter(|(d, f)| *d <= 2 && *d < f.len()).min().map(|(_, f)| f);
    let hint = meant.or_else(near).map_or_else(String::new, |f| format!(" Did you mean --{f}?"));
    Err(Fail::new(format!("xenonet {command} has no {typed}.{hint} xenonet {command} --help lists what it takes."), 2))
}

fn kebab(key: &str) -> String {
    key.chars().fold(String::new(), |mut out, c| {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
        out
    })
}

/// How many letters to add, drop or change to make `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = i;
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = before + usize::from(x != *y);
            before = row[j + 1];
            row[j + 1] = change.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::parse;
    use crate::commands::{find, help, COMMANDS};

    fn said(line: &str) -> Option<(i32, String)> {
        let parsed = parse(&line.split(' ').map(str::to_owned).collect::<Vec<_>>());
        check(&parsed.rest[0], &parsed.flags).err().map(|f| (f.code, f.message))
    }

    #[test]
    fn a_flag_the_command_doesnt_have_is_refused_with_the_one_meant() {
        let why = |line: &str| {
            let (code, message) = said(line).expect(line);
            assert_eq!(code, 2, "{line}");
            message
        };
        assert_eq!(why("update all --dry-run"), "xenonet update has no --dry-run. Did you mean --check? xenonet update --help lists what it takes.");
        assert!(why("doctor --jsn").contains("Did you mean --json?"));
        assert!(why("disconnect --forse").starts_with("xenonet disconnect has no --forse. xenonet"), "nothing near it to name");
        assert!(why("start --folder ~/work/atlas").contains("no --folder. Did you mean --in?"));
        assert!(why("net leave --no-forced").contains("no --no-forced. Did you mean --force?"));
        assert!(why("cells apply x --with-hiden").contains("--with-hidden?"));
    }

    #[test]
    fn what_a_command_has_passes_however_its_written() {
        for line in [
            "update --check --yes",
            "doctor --only=service --json --no-color",
            "net set --no-titles-only --mdns off --network home",
            "start --no-sandbox --on desk -- --folder",
            "status --port 47842",
            "identity check --push origin https://github.com/acme/atlas.git",
            // Lines the apps' settings already have, and a newer Desktop's.
            "hook claude --via plugin",
            "mcp --fixture x",
            "components ready --soon",
        ] {
            assert_eq!(said(line), None, "{line}");
        }
    }

    /// Flags a command's help names that are another program's or another
    /// command's.
    const OTHERS: [(&str, &str); 4] = [("identity", "no-verify"), ("identity", "disallowed"), ("live", "live"), ("start", "start")];
    /// Flags a command takes only to say where it's done now.
    const UNSAID: [(&str, &str); 1] = [("svc", "paths")];

    #[test]
    fn each_commands_flags_are_the_ones_its_help_names() {
        for c in COMMANDS.iter().filter(|c| !LENIENT.contains(&c.name)) {
            let text = format!("{} {}", c.args().unwrap_or_default(), help(c.name));
            let named: Vec<String> = text
                .match_indices("--")
                .map(|(at, _)| text[at + 2..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect::<String>())
                .filter(|f| !f.is_empty())
                .collect();
            let own = takes(c.name).flags;
            let bare = |f: &str| f.strip_prefix("no-").unwrap_or(f).to_string();
            for f in &named {
                let known = own.iter().chain(&GLOBAL).any(|k| k == f || *k == bare(f)) || OTHERS.contains(&(c.name, f));
                assert!(known, "xenonet {} --help names --{f}, which it would refuse", c.name);
            }
            for f in own {
                assert!(named.iter().any(|n| bare(n) == *f) || UNSAID.contains(&(c.name, f)), "xenonet {} --help doesn't name --{f}", c.name);
            }
        }
    }

    // A flag the code looks up and the list lacks would be refused before
    // the code could read it.
    #[test]
    fn each_flag_a_commands_code_reads_is_one_it_takes() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands");
        let mut read = 0;
        for c in COMMANDS.iter().filter(|c| !LENIENT.contains(&c.name)) {
            let code = std::fs::read_to_string(src.join(format!("{}.rs", c.name))).unwrap();
            let code = code.split("#[cfg(test)]").next().unwrap_or_default();
            for get in ["on", "is_true", "is_false", "has", "get", "str", "text", "number", "list"] {
                for rest in code.split(&format!("flags.{get}(\"")).skip(1) {
                    let key = rest.split('"').next().unwrap_or_default();
                    let known = takes(c.name).flags.iter().chain(&GLOBAL).any(|f| camel(f) == key);
                    assert!(known, "xenonet {} reads --{}, which it would refuse", c.name, kebab(key));
                    read += 1;
                }
            }
        }
        assert!(read > 100, "the lookups were found: {read}");
    }

    // Each word is one the command's code knows, and the ones its usage
    // lists.
    #[test]
    fn each_commands_words_are_the_ones_it_knows() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands");
        for c in COMMANDS {
            let words = takes(c.name).words;
            let code = std::fs::read_to_string(src.join(format!("{}.rs", c.name))).unwrap();
            let code = code.split("#[cfg(test)]").next().unwrap_or_default();
            for w in words {
                assert!(code.contains(&format!("\"{w}\"")), "xenonet {} {w} is offered, and its code doesn't know it", c.name);
            }
            let usage = find(c.name).and_then(super::super::Command::args).unwrap_or_default();
            let listed = usage.trim_start_matches(['[', '<']).split([']', '>']).next().unwrap_or_default().to_string();
            if !words.is_empty() && !listed.contains('…') {
                assert_eq!(listed.split('|').collect::<Vec<_>>(), words, "xenonet {}'s usage", c.name);
            }
        }
    }
}
