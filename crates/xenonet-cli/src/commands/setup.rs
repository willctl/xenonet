//! xenonet setup (cli/commands/setup.js): a downloaded component installs
//! itself, from its extracted folder (core/components/install.js).

use crate::args::Flags;
use crate::cores;
use crate::js::t;
use crate::out::{c, json as print_json, print, Done, Fail};
use crate::sys;
use serde_json::{json, Value};

pub const HELP: &str = include_str!("help/setup.txt");

pub fn run(_args: &[String], flags: &Flags) -> Done {
    // The component's folder: the one its component.json is in, above the
    // binary.
    let root = sys::xenonet_root();
    let file = sys::join(&root, "component.json");
    let text = std::fs::read_to_string(&file).map_err(|e| Fail::error(xenonet_os::fs::FsError::of(e, "open", &file).message))?;
    let manifest = xenonet_text::json::parse(&text).map_err(|e| Fail::error(e.to_string()))?;
    let dir = sys::join(&cores::runtime_dir()?, "downloads");
    std::fs::create_dir_all(&dir).map_err(|e| Fail::error(xenonet_os::fs::FsError::of(e, "mkdir", &dir).message))?;
    let package = sys::join(&dir, &format!("setup-{}-{}-{}.tar.gz", t(&manifest, "component"), t(&manifest, "version"), std::process::id()));
    let entries: Vec<String> = xenonet_os::paths::read_dir_sorted(std::path::Path::new(&root))
        .map_err(|e| Fail::error(e.to_string()))?
        .iter()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    cores::tar_create(&package, &root, &entries)?;
    let bytes = std::fs::read(&package).map_err(|e| Fail::error(xenonet_os::fs::FsError::of(e, "open", &package).message))?;
    let mut item = manifest.as_object().cloned().unwrap_or_default();
    item.insert("size".into(), Value::from(bytes.len()));
    item.insert("sha256".into(), Value::String(cores::digest(&bytes)?));
    let activated = cores::activate_package(&package, &Value::Object(item));
    // Made here for this run alone, whatever came of it.
    let _ = std::fs::remove_file(&package);
    let mut result = activated?;
    let launcher = cores::install_launcher()?.unwrap_or_default();
    // The command runs the Tools, so it waits for them.
    let dir = cores::command_dir()?;
    if let Some(bin) = launcher["bin"].as_str() {
        result["command"] = cores::install_command(&json!({ "bin": bin, "dir": dir }))?;
    }
    if flags.on("json") {
        print_json(&result);
        return Ok(0);
    }
    print(standing(&result));
    if let Some(why) = launcher["pending"].as_str() {
        print(format!("{} {why}", c::yellow("!")));
    }
    if result["command"].is_object() {
        super::install::say(&result["command"], &dir);
    }
    let has = |component| Ok::<_, Fail>(cores::current_component(component)?.is_some());
    print(next(has("tools")?, has("service")?));
    Ok(0)
}

/// How the component stands now, in a line.
fn standing(result: &Value) -> String {
    let service = result["component"] == json!("service");
    let what = format!("XenoNet {} {}", if service { "Service" } else { "Tools" }, t(result, "version"));
    match result["status"].as_str() {
        Some("staged") => format!("{} {what} is unpacked, and the one before it still runs. {}", c::yellow("!"), t(result, "detail")),
        Some("current") => format!("{} {what} was installed already.", c::green("✓")),
        // Its switch started it.
        _ if service => format!("{} {what} is installed and running.", c::green("✓")),
        _ => format!("{} {what} is installed.", c::green("✓")),
    }
}

/// What to do now: install the component that isn't yet, or set XenoNet up.
fn next(tools: bool, service: bool) -> &'static str {
    match (tools, service) {
        (true, true) => {
            "
Next:
  xenonet service install  start the service at login, and again if it stops
  xenonet connect          connect your agents to XenoNet
  xenonet doctor           check the setup"
        }
        (_, false) => "\nNext, the background service: run xenonet update service, or setup from the Service's download.",
        (false, true) => "\nNext, the Tools, which have the xenonet command: run setup from their download.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_stands_now_and_what_comes_next() {
        let said = |component: &str, status: &str, detail: &str| standing(&json!({ "component": component, "version": "1.2.3", "status": status, "detail": detail }));
        assert!(said("tools", "updated", "").ends_with("XenoNet Tools 1.2.3 is installed."));
        assert!(said("service", "updated", "").ends_with("XenoNet Service 1.2.3 is installed and running."));
        assert!(said("service", "current", "").ends_with("was installed already."));
        assert!(said("service", "staged", "Close running terminals, then update the service.").ends_with("still runs. Close running terminals, then update the service."));
        assert!(next(true, false).contains("xenonet update service"));
        assert!(next(false, true).contains("Tools"));
        assert!(["service install", "connect", "doctor"].iter().all(|c| next(true, true).contains(&format!("xenonet {c}"))));
    }
}
