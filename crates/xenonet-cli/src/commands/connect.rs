//! xenonet connect (cli/commands/connect.js): adds XenoNet to Claude Code's,
//! Codex's and Grok Build's settings, so their sessions can see and message
//! each other
//! (core/engine/connect.js, through the running XenoNet, which knows how
//! its agents' tools should run). It shows what will change and asks
//! first.

use crate::args::Flags;
use crate::cores;
use crate::js::{list, str, t};
use crate::out::{c, json, print, Done, Fail};
use crate::prompt::confirm;
use crate::reach::{candidates, need};
use serde_json::{json, Value};
use xenonet_api::client::name_of;

pub const HELP: &str = include_str!("help/connect.txt");

/// How each change shows: its mark, color and what happens to it.
fn look(ch: &Value) -> (&'static str, &'static str, String) {
    if let Some(command) = str(ch, "needs") {
        return ("·", "gray", format!("needs the {command} command"));
    }
    match t(ch, "state").as_str() {
        "present" => ("✓", "green", "already in place".into()),
        "missing" => ("+", "yellow", "to add".into()),
        "different" => ("~", "yellow", "to update".into()),
        "remove" => ("-", "red", "to take out".into()),
        s => ("?", "gray", s.into()),
    }
}

/// What a preview shows of the apps named: each app's own folder, then
/// the folders you named for it, whose names say which.
pub fn parts<'a>(preview: &'a Value, apps: &[&str]) -> Vec<&'a Value> {
    let named = |x: &&Value| str(x, "app").is_some_and(|app| apps.contains(&app));
    let roots = list(preview, "roots").iter().filter_map(|r| r.get("entry"));
    list(preview, "apps").iter().filter(named).flat_map(|a| std::iter::once(a).chain(roots.clone().filter(move |r| str(r, "app") == str(a, "app")))).collect()
}

/// The changes to show, a part at a time.
pub fn render(parts: &[&Value]) {
    for a in parts {
        print(c::bold(t(a, "name")));
        for ch in list(a, "changes") {
            let (mark, color, say) = look(ch);
            print(format!("  {} {} {}", c::named(color, mark), t(ch, "what"), c::dim(format!("({say})"))));
            print(c::dim(format!("      {}", t(ch, "where"))));
            print(c::dim(format!("      {}", t(ch, "detail"))));
        }
        for b in list(a, "broken") {
            print(format!("  {} {}", c::red("✗"), crate::js::text(Some(b))));
        }
        for n in list(a, "notes") {
            print(c::dim(format!("  {}", crate::js::text(Some(n)))));
        }
        print("");
    }
}

/// Names as a sentence lists them: "A, B and C".
fn and_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// The apps to connect: the ones named, or every one that's here, as the
/// preview says.
fn chosen<'a>(named: &[&'a str], preview: &Value) -> Vec<&'a str> {
    if !named.is_empty() {
        return named.to_vec();
    }
    connected().into_iter().filter(|id| list(preview, "apps").iter().find(|a| str(a, "app") == Some(id)).is_none_or(|a| a.get("installed") != Some(&Value::Bool(false)))).collect()
}

/// Whether a change is still to be made, and can be: one that needs a
/// command that isn't here (`needs`) can't.
fn undone(ch: &Value) -> bool {
    str(ch, "state") != Some("present") && str(ch, "needs").is_none()
}

/// The parts of a preview that something's to be done for.
fn todo<'a>(preview: &'a Value, apps: &[&str]) -> Vec<&'a Value> {
    parts(preview, apps).into_iter().filter(|a| list(a, "changes").iter().any(undone) || !list(a, "broken").is_empty()).collect()
}

/// The apps parts are of, each once: an app's folders connect with it.
pub fn apps_of(parts: &[&Value]) -> Vec<String> {
    let mut out: Vec<String> = parts.iter().map(|a| t(a, "app")).collect();
    out.dedup();
    out
}

fn names(apps: &[&Value]) -> String {
    and_list(&apps.iter().map(|a| t(a, "name")).collect::<Vec<_>>())
}

/// What's left undone after connecting: `"<app>: <what>"` for each change
/// that isn't in place.
fn left(after: &Value, apps: &[&str]) -> Vec<String> {
    parts(after, apps).into_iter().flat_map(|a| list(a, "changes").iter().filter(|ch| undone(ch)).map(move |ch| format!("{}: {}", t(a, "name"), t(ch, "what")))).collect()
}

