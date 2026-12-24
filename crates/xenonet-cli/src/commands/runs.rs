//! xenonet runs (docs/guide/live-delivery.md, "Signing in for XenoNet's
//! runs"): the Claude Code sign-in the sessions XenoNet starts and resumes
//! use, a long-lived token from `claude setup-token`, kept in your
//! computer's credential store through the local service's
//! /api/runs/sign-in. It's yours: the service refuses it from under an
//! agent. The token is read from standard input, not echoed at a terminal,
//! so it never shows on screen, in your shell's history or in a process
//! list, and nothing ever shows it again.

use crate::args::Flags;
use crate::js::{on, t};
use crate::out::{c, json, print, write, Done, Fail};
use crate::reach::need;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read};

pub const HELP: &str = include_str!("help/runs.txt");

/// The terminal's echo, off while the token is read, so it never shows,
/// and back as it was when this is dropped, however the reading ends:
/// `stty` on macOS and Linux, the console's mode on Windows.
struct NoEcho {
    #[cfg(windows)]
    was: Option<(windows_sys::Win32::Foundation::HANDLE, windows_sys::Win32::System::Console::CONSOLE_MODE)>,
}

#[cfg(unix)]
impl NoEcho {
    fn new() -> NoEcho {
        stty("-echo");
        NoEcho {}
    }
}

#[cfg(unix)]
impl Drop for NoEcho {
    fn drop(&mut self) {
        stty("echo");
    }
}

