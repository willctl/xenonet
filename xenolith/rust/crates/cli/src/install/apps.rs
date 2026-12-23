//! Whether each app on this computer still has Xenolith connected, as this version connects it. An
//! app can lose it on its own: Claude desktop rewrites its config, a plugin gets turned off, a cache
//! is left at an older version. Reads the apps' files only, so an app that hangs can't hang this.

use super::files::{SERVER, read_json};
use super::places::{Places, fwd};
use super::{CLAUDE_MARKET, CLAUDE_PLUGIN_ID, PLUGIN};
use serde_json::Value;
use std::path::Path;

pub struct App {
    pub name: &'static str,
    /// What is wrong, or None.
    pub problem: Option<String>,
}

fn json(file: &Path) -> Value {
    read_json(file).ok().flatten().unwrap_or(Value::Null)
}

/// An app's own copy of the plugin: its version, and hooks that start the program installed here.
fn plugin(p: &Places, dir: &Path, version: &str) -> Option<String> {
    let has = json(&dir.join(".claude-plugin").join("plugin.json"))["version"].as_str().unwrap_or("none").to_string();
    if has != version {
        return Some(format!("its plugin is at {has}, not {version}"));
    }
    let hook = json(&dir.join("hooks").join("hooks.json"))["hooks"]["SessionStart"][0]["hooks"][0]["command"].as_str().unwrap_or_default().to_string();
    (hook != super::hook_command(p)).then(|| format!("its session hook starts another program ({hook})"))
}

fn claude_code(p: &Places, version: &str) -> Option<String> {
    let dir = p.claude_settings.parent()?;
    if json(&p.claude_settings)["enabledPlugins"][CLAUDE_PLUGIN_ID] == false {
        return Some("its Xenolith plugin is turned off".into());
    }
    let entry = json(&dir.join("plugins").join("installed_plugins.json"))["plugins"][CLAUDE_PLUGIN_ID][0].clone();
    let Some(at) = entry["installPath"].as_str() else { return Some(format!("it has no {PLUGIN} plugin from {CLAUDE_MARKET}")) };
    plugin(p, Path::new(at), version)
}

/// Whether the person has approved Xenolith's session hook: Codex keeps that in config.toml, under the
/// hook's file, event and place. Only read here: the approval is theirs to give.
pub fn codex_trusts_hooks(p: &Places) -> bool {
    let hook = super::hook_command(p);
    let groups = json(&p.codex_hooks)["hooks"]["SessionStart"].as_array().cloned().unwrap_or_default();
    let Some(at) = groups.iter().position(|g| g["hooks"][0]["command"] == hook.as_str()) else { return false };
    let config = std::fs::read_to_string(&p.codex_config).unwrap_or_default();
    let key = format!("hooks.json:session_start:{at}:0");
    config.split("\n[").any(|table| table.lines().next().is_some_and(|l| l.contains(&key)) && table.contains("trusted_hash"))
}

fn codex(p: &Places, version: &str) -> Option<String> {
    let market = json(&p.personal_market)["name"].as_str().unwrap_or("personal").to_string();
    let cache = p.codex_config.parent()?.join("plugins").join("cache").join(market).join(PLUGIN);
    let mut kept: Vec<String> = std::fs::read_dir(&cache).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    kept.sort();
    if kept.iter().any(|v| v == version) {
        let at = json(&cache.join(version).join(".codex-plugin").join("plugin.json"))["version"].as_str().unwrap_or("none").to_string();
        let hook = super::hook_command(p);
        let command = |g: &Value| g["hooks"][0]["command"] == hook.as_str();
        return if at != version {
            Some(format!("its plugin is at {at}, not {version}"))
        } else if !json(&p.codex_hooks)["hooks"]["SessionStart"].as_array().is_some_and(|l| l.iter().any(command)) {
            Some("its hooks.json has no Xenolith hook".into())
        } else if !codex_trusts_hooks(p) {
            Some("its Xenolith hook waits for you to approve it (type /hooks in Codex)".into())
        } else {
            None
        };
    }
    Some(kept.last().map_or_else(|| format!("it has no {PLUGIN} plugin"), |v| format!("its plugin is at {v}, not {version}")))
}

fn desktop(p: &Places, config: &Path) -> Option<String> {
    let entry = json(config)["mcpServers"][SERVER].clone();
    match entry["command"].as_str() {
        None => Some("its config has no xenolith entry (it may have removed it: \"Allow user-added MCP servers\")".into()),
        Some(c) if c != fwd(&p.agent) => Some(format!("its xenolith entry starts another program ({c})")),
        Some(_) => None,
    }
}

/// The apps set up on this computer. Empty when Xenolith isn't installed in its usual place.
pub fn check(p: &Places, version: &str) -> Vec<App> {
    let mut out = vec![];
    if !p.agent.is_file() {
        return out;
    }
    if p.claude_settings.parent().is_some_and(Path::is_dir) {
        out.push(App { name: "Claude Code", problem: claude_code(p, version) });
    }
    if p.codex_config.parent().is_some_and(Path::is_dir) {
        out.push(App { name: "Codex and ChatGPT", problem: codex(p, version) });
    }
    out.extend(p.claude_desktop_configs().iter().map(|c| App { name: "Claude desktop", problem: desktop(p, c) }));
    out
}