/// Said when no app was named and none is here.
fn none_here() -> i32 {
    let names = super::words::names("connect");
    print(format!("connect works with {}, and none of them is on this computer yet.", and_list(&names)));
    print(c::dim("Install one, then run xenonet connect again."));
    0
}

/// What createConnect is given for this computer's own settings: the
/// port, and the xenonet binary XenoNet's hooks and MCP servers run:
/// installed XenoNet's launcher, which never moves, else this binary
/// (cores::xenonet_bin).
pub fn local_options(port: f64) -> Value {
    json!({ "port": xenonet_text::json::number(port), "bin": cores::xenonet_bin() })
}

// The XenoNet on that port runs elsewhere, so it can't write this
// computer's settings: they're written here, as disconnect writes them
// with no XenoNet running, with this computer's launcher and that
// XenoNet's port.
fn here(named: &[&str], flags: &Flags) -> Done {
    if !flags.on("port") {
        return Err(Fail::new("--here needs --port: the port the other XenoNet answers on here", 2));
    }
    let port = candidates(flags)[0];
    let opts = local_options(port);
    let preview = cores::connect_preview(&opts)?;
    if flags.on("json") {
        json(&preview);
        return Ok(0);
    }
    let apps = &chosen(named, &preview);
    if apps.is_empty() {
        return Ok(none_here());
    }
    let todo = todo(&preview, apps);
    let who = format!("the XenoNet on port {}", xenonet_text::json::number_string(port));
    render(&parts(&preview, apps));
    if todo.is_empty() {
        print(c::green(format!("Already connected to {who}.")));
        return Ok(0);
    }
    if !confirm(&format!("Connect {} here to {who}?", names(&todo)), flags)? {
        print(c::dim("Nothing changed."));
        return Ok(0);
    }
    let after = cores::connect_apply(&opts, &apps_of(&todo))?;
    let left = left(&after, apps);
    if !left.is_empty() {
        return Err(Fail::new(format!("some changes didn't take: {}. xenonet doctor says more.", left.join("; ")), 1));
    }
    print(format!("{} Connected {} to {who}. While nothing answers there, its hooks stay out of the way.", c::green("✓"), names(&todo)));
    Ok(0)
}

/// The apps connect goes through, as the app registry has them.
pub fn connected() -> Vec<&'static str> {
    xenonet_adapter::apps::with("connect").map(|a| a.id.as_str()).collect()
}

/// The plugin's state in Hermes Agent, as --json has it.
pub fn hermes_state(st: &xenonet_hermes::plugin::State, home: &str) -> Value {
    json!({ "dir": xenonet_os::paths::tilde(&st.dir.display().to_string(), home), "installed": st.installed, "current": st.current, "enabled": st.enabled, "token": st.token })
}

/// The apps the words name, by their ids, or why `command` can't take them:
/// one misspelt never stands for every app.
pub fn asked<'a>(command: &str, words: &'a [String]) -> Result<Vec<&'a str>, Fail> {
    let all = connected();
    let named: Vec<&str> = words.iter().map(|n| if n == "claude-code" { "claude" } else { n.as_str() }).collect();
    let bad: Vec<&str> = named.iter().copied().filter(|a| !all.contains(a)).collect();
    if bad.is_empty() {
        return Ok(named);
    }
    let all: Vec<String> = all.iter().map(|a| (*a).to_string()).collect();
    Err(Fail::new(format!("{command} works with {}, not {}", and_list(&all), bad.join(", ")), 2))
}

/// XenoNet's plugin for Hermes Agent: copied into Hermes's plugins folder,
/// and off until the owner turns it on and gives it a token
/// (xenonet_hermes::plugin).
fn hermes(flags: &Flags) -> Done {
    use xenonet_hermes::plugin as hp;
    let home = crate::sys::home();
    let hh = std::env::var("HERMES_HOME").ok();
    let before = hp::inspect(&home, hh.as_deref(), crate::out::now());
    let shown = |p: &std::path::Path| xenonet_os::paths::tilde(&p.display().to_string(), &home);
    if flags.on("json") {
        json(&hermes_state(&before, &home));
        return Ok(0);
    }
    print(c::bold("Hermes Agent"));
    let (mark, say) = if before.current {
        (c::green("✓"), "already in place")
    } else if before.installed {
        (c::yellow("+"), "to update")
    } else {
        (c::yellow("+"), "to add")
    };
    print(format!("  {mark} the XenoNet plugin {}", c::dim(format!("({say})"))));
    print(c::dim(format!("      {}", shown(&before.dir))));
    print(c::dim("      Two files. It sends Hermes's session starts and ends, tool names and edited file paths to XenoNet, never arguments or text, and hands Hermes the messages other agents send it. It changes nothing else of Hermes's."));
    print("");
    if before.current {
        print(c::green("The plugin is in place."));
    } else {
        if !confirm("Put the plugin in Hermes's plugins folder?", flags)? {
            print(c::dim("Nothing changed."));
            return Ok(0);
        }
        hp::install(&home, hh.as_deref()).map_err(|e| Fail::new(format!("couldn't write {}: {e}", shown(&before.dir)), 1))?;
        print(format!("{} The plugin is in {}. It does nothing yet.", c::green("✓"), shown(&before.dir)));
    }
    let steps = hp::owner_steps(&hp::inspect(&home, hh.as_deref(), crate::out::now()), &shown);
    for (i, step) in steps.iter().enumerate() {
        print(format!("  {}. {step}", i + 1));
    }
    if steps.is_empty() {
        print(c::dim("It's on and has its token; xenonet doctor says whether it reports."));
    }
    Ok(0)
}

