//! xenonet disconnect (cli/commands/disconnect.js): takes XenoNet back out
//! of the settings of the apps connect goes through (Claude Code, Codex and
//! Grok Build; core/engine/connect.js), or of those you name, leaving
//! everything else as it was.
//! With no XenoNet running on the port it names, it takes that XenoNet's
//! entries out by itself, so uninstalling XenoNet leaves no hook behind
//! that runs files about to be deleted.

use super::connect::{apps_of, asked, connected, hermes_state, local_options, parts, render};
use super::words;
use crate::args::Flags;
use crate::cores;
use crate::js::{list, str, t};
use crate::out::{c, eprint, json, print, Done};
use crate::prompt::confirm;
use crate::reach::{candidates, find};
use serde_json::{json, Map, Value};
use xenonet_api::client::name_of;

pub const HELP: &str = include_str!("help/disconnect.txt");

fn hermes(flags: &Flags) -> Done {
    use xenonet_hermes::plugin as hp;
    let home = crate::sys::home();
    let hh = std::env::var("HERMES_HOME").ok();
    let st = hp::inspect(&home, hh.as_deref(), crate::out::now());
    if flags.on("json") {
        json(&hermes_state(&st, &home));
        return Ok(0);
    }
    let dir = xenonet_os::paths::tilde(&st.dir.display().to_string(), &home);
    if !st.installed && st.token == "none" {
        print(c::dim("XenoNet's plugin isn't in Hermes's plugins folder; nothing to take out."));
        return Ok(0);
    }
    if !confirm(&format!("Take XenoNet's plugin, with its token file, out of {dir}?"), flags)? {
        print(c::dim("Nothing changed."));
        return Ok(0);
    }
    hp::uninstall(&home, hh.as_deref()).map_err(|e| crate::out::Fail::new(format!("couldn't remove {dir}: {e}"), 1))?;
    let stays = if st.enabled { "xenonet stays in plugins.enabled, which does nothing without the folder (hermes plugins disable xenonet removes it). " } else { "" };
    print(format!("{} Took the plugin out. Hermes's config.yaml is as it was. {stays}Revoke the actor's token in XenoNet's Actors panel.", c::green("✓")));
    Ok(0)
}

/// With nothing answering, this XenoNet's entries by its port, and the
/// folders you named for the apps from its store, which connect went into.
fn local(flags: &Flags) -> Value {
    let mut opts = local_options(candidates(flags)[0]);
    let state_dir = crate::config::stands_for(&flags.pick()).map_or_else(|| crate::sys::state_dir(false), |n| crate::config::instance_dir("state", n));
    match xenonet_service::compose::connect::named_in(&state_dir) {
        Ok(roots) => opts["roots"] = roots,
        Err(why) => eprint(c::yellow(format!("! The folders you named for an app (xenonet folders) can't be read, so XenoNet stays in them: {why}"))),
    }
    opts
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    if args.iter().any(|a| a == "hermes") {
        let rest: Vec<String> = args.iter().filter(|a| *a != "hermes").cloned().collect();
        asked("disconnect", &rest)?;
        hermes(flags)?;
        return if rest.is_empty() { Ok(0) } else { run(&rest, flags) };
    }
    let named = asked("disconnect", args)?;
    let apps = if named.is_empty() { connected() } else { named };
    let s = find(flags);
    let opts = if s.is_none() { local(flags) } else { Value::Null };
    let preview = match &s {
        Some(s) => s.get("/api/engine/connect")?,
        None => cores::connect_preview(&opts)?,
    };
    if flags.on("json") {
        json(&preview);
        return Ok(0);
    }
    // What XenoNet's plugin for Claude Code carries is the plugin's, not
    // connect's, so it stays.
    let ours = |ch: &&Value| str(ch, "state") != Some("missing") && str(ch, "via") != Some("plugin");
    let all = parts(&preview, &apps);
    let plugin = all.iter().any(|a| list(a, "changes").iter().any(|ch| str(ch, "via") == Some("plugin")));
    // An app whose settings can't be read may have XenoNet in them: it's
    // shown with why, and its server comes out all the same.
    let unread = |a: &Value| list(a, "changes").is_empty() && !list(a, "broken").is_empty();
    let there: Vec<&Value> = all.into_iter().filter(|a| unread(a) || list(a, "changes").iter().any(|ch| ours(&ch))).collect();
    if there.is_empty() {
        let settings: Vec<String> = list(&preview, "apps").iter().filter(|a| str(a, "app").is_some_and(|id| apps.contains(&id))).map(|a| format!("{}'s", t(a, "name"))).collect();
        print(c::dim(format!("XenoNet isn't in {} settings; nothing to take out.", words::listed(&settings, "or"))));
        if plugin {
            print(c::dim(PLUGIN_STAYS));
        }
        return Ok(0);
    }
    let shown: Vec<Value> = there
        .iter()
        .map(|a| {
            let mut a = a.as_object().cloned().unwrap_or_default();
            let changes: Vec<Value> = list(&Value::Object(a.clone()), "changes")
                .iter()
                .filter(|ch| ours(ch))
                .map(|ch| {
                    let mut ch: Map<String, Value> = ch.as_object().cloned().unwrap_or_default();
                    ch.insert("state".into(), json!("remove"));
                    Value::Object(ch)
                })
                .collect();
            a.insert("notes".into(), json!([]));
            if !changes.is_empty() {
                a.insert("broken".into(), json!([]));
            }
            a.insert("changes".into(), Value::Array(changes));
            Value::Object(a)
        })
        .collect();
    render(&shown.iter().collect::<Vec<_>>());
    let names = words::listed(&there.iter().map(|a| t(a, "name")).collect::<Vec<_>>(), "and");
    if !confirm(&format!("Take XenoNet out of {names}?"), flags)? {
        print(c::dim("Nothing changed."));
        return Ok(0);
    }
    match &s {
        Some(s) => {
            s.request("DELETE", "/api/engine/connect", Some(&json!({ "apps": apps_of(&there) })), &[])?;
        }
        None => {
            cores::connect_remove(&opts, &apps_of(&there))?;
        }
    }
    let keeps = s.as_ref().map_or(String::new(), |s| format!(" ({} keeps running)", name_of(s)));
    print(format!("{} Took XenoNet out of {names}{keeps}. Sessions already open keep their tools until restarted.", c::green("✓")));
    if plugin {
        print(c::dim(PLUGIN_STAYS));
    }
    Ok(0)
}

const PLUGIN_STAYS: &str = "XenoNet's plugin for Claude Code stays. /plugin in Claude Code uninstalls it.";
