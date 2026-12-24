//! xenonet update (cli/commands/update.js): service and tools updates,
//! checked or installed (core/components/updates.js). The Tools go first,
//! then the Service, as the release notes ask; Desktop updates itself in
//! its Updates panel. A bare `xenonet update` shows what would change and
//! asks first, unless --yes; naming what to update (tools, service or all)
//! is the go-ahead.

use crate::args::Flags;
use crate::cores;
use crate::js::str;
use crate::out::{c, print, Done, Fail};
use crate::prompt::confirm;
use serde_json::Value;
use xenonet_components::updates::Published;
use xenonet_text::json::stringify;

pub const HELP: &str = include_str!("help/update.txt");

/// Where a component goes in the order updates install: the Tools, then
/// the Service, then anything else.
fn rank(item: &Value) -> u8 {
    match str(item, "component") {
        Some("tools") => 0,
        Some("service") => 1,
        _ => 2,
    }
}

/// The updates for `component` ("all" for every one), Tools first.
pub fn in_order(updates: &[Value], component: &str) -> Vec<Value> {
    let mut out: Vec<Value> = updates.iter().filter(|i| component == "all" || str(i, "component") == Some(component)).cloned().collect();
    out.sort_by_key(rank);
    out
}

/// What an update would change, a line each: "Tools 0.5.0 → 0.5.3", or
/// "Service (not installed) → 0.5.3". Those that are current say nothing.
pub fn changes(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter(|i| i.get("available").and_then(Value::as_bool) == Some(true))
        .map(|i| {
            let name = match str(i, "component") {
                Some("tools") => "Tools".to_string(),
                Some("service") => "Service".to_string(),
                other => other.unwrap_or("").to_string(),
            };
            let from = str(i, "current").map_or_else(|| "(not installed)".to_string(), str::to_string);
            format!("{name} {from} → {}", str(i, "version").unwrap_or("?"))
        })
        .collect()
}

/// Why there's no package of `component` to compare with what's installed,
/// or None when there's one. That isn't being up to date.
fn nothing(published: &Published, items: &[Value], component: &str, machine: &str) -> Option<String> {
    let what = match component {
        "tools" => "Tools",
        "service" => "Service",
        _ => "Service or Tools",
    };
    match published {
        Published::Nothing => Some(format!("the latest XenoNet release has no {what} to download")),
        _ if items.is_empty() => Some(format!("the latest XenoNet release has no {what} for {machine}")),
        _ => None,
    }
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    let named = args.first().map(String::as_str).filter(|a| !a.is_empty());
    let component = named.unwrap_or("all");
    if !["service", "tools", "all"].contains(&component) {
        return Err(Fail::error(HELP));
    }
    let published = cores::published()?;
    let items = match &published {
        Published::Here(list) => in_order(list, component),
        Published::Nothing | Published::NotHere => Vec::new(),
    };
    let m = cores::machine();
    if let Some(why) = nothing(&published, &items, component, &format!("{} {}", m.platform, m.arch)) {
        if !flags.on("check") {
            return Err(Fail::new(why, 1));
        }
        if !flags.on("json") {
            print(format!("Nothing to update to: {why}."));
        }
        return Ok(0);
    }
    if !flags.on("check") && named.is_none() {
        let lines = changes(&items);
        if !lines.is_empty() {
            print("XenoNet would update:");
            for l in &lines {
                print(format!("  {l}"));
            }
            print(c::dim("  Desktop updates itself, in its Updates panel."));
            if !confirm("Update them?", flags)? {
                print(c::dim("Nothing changed."));
                return Ok(0);
            }
        }
    }
    // --check says it in words; --json keeps what a script reads.
    if flags.on("check") && !flags.on("json") {
        let lines = changes(&items);
        if lines.is_empty() {
            print("The Service and Tools are up to date. Desktop updates itself, in its Updates panel.");
            return Ok(0);
        }
        print("XenoNet can update:");
        for l in &lines {
            print(format!("  {l}"));
        }
        print(c::dim("Run xenonet update to install them."));
        return Ok(0);
    }
    for item in &items {
        let out = if flags.on("check") { item.clone() } else { cores::update_component(item)? };
        print(stringify(&out, 0));
    }
    // A Mac's firewall knows the service by its build, so a new one asks
    // macOS to let it in, as the earlier one was (xenonet_components::firewall).
    let switched = items.iter().any(|i| str(i, "component") == Some("service") && i.get("available").and_then(Value::as_bool) == Some(true));
    if switched && !flags.on("check") {
        let fw = cores::refresh_firewall();
        match str(&fw, "firewall") {
            Some("allowed") => eprintln!("{}", c::dim("macOS's firewall lets the new XenoNet Service in.")),
            Some("declined") => eprintln!(
                "macOS's firewall still knows the earlier XenoNet Service, so your other machines can't reach this one. Quit and reopen XenoNet to be asked again ({}).",
                str(&fw, "message").unwrap_or("no answer")
            ),
            _ => {}
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_tools_update_before_the_service_and_only_what_changes_is_asked_about() {
        let service = json!({ "component": "service", "version": "0.5.3", "current": "0.5.2", "available": true });
        let tools = json!({ "component": "tools", "version": "0.5.3", "current": "0.5.0", "available": true });
        let listed = [service.clone(), tools.clone()];
        let all = in_order(&listed, "all");
        assert_eq!(all, [tools, service.clone()]);
        assert_eq!(in_order(&listed, "service"), std::slice::from_ref(&service));
        assert_eq!(changes(&all), ["Tools 0.5.0 → 0.5.3", "Service 0.5.2 → 0.5.3"]);
        let current = json!({ "component": "tools", "version": "0.5.3", "current": "0.5.3", "available": false });
        let missing = json!({ "component": "service", "version": "0.5.3", "current": null, "available": true });
        assert_eq!(changes(&[current.clone(), missing]), ["Service (not installed) → 0.5.3"]);
        // A release without this machine's packages isn't one that's current.
        let why = |p: &Published, items: &[Value], c: &str| nothing(p, items, c, "linux arm64").unwrap_or_default();
        assert_eq!(why(&Published::Nothing, &[], "all"), "the latest XenoNet release has no Service or Tools to download");
        assert_eq!(why(&Published::NotHere, &[], "tools"), "the latest XenoNet release has no Tools for linux arm64");
        let here = Published::Here(vec![current.clone()]);
        assert_eq!(why(&here, &[current], "tools"), "");
        assert_eq!(why(&here, &[], "service"), "the latest XenoNet release has no Service for linux arm64");
    }
}