pub fn run(words: &[String], flags: &Flags) -> Done {
    if words.iter().any(|w| w == "hermes") {
        hermes(flags)?;
        let rest: Vec<String> = words.iter().filter(|w| *w != "hermes").cloned().collect();
        if rest.is_empty() {
            return Ok(0);
        }
        return run(&rest, flags);
    }
    let named = asked("connect", words)?;
    if flags.on("here") {
        return here(&named, flags);
    }
    let s = need(flags)?;
    let preview = s.get("/api/engine/connect")?;
    if flags.on("json") {
        json(&preview);
        return Ok(0);
    }
    let apps = chosen(&named, &preview);
    let name = name_of(&s);
    if crate::js::on(&preview, "demo") {
        let apps = super::words::listed(&super::words::names("connect"), "and");
        return Err(Fail::new(format!("{name} shows made-up data, so it can't connect {apps}. Use XenoNet or XenoNet Dev."), 1));
    }
    if apps.is_empty() {
        return Ok(none_here());
    }
    let todo = todo(&preview, &apps);
    render(&parts(&preview, &apps));
    if todo.is_empty() {
        print(c::green(format!("Already connected to {name}.")));
        return Ok(0);
    }
    let who = names(&todo);
    if !confirm(&format!("Connect {who} to {name}?"), flags)? {
        print(c::dim("Nothing changed."));
        return Ok(0);
    }
    let after = s.post("/api/engine/connect", &json!({ "apps": apps_of(&todo) }), &[])?;
    let left = left(&after, &apps);
    if !left.is_empty() {
        return Err(Fail::new(format!("some changes didn't take: {}. xenonet doctor says more.", left.join("; ")), 1));
    }
    print(format!("{} Connected {who} to {name}. New sessions get XenoNet's tools and hooks; sessions already open pick them up when restarted.", c::green("✓")));
    if todo.iter().any(|a| str(a, "app") == Some("codex")) {
        print(c::dim("  Codex asks you to trust new hooks once: run /hooks in Codex and trust XenoNet's."));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_you_named_is_one_more_thing_to_connect() {
        let entry = |app: &str, name: &str, mcp: &str| json!({ "app": app, "name": name, "changes": [{ "id": "mcp", "what": "The server", "state": mcp }, { "id": "hooks", "what": "Hooks", "state": "present" }], "broken": [] });
        let preview = |mcp: &str| {
            json!({
                "apps": [entry("claude", "Claude Code", "present"), entry("codex", "Codex", "missing")],
                "roots": [{ "app": "claude", "root": "/h/.claude-work", "entry": entry("claude", "Claude Code in ~/.claude-work", mcp) }],
            })
        };
        let missing = preview("missing");
        assert_eq!(parts(&missing, &["claude", "codex"]).iter().map(|a| t(a, "name")).collect::<Vec<_>>(), ["Claude Code", "Claude Code in ~/.claude-work", "Codex"]);
        // The app itself is connected; the folder isn't, so the app is sent.
        let todo_there = todo(&missing, &["claude"]);
        assert_eq!((names(&todo_there), apps_of(&todo_there)), ("Claude Code in ~/.claude-work".to_string(), vec!["claude".to_string()]));
        assert_eq!(left(&missing, &["claude"]), ["Claude Code in ~/.claude-work: The server"]);
        assert_eq!(names(&todo(&preview("present"), &["claude"])), "");
        assert_eq!(apps_of(&parts(&missing, &["claude", "codex"])), ["claude", "codex"]);
    }
}