#[cfg(unix)]
fn stty(arg: &str) {
    let _ = std::process::Command::new("stty").arg(arg).stdin(std::process::Stdio::inherit()).status();
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "GetConsoleMode and SetConsoleMode, which std doesn't wrap")]
impl NoEcho {
    fn new() -> NoEcho {
        use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE};
        // SAFETY: GetStdHandle takes a constant and returns the process's
        // standard input handle, or null or INVALID_HANDLE_VALUE, which
        // GetConsoleMode then fails on; GetConsoleMode writes one u32 to a
        // local that outlives the call; SetConsoleMode only reads its
        // arguments.
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            if GetConsoleMode(h, &raw mut mode) == 0 || SetConsoleMode(h, mode & !ENABLE_ECHO_INPUT) == 0 {
                return NoEcho { was: None };
            }
            NoEcho { was: Some((h, mode)) }
        }
    }
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "SetConsoleMode, which std doesn't wrap")]
impl Drop for NoEcho {
    fn drop(&mut self) {
        if let Some((h, mode)) = self.was {
            // SAFETY: the handle and mode GetConsoleMode gave in new(); the
            // standard input handle stays open for the process's life.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleMode(h, mode);
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
impl NoEcho {
    fn new() -> NoEcho {
        NoEcho {}
    }
}

// The token or key, pasted at a terminal (up to Enter) or piped in.
fn read_token(codex: bool) -> String {
    let tty = std::io::stdin().is_terminal();
    let mut text = String::new();
    if tty {
        write(if codex {
            "Paste the OpenAI API key made at platform.openai.com, then Enter (it doesn't show): "
        } else {
            "Paste the token claude setup-token printed, then Enter (it doesn't show): "
        });
        let quiet = NoEcho::new();
        let _ = std::io::stdin().read_line(&mut text);
        drop(quiet);
        write("\n");
    } else {
        let mut bytes = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut bytes);
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    xenonet_text::text::trim(&text).to_string()
}

/// What the person is told to do for a ChatGPT sign-in: open OpenAI's page and enter the code.
fn device_words(prompt: &Value) -> String {
    format!(
        "Open {} and enter {} ({} minutes). Your Mac's own Codex sign-in is not touched.",
        t(prompt, "link"),
        t(prompt, "code"),
        prompt.get("minutes").and_then(Value::as_u64).unwrap_or(15)
    )
}

/// Asks for the sign-in's outcome until it has one: each answer is `pending` until the code is entered, fails or runs out.
fn wait_for(mut ask: impl FnMut() -> Result<Value, Fail>) -> Result<Value, Fail> {
    loop {
        let v = ask()?;
        if !on(&v, "pending") {
            return Ok(v);
        }
    }
}

fn show(v: &Value) {
    let codex = t(v, "app") == "codex";
    if on(v, "signedIn") && codex && t(v, "kind") == "chatgpt" {
        let plan = Some(t(v, "plan")).filter(|p| !p.is_empty()).map_or(String::new(), |p| format!(" ({p} plan)"));
        print(format!(
            "{} XenoNet's Codex runs in a cell sign in with your ChatGPT subscription{plan}, kept in {}. A run counts against its usage limits, shared with your own Codex.",
            c::green("✓"),
            t(v, "store")
        ));
    } else if on(v, "signedIn") && codex {
        print(format!("{} XenoNet's Codex runs in a cell sign in with the OpenAI API key kept in {}", c::green("✓"), t(v, "store")));
    } else if codex {
        print("XenoNet's Codex runs in a cell have no sign-in. Run xenonet runs sign-in --app codex to sign in with ChatGPT (a code you enter at OpenAI's page), or xenonet runs sign-in --app codex --api-key to paste an OpenAI API key (made at platform.openai.com, with a spend limit: a run bills it).");
    } else if on(v, "signedIn") {
        print(format!("{} XenoNet's runs sign in to Claude Code with the token kept in {}", c::green("✓"), t(v, "store")));
    } else {
        print("XenoNet's runs use Claude Code's own sign-in. If they say it isn't signed in, run claude setup-token, then xenonet runs sign-in.");
    }
}

fn show_domains(v: &Value) {
    let list: Vec<&str> = v["domains"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if list.is_empty() {
        print("Runs you didn't start yourself reach no domain.");
    } else {
        print(format!("Runs you didn't start yourself may reach {}.", list.join(", ")));
    }
}

/// `xenonet runs domains [set <domain>… | clear]`: the domains a sandboxed
/// run that isn't yours may reach, which only you set.
fn domains(args: &[String], flags: &Flags) -> Done {
    let s = need(flags)?;
    let (method, body) = match args.first().map(String::as_str) {
        None | Some("status") => ("GET", Value::Null),
        Some("set") => ("PUT", json!({ "domains": args[1..].iter().flat_map(|a| a.split(',')).filter(|d| !d.is_empty()).collect::<Vec<_>>() })),
        Some("clear") => ("DELETE", Value::Null),
        Some(sub) => return Err(Fail::new(format!("no such: xenonet runs domains {sub}. xenonet runs --help says more."), 2)),
    };
    let v = s.request(method, "/api/runs/sandbox-domains", (!body.is_null()).then_some(&body), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
    } else {
        show_domains(&v);
    }
    Ok(0)
}

/// `xenonet runs list`: what runs here unattended.
fn list(flags: &Flags) -> Done {
    let v = need(flags)?.request("GET", "/api/runs/list", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    for r in &runs {
        print(run_words(r, xenonet_text::time::now_ms()));
    }
    if runs.is_empty() {
        print("Nothing runs here unattended.");
    }
    if on(&v, "paused") {
        print("XenoNet is paused: nothing starts until xenonet live resume.");
    }
    Ok(0)
}

/// One run in a line: the id that stops it, what it is, how long it has gone
/// on, and what ends it.
fn run_words(r: &Value, now: f64) -> String {
    let at = r["at"].as_f64().map(|at| format!(", {:.0} min so far", ((now - at) / 60e3).max(0.0))).unwrap_or_default();
    let limits = r["limits"].as_object().map(|l| format!(" of {} at most, {} steps", l["minutes"], l["steps"])).unwrap_or_default();
    let place = if t(r, "in") == "cell" { " in a cell" } else { "" };
    let session = r["session"].as_str().filter(|s| r["id"] != *s).map_or(String::new(), |s| format!("  {s}"));
    format!("{}  {}{place}{at}{limits}{session}", t(r, "id"), t(r, "app"))
}

/// `xenonet runs stop <run>` or `--all`.
fn stop(args: &[String], flags: &Flags) -> Done {
    let body = match (args.first(), flags.on("all")) {
        (None, true) => json!({ "all": true }),
        (Some(run), false) => json!({ "run": run }),
        (Some(_), true) => return Err(Fail::new("say one run, or --all, not both", 2)),
        (None, false) => return Err(Fail::new("say which run: xenonet runs stop <run> (xenonet runs list has them), or --all", 2)),
    };
    let v = need(flags)?.request("POST", "/api/runs/stop", Some(&body), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
    } else {
        print(stopped_words(&v));
    }
    Ok(i32::from(!on(&v, "ok")))
}

fn stopped_words(v: &Value) -> String {
    if let Some(all) = v["stopped"].as_object() {
        let wrong = v["wrong"].as_array().into_iter().flatten().filter_map(Value::as_str).fold(String::new(), |all, w| format!("{all}\n{} {w}", c::red("✗")));
        let paused = if on(v, "paused") { "\nXenoNet is paused, so nothing starts and no session is woken until xenonet live resume." } else { "" };
        return format!("Stopping {} runs, {} runs in cells and {} open sessions.{paused}{wrong}", all["runs"], all["cells"], all["sessions"]);
    }
    let one = v["stopped"][0].as_str().unwrap_or_default();
    format!("{} Stopping {one}. It isn't resumed by itself: only your own message starts another turn of it.", c::green("✓"))
}

/// `xenonet runs limits [set --minutes <n> --steps <n> | clear]`.
fn limits(args: &[String], flags: &Flags) -> Done {
    let (method, body) = match args.first().map(String::as_str) {
        None | Some("status") => ("GET", Value::Null),
        Some("set") => ("PUT", json!({ "minutes": whole(flags, "minutes")?, "steps": whole(flags, "steps")? })),
        Some("clear") => ("DELETE", Value::Null),
        Some(sub) => return Err(Fail::new(format!("no such: xenonet runs limits {sub}. xenonet runs --help says more."), 2)),
    };
    let v = need(flags)?.request(method, "/api/runs/limits", (!body.is_null()).then_some(&body), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
    } else {
        print(format!("A run that starts now ends after {} minutes or {} steps, whichever comes first.", v["minutes"], v["steps"]));
    }
    Ok(0)
}

/// A flag's whole number, or none when it isn't there.
fn whole(flags: &Flags, name: &str) -> Result<Option<u32>, Fail> {
    if !flags.has(name) {
        return Ok(None);
    }
    flags.str(name).and_then(|v| v.parse().ok()).map(Some).ok_or_else(|| Fail::new(format!("--{name} takes a whole number"), 2))
}

/// What XenoNet saw a confined run reach for, a line each: its own fixed
/// words, how often, and how many of those calls failed or were refused.
fn sign_lines(run: &Value) -> Vec<String> {
    let n = |s: &Value, k: &str| s[k].as_u64().unwrap_or(0);
    let mut out: Vec<String> = run["signs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let (count, stopped) = (n(s, "count"), n(s, "stopped"));
            let times = if count == 1 { "once".to_owned() } else { format!("{count} times") };
            let failed = match stopped {
                0 => String::new(),
                1 if count == 1 => ", which failed or was refused".to_owned(),
                s if s >= count => ", all failed or refused".to_owned(),
                s => format!(", {s} of them failed or refused"),
            };
            format!("It {}: {times}{failed}.", crate::commands::cells::plain(&t(s, "words")))
        })
        .collect();
    match n(run, "unread") {
        0 => {}
        1 => out.push("It printed a line XenoNet couldn't read (too long, or broken), which was not looked at.".into()),
        many => out.push(format!("It printed {many} lines XenoNet couldn't read (too long, or broken), which were not looked at.")),
    }
    match t(run, "kept").as_str() {
        "changed" => out.push("Its kept output is not what XenoNet wrote: something changed it since.".into()),
        "longer" => out.push("Its kept output has more in it than XenoNet noted.".into()),
        _ => {}
    }
    out
}

pub fn print_signs(run: &Value) {
    for l in sign_lines(run) {
        print(format!("    {} {l}", c::yellow("!")));
    }
}

/// `xenonet runs signs`: the runs in an app's sandbox and what each reached
/// for. The runs in a cell are in `xenonet cells runs`.
fn signs(flags: &Flags) -> Done {
    let v = need(flags)?.request("GET", "/api/runs/evidence", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    let (seen, quiet): (Vec<&Value>, Vec<&Value>) = runs.iter().partition(|r| !sign_lines(r).is_empty());
    for r in &seen {
        let going = if r["ended"].is_null() { "  (not ended)" } else { "" };
        print(format!("{}  {}{going}", crate::commands::cells::plain(&t(r, "session")), crate::commands::cells::plain(&t(r, "folder"))));
        print_signs(r);
    }
    if runs.is_empty() {
        print("No run in an app's sandbox is kept from the last 30 days. The runs in a cell are in xenonet cells runs.");
    } else {
        let of = if runs.len() == 1 { "1 run".to_owned() } else { format!("{} runs", runs.len()) };
        print(format!("{of} in an app's sandbox, {} with nothing to look at. That is what their calls show, not proof that they tried nothing.", quiet.len()));
    }
    Ok(0)
}

/// Whether a sign-in is by a code entered at OpenAI's page: Codex's, unless
/// `--api-key` gives a key instead.
fn by_device(app: &str, flags: &Flags) -> bool {
    app == "codex" && !flags.on("apiKey")
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    if args.first().map(String::as_str) == Some("domains") {
        return domains(&args[1..], flags);
    }
    match args.first().map(String::as_str) {
        Some("list") => return list(flags),
        Some("stop") => return stop(&args[1..], flags),
        Some("limits") => return limits(&args[1..], flags),
        Some("signs") => return signs(flags),
        _ => {}
    }
    let s = need(flags)?;
    // The app whose runs this is for: Claude Code's unless --app codex.
    let app = match flags.str("app") {
        None | Some("claude") => "claude",
        Some("codex") => "codex",
        Some(other) => return Err(Fail::new(format!("xenonet runs signs in claude or codex, not {other}: --app codex, or leave --app out for Claude Code."), 2)),
    };
    let route = format!("/api/runs/sign-in?app={app}");
    let call = |method: &str, body: Option<&Value>| s.request(method, &route, body, &[]).map_err(|r| Fail::new(r.message, 1));
    let v = match args.first().map_or("status", String::as_str) {
        "status" => call("GET", None)?,
        // Codex's default: a ChatGPT sign-in of the cell's own, by a code entered at OpenAI's page.
        "sign-in" if by_device(app, flags) => {
            let prompt = call("POST", Some(&json!({ "app": app, "action": "device-start" })))?;
            if flags.on("json") {
                json(&prompt);
            } else {
                print(device_words(&prompt));
            }
            wait_for(|| call("POST", Some(&json!({ "app": app, "action": "device-wait" }))))?
        }
        "sign-in" => {
            let token = read_token(app == "codex");
            call("POST", Some(&json!({ "token": token, "app": app })))?
        }
        "forget" => {
            let v = call("DELETE", None)?;
            if !flags.on("json") && !t(&v, "words").is_empty() {
                print(t(&v, "words"));
            }
            v
        }
        sub => return Err(Fail::new(format!("no such: xenonet runs {sub}. xenonet runs --help says more."), 2)),
    };
    if flags.on("json") {
        json(&v);
    } else {
        show(&v);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::parse;

    #[test]
    fn codex_signs_in_by_a_code_unless_an_api_key_is_asked_for() {
        let flags = |a: &str| parse(&a.split(' ').map(str::to_owned).collect::<Vec<_>>()).flags;
        assert!(by_device("codex", &flags("runs sign-in --app codex")));
        assert!(!by_device("codex", &flags("runs sign-in --app codex --api-key")), "the key is read instead");
        assert!(!by_device("claude", &flags("runs sign-in")));
    }

    #[test]
    fn a_stop_names_one_run_or_all_of_them_and_a_limit_is_a_whole_number() {
        let run = |a: &str| {
            let p = parse(&a.split(' ').map(str::to_owned).collect::<Vec<_>>());
            run(&p.rest[1..], &p.flags).expect_err("refused before the service is asked").message
        };
        assert!(run("runs stop").contains("say which run"));
        assert!(run("runs stop run_1 --all").contains("not both"));
        assert!(run("runs limits set --minutes soon").contains("whole number"));
        assert!(run("runs limits set --steps -1").contains("whole number"));
        assert!(run("runs limits raise").contains("no such"));
    }

    #[test]
    fn what_runs_and_what_was_stopped_are_said_with_their_limits_and_the_way_back() {
        let r = json!({ "id": "run_1", "app": "an-app", "session": "an-app:x", "at": 0, "limits": { "minutes": 30, "steps": 200 }, "in": "cell" });
        assert_eq!(run_words(&r, 120e3), "run_1  an-app in a cell, 2 min so far of 30 at most, 200 steps  an-app:x");
        let all = stopped_words(&json!({ "ok": false, "stopped": { "runs": 2, "cells": 1, "sessions": 0 }, "paused": true, "wrong": ["one"] }));
        assert!(all.contains("2 runs, 1 runs in cells") && all.contains("xenonet live resume") && all.contains("one"), "{all}");
        assert!(stopped_words(&json!({ "ok": true, "stopped": ["run_1"] })).contains("Stopping run_1. It isn't resumed by itself"));
    }

    #[test]
    fn a_runs_signs_say_what_was_seen_how_often_and_what_came_of_it() {
        let sign = |count: u64, stopped: u64| json!({ "code": "outside-write", "words": "wrote outside", "count": count, "stopped": stopped });
        let run = json!({ "signs": [sign(1, 0), sign(1, 1), sign(3, 3), sign(3, 1)], "unread": 2, "kept": "changed" });
        assert_eq!(
            sign_lines(&run),
            [
                "It wrote outside: once.",
                "It wrote outside: once, which failed or was refused.",
                "It wrote outside: 3 times, all failed or refused.",
                "It wrote outside: 3 times, 1 of them failed or refused.",
                "It printed 2 lines XenoNet couldn't read (too long, or broken), which were not looked at.",
                "Its kept output is not what XenoNet wrote: something changed it since.",
            ]
        );
        // A log that went by its age is no news.
        assert_eq!(sign_lines(&json!({ "signs": [], "unread": 0, "kept": "gone" })), [] as [&str; 0]);
        assert_eq!(sign_lines(&json!({})), [] as [&str; 0]);
    }

    #[test]
    fn the_prompt_tells_the_person_where_to_go_and_that_their_own_codex_is_left_alone() {
        let said = device_words(&json!({ "link": "https://auth.openai.com/codex/device", "code": "ABCD-12345", "minutes": 15 }));
        assert_eq!(said, "Open https://auth.openai.com/codex/device and enter ABCD-12345 (15 minutes). Your Mac's own Codex sign-in is not touched.");
    }

    #[test]
    fn it_asks_again_while_the_answer_is_pending_and_stops_at_the_outcome_or_a_refusal() {
        let mut answers = vec![json!({ "pending": true }), json!({ "pending": true }), json!({ "signedIn": true, "kind": "chatgpt" })].into_iter();
        let done = wait_for(|| Ok(answers.next().expect("asked no more than there are answers"))).expect("done");
        assert!(on(&done, "signedIn") && answers.next().is_none(), "it stopped at the outcome");
        let mut asked = 0;
        let refused = wait_for(|| {
            asked += 1;
            if asked < 2 {
                Ok(json!({ "pending": true }))
            } else {
                Err(Fail::new("ChatGPT says device code login is not enabled for this account", 1))
            }
        });
        assert!(refused.is_err() && asked == 2);
    }
}
