//! xenonet cells: the cell every Claude Code run in a cell begins from
//! (docs/design/confinement.md, "A run in a cell"). `prepare` makes it, in
//! this process (it takes minutes, which isn't a request's), behind your
//! wall, which the local service tells you: and it's yours, since that
//! answer is refused from under an agent. It signs in to nothing.
//!
//! `runs`, `diff`, `apply` and `discard` are what a run brought back: the
//! service reads the run's record and does the work, and refuses all four
//! from under an agent. What the cell made (names, text) is shown escaped,
//! never raw.

use crate::args::Flags;
use crate::js::{on, t};
use crate::out::{c, json, print, write, Done, Fail};
use crate::reach::need;
use serde_json::{json, Value};
use xenonet_service::cells::unsafe_char;

pub const HELP: &str = include_str!("help/cells.txt");

fn wall(flags: &Flags) -> Result<Value, Fail> {
    need(flags)?.request("GET", "/api/cells", None, &[]).map_err(|r| Fail::new(r.message, 1))
}

fn show(v: &Value) {
    if !on(v, "supported") {
        print("Cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux.");
    } else if let Some(p) = v.get("prepared").filter(|p| !p.is_null()) {
        print(format!("{} The cell {} is prepared behind your wall, with {}.", c::green("✓"), t(p, "cell"), t(p, "version")));
    } else {
        print("No cell is prepared behind your wall yet. xenonet cells prepare makes one.");
    }
}

/// Text the cell made, as lines that can't act on this terminal: control
/// characters and invisible formatting ones (an escape sequence, a bidi
/// override) are shown as `\x1b` or `\u{202e}`, never sent as they are.
fn plain(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            c if (c as u32) < 0x80 && c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if unsafe_char(c) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// The run's id from what the person typed: the whole id, or the end or
/// start of one (the ids are long), which names exactly one run.
fn resolve(flags: &Flags, typed: Option<&String>) -> Result<String, Fail> {
    let Some(typed) = typed else { return Err(Fail::new("which run? xenonet cells runs lists them.", 2)) };
    let listed = need(flags)?.request("GET", "/api/cells/runs", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    let ids: Vec<String> = listed["runs"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect();
    if ids.iter().any(|i| i == typed) {
        return Ok(typed.clone());
    }
    let near: Vec<&String> = ids.iter().filter(|i| i.ends_with(typed.as_str()) || i.starts_with(typed.as_str()) || i.starts_with(&format!("cell_{typed}"))).collect();
    match near.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Fail::new(format!("no run is called {}. xenonet cells runs lists them.", plain(typed)), 1)),
        _ => Err(Fail::new(format!("{} names more than one run: use more of its id. xenonet cells runs lists them.", plain(typed)), 1)),
    }
}

fn runs_list(flags: &Flags) -> Done {
    let v = need(flags)?.request("GET", "/api/cells/runs", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        print("No run in a cell is kept. A start with confine cell makes one.");
        return Ok(0);
    }
    for r in &runs {
        let n = |k: &str| r["changes"][k].as_array().map_or(0, Vec::len);
        let state = match t(r, "state").as_str() {
            "finished" => c::green("finished"),
            "failed" => c::red("failed"),
            other => other.to_owned(),
        };
        let changes = if r["changes"].is_null() { String::new() } else { format!(" {} added, {} changed, {} removed", n("added"), n("changed"), n("removed")) };
        let applied = if r["applied"].is_null() { "" } else { " (applied)" };
        print(format!("{}  {state}{applied}{changes}", plain(&t(r, "id"))));
        print(format!("    {}", plain(&crate::out::clip(&t(r, "prompt").replace('\n', " "), 100))));
    }
    Ok(0)
}

fn diff(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    let v = need(flags)?.request("GET", &format!("/api/cells/runs/{id}/diff"), None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let files = v["files"].as_array().cloned().unwrap_or_default();
    if files.is_empty() {
        print("The run changed nothing.");
        return Ok(0);
    }
    for f in &files {
        print(c::bold(format!("{} {}", t(f, "kind"), plain(&t(f, "path")))));
        let text = plain(&t(f, "text"));
        write(&format!("{}{}", text, if text.ends_with('\n') { "" } else { "\n" }));
    }
    print(c::dim(format!("xenonet cells apply {id} writes it into your folder. The result is in {}.", plain(&t(&v, "result")))));
    Ok(0)
}

fn apply(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    let v = need(flags)?
        .request("POST", &format!("/api/cells/runs/{id}/apply"), Some(&json!({ "leaveHeldOut": flags.on("leave-held-out") })), &[])
        .map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(if on(&v, "done") { 0 } else { 1 });
    }
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    for p in list("wrote") {
        print(format!("{} wrote {}", c::green("✓"), plain(p.as_str().unwrap_or(""))));
    }
    for p in list("removed") {
        print(format!("{} removed {}", c::green("✓"), plain(p.as_str().unwrap_or(""))));
    }
    let refused = list("refused");
    for r in &refused {
        print(format!("{} refused {}: {}", c::red("✗"), plain(&t(r, "path")), plain(&t(r, "why"))));
    }
    let held = refused.iter().any(|r| on(r, "held"));
    let result = plain(&t(&v, "result"));
    if on(&v, "done") {
        if held {
            print(format!("Applied the rest. What was left out is still in {result}: copy it by hand if you want it."));
        }
        Ok(0)
    } else {
        print("Nothing was written to your folder.");
        if held {
            print(format!("The config files stay in {result} for you to copy by hand; with --leave-held-out the rest is applied and they are left there."));
        }
        Ok(1)
    }
}

fn discard(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    need(flags)?.request("POST", &format!("/api/cells/runs/{id}/discard"), Some(&json!({})), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if !flags.on("json") {
        print(format!("{} discarded {id}: its record and result are gone.", c::green("✓")));
    } else {
        json(&json!({ "ok": true, "id": id }));
    }
    Ok(0)
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    match args.first().map_or("status", String::as_str) {
        "runs" => runs_list(flags),
        "diff" => diff(flags, args),
        "apply" => apply(flags, args),
        "discard" => discard(flags, args),
        "status" => {
            let v = wall(flags)?;
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        "prepare" => {
            // Asked of the service first, which refuses it from under an agent.
            let v = wall(flags)?;
            if !on(&v, "supported") {
                return Err(Fail::new("cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux", 1));
            }
            if !flags.on("json") {
                print("Preparing the cell behind your wall: a new VM, its packages, and Claude Code. This takes a few minutes, and signs in to nothing.");
            }
            let made = xenonet_service::cells::prepare_for(&t(&v, "wall")).map_err(|why| Fail::new(why, 1))?;
            let v = serde_json::json!({ "wall": t(&v, "wall"), "supported": true, "prepared": made });
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        sub => Err(Fail::new(format!("no such: xenonet cells {sub}. xenonet cells --help says more."), 2)),
    }
}
