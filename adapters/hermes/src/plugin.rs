//! XenoNet's plugin for Hermes Agent (plugins/hermes/xenonet): putting it
//! in $HERMES_HOME/plugins/xenonet, taking it out, and saying whether it's
//! installed, turned on and reporting. `xenonet connect hermes` and the
//! doctor use this.
//!
//! XenoNet only copies the plugin's two files. It never edits Hermes's
//! config.yaml (plugins are off until their name is in plugins.enabled,
//! which is the owner's step) and never makes a token: the owner's token
//! goes in the plugin's `token` file.

use std::path::{Path, PathBuf};

/// The plugin's files, as this XenoNet ships them.
pub const FILES: [(&str, &str); 2] =
    [("plugin.yaml", include_str!("../../../plugins/hermes/xenonet/plugin.yaml")), ("__init__.py", include_str!("../../../plugins/hermes/xenonet/__init__.py"))];

/// A report older than this means the plugin isn't running (it beats every 15 s).
pub const STALE_MS: f64 = 120_000.0;

/// Hermes's root folder: HERMES_HOME when given, else ~/.hermes, and on
/// Windows %LOCALAPPDATA%\hermes.
pub fn root(home: &str, hermes_home: Option<&str>) -> PathBuf {
    match hermes_home.filter(|h| !h.is_empty()) {
        Some(h) => PathBuf::from(h),
        None if cfg!(windows) => windows_root(home, std::env::var("LOCALAPPDATA").ok().as_deref()),
        None => Path::new(home).join(".hermes"),
    }
}

fn windows_root(home: &str, local: Option<&str>) -> PathBuf {
    let base = local.map(str::trim).filter(|l| !l.is_empty()).map_or_else(|| Path::new(home).join("AppData").join("Local"), PathBuf::from);
    base.join("hermes")
}

pub fn dir(home: &str, hermes_home: Option<&str>) -> PathBuf {
    root(home, hermes_home).join("plugins").join("xenonet")
}

fn bare(s: &str) -> &str {
    s.trim().trim_matches(['"', '\''])
}

/// Whether config.yaml's plugins.entries.xenonet lets the plugin hand its
/// sessions messages, which Hermes asks of its owner. As `hermes config set`
/// writes it: block form, or one line's braces.
pub fn injection_allowed_in(text: &str) -> bool {
    // The keys above the line, each with its indent.
    let mut above: Vec<(usize, &str)> = Vec::new();
    for l in text.lines() {
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let indent = l.len() - t.len();
        above.retain(|(i, _)| *i < indent);
        let Some((key, rest)) = t.split_once(':') else { continue };
        let path: Vec<&str> = above.iter().map(|(_, k)| *k).collect();
        let value = rest.split(" #").next().unwrap_or("").trim();
        if path == ["plugins", "entries", "xenonet"] && bare(key) == "allow_gateway_injection" {
            return value.eq_ignore_ascii_case("true");
        }
        if path == ["plugins", "entries"] && bare(key) == "xenonet" && value.starts_with('{') {
            return value
                .trim_matches(['{', '}'])
                .split(',')
                .filter_map(|p| p.split_once(':'))
                .any(|(k, v)| bare(k) == "allow_gateway_injection" && v.trim().eq_ignore_ascii_case("true"));
        }
        above.push((indent, bare(key)));
    }
    false
}

/// Whether config.yaml's plugins.enabled lists xenonet, in either YAML form:
/// `enabled: [a, xenonet]` or a block of `- xenonet` lines.
pub fn enabled_in(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let Some(at) = lines.iter().position(|l| l.trim_end() == "plugins:" || (l.starts_with("plugins:") && l["plugins:".len()..].trim_start().starts_with('#'))) else {
        return false;
    };
    for (i, l) in lines.iter().enumerate().skip(at + 1) {
        // A comment at column 0 doesn't end the block: Hermes's own config
        // has them inside `plugins:`.
        if l.starts_with('#') {
            continue;
        }
        if l.chars().next().is_some_and(|c| !c.is_whitespace()) {
            return false;
        }
        let indent = l.len() - l.trim_start().len();
        let Some(rest) = l.trim_start().strip_prefix("enabled:") else { continue };
        let rest = rest.split(" #").next().unwrap_or("").trim();
        if let Some(inner) = rest.strip_prefix('[') {
            return inner.trim_end_matches(']').split(',').any(|n| bare(n) == "xenonet");
        }
        for item in &lines[i + 1..] {
            let t = item.trim_start();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let Some(v) = t.strip_prefix('-') else { return false };
            if item.len() - t.len() < indent {
                return false;
            }
            if bare(v.split(" #").next().unwrap_or("")) == "xenonet" {
                return true;
            }
        }
        return false;
    }
    false
}

/// What's there.
#[derive(Debug, PartialEq)]
pub struct State {
    pub dir: PathBuf,
    pub installed: bool,
    /// The files are the ones this XenoNet ships.
    pub current: bool,
    pub enabled: bool,
    /// Hermes's owner lets the plugin hand its sessions messages.
    pub injection: bool,
    /// Messages the plugin holds that Hermes hasn't taken.
    pub held: u64,
    /// "none", "loose" (others can read it: the plugin refuses it) or "ok".
    pub token: &'static str,
    /// The plugin's last heartbeat: whether it was answered, and how long ago.
    pub reported: Option<(bool, f64)>,
}

#[cfg(unix)]
fn others_read(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o077 != 0
}
#[cfg(not(unix))]
fn others_read(_: &std::fs::Metadata) -> bool {
    false
}

pub fn inspect(home: &str, hermes_home: Option<&str>, now_ms: f64) -> State {
    let d = dir(home, hermes_home);
    let installed = FILES.iter().all(|(n, _)| d.join(n).exists());
    let current = installed && FILES.iter().all(|(n, src)| std::fs::read_to_string(d.join(n)).is_ok_and(|t| t == *src));
    let token = match std::fs::metadata(d.join("token")) {
        Ok(m) if m.is_file() => {
            if others_read(&m) {
                "loose"
            } else {
                "ok"
            }
        }
        _ => "none",
    };
    let said = std::fs::read_to_string(d.join("state.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let held = said.as_ref().and_then(|v| v.get("held")?.as_u64()).unwrap_or(0);
    let reported = said.and_then(|v| {
        let at = v.get("at")?.as_f64()?;
        Some((v.get("ok") == Some(&serde_json::Value::Bool(true)), (now_ms - at).max(0.0)))
    });
    let config = std::fs::read_to_string(root(home, hermes_home).join("config.yaml")).unwrap_or_default();
    State { dir: d, installed, current, enabled: enabled_in(&config), injection: injection_allowed_in(&config), held, token, reported }
}

pub fn install(home: &str, hermes_home: Option<&str>) -> std::io::Result<PathBuf> {
    let d = dir(home, hermes_home);
    std::fs::create_dir_all(&d)?;
    for (n, src) in FILES {
        std::fs::write(d.join(n), src)?;
    }
    Ok(d)
}

/// Takes the plugin's folder out, token and state included; config.yaml
/// stays as it is. Whether there was a folder.
pub fn uninstall(home: &str, hermes_home: Option<&str>) -> std::io::Result<bool> {
    let d = dir(home, hermes_home);
    let was = d.exists();
    if was {
        std::fs::remove_dir_all(&d)?;
    }
    Ok(was)
}

/// What the owner still does, given `inspect`'s answer; `shown` writes a path.
pub fn owner_steps(st: &State, shown: &dyn Fn(&Path) -> String) -> Vec<String> {
    let mut steps = Vec::new();
    // Off, the plugin never runs, so it can't ask for its token.
    if !st.enabled {
        steps.push("Turn the plugin on, which Hermes leaves to you: hermes plugins enable xenonet, or add xenonet to plugins.enabled in config.yaml. It takes effect when Hermes next starts: hermes gateway restart, if its gateway is running.".into());
    }
    if st.token != "ok" {
        let loose = if st.token == "loose" { " The file there is readable by others, so the plugin ignores it: chmod 600 it." } else { "" };
        steps.push(format!(
            "Give the plugin a token: start a Hermes session. The plugin asks XenoNet for one, and a card for Hermes Agent appears in XenoNet's window: Allow it. The token goes into {}, readable only by you, and the plugin uses it when Hermes next starts.{loose}",
            shown(&st.dir.join("token"))
        ));
    }
    if !st.injection {
        steps.push(format!("To let other agents' messages into Hermes's sessions, which Hermes also leaves to you: {ALLOW_INJECTION}."));
    }
    steps
}

/// The command that lets the plugin hand Hermes's sessions messages.
pub const ALLOW_INJECTION: &str = "hermes config set plugins.entries.xenonet.allow_gateway_injection true";

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("xn-hp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn enabled_in_reads_both_forms_and_nothing_else() {
        assert!(enabled_in("plugins:\n  enabled:\n    - other\n    - xenonet\n"));
        assert!(enabled_in("plugins:\n  enabled: [other, 'xenonet']\n"));
        assert!(!enabled_in("plugins:\n  enabled: []\n"));
        assert!(!enabled_in("plugins:\n  enabled:\n    - other\nmodel: xenonet\n"));
        assert!(!enabled_in("other:\n  enabled:\n    - xenonet\n"));
        assert!(!enabled_in("plugins:\n  disabled:\n    - xenonet\n"));
        assert!(!enabled_in(""));
        // Hermes's own config puts column-0 comments inside the block.
        assert!(enabled_in("plugins:\n  clone: 1\n\n# ===\n# Model\n# ===\n  enabled:\n    - xenonet\n  disabled: []\nmodel:\n"));
        assert!(enabled_in("plugins:\n  enabled:\n    - other\n# note\n    - xenonet\n"));
    }

    // The first is what Hermes 1.0.8's `hermes config set` leaves.
    #[test]
    fn whether_the_owner_lets_messages_in() {
        assert!(injection_allowed_in(
            "model:\n  provider: custom\nplugins:\n  enabled: [xenonet]\n  entries:\n    xenonet:\n      allow_gateway_injection: true\napprovals:\n  mode: ask\n"
        ));
        assert!(injection_allowed_in("plugins:\n  # mine\n  entries:\n    xenonet: {allow_gateway_injection: true}\n"));
        for no in [
            "",
            "plugins:\n  entries:\n    xenonet:\n      allow_gateway_injection: false\n",
            "plugins:\n  entries:\n    other:\n      allow_gateway_injection: true\n    xenonet:\n      x: 1\n",
            "other:\n  entries:\n    xenonet:\n      allow_gateway_injection: true\n",
            "plugins:\n  entries:\n    xenonet:\n      # allow_gateway_injection: true\n",
        ] {
            assert!(!injection_allowed_in(no), "{no}");
        }
    }

    #[test]
    fn windows_keeps_it_with_the_apps_data() {
        assert_eq!(windows_root("/u/nova", Some("/u/nova/AppData/Local")), Path::new("/u/nova/AppData/Local/hermes"));
        assert_eq!(windows_root("/u/nova", None), Path::new("/u/nova/AppData/Local/hermes"));
        #[cfg(not(windows))]
        assert_eq!(root("/u/nova", None), Path::new("/u/nova/.hermes"));
    }

    #[test]
    fn install_inspect_uninstall_in_a_temp_hermes_home() {
        let h = temp("a");
        let hh = Some(h.as_str());
        std::fs::write(Path::new(&h).join("config.yaml"), "model: x\n").unwrap();
        let st = inspect("/nowhere", hh, 1000.0);
        assert!(!st.installed);
        let d = install("/nowhere", hh).unwrap();
        assert_eq!(d, Path::new(&h).join("plugins/xenonet"));
        assert_eq!(std::fs::read_to_string(Path::new(&h).join("config.yaml")).unwrap(), "model: x\n");
        let st = inspect("/nowhere", hh, 1000.0);
        assert_eq!((st.installed, st.current, st.enabled, st.token, st.reported), (true, true, false, "none", None));
        assert_eq!(owner_steps(&st, &|p| p.display().to_string()).len(), 3);
        std::fs::write(d.join("state.json"), r#"{"ok":true,"at":400}"#).unwrap();
        assert_eq!(inspect("/nowhere", hh, 1000.0).reported, Some((true, 600.0)));
        std::fs::write(d.join("state.json"), r#"{"ok":true,"at":400,"held":2}"#).unwrap();
        assert_eq!((inspect("/nowhere", hh, 1000.0).held, inspect("/nowhere", hh, 1000.0).injection), (2, false));
        std::fs::write(d.join("__init__.py"), "# edited").unwrap();
        assert!(!inspect("/nowhere", hh, 0.0).current);
        assert!(uninstall("/nowhere", hh).unwrap());
        assert!(!uninstall("/nowhere", hh).unwrap());
        let _ = std::fs::remove_dir_all(&h);
    }

    #[cfg(unix)]
    #[test]
    fn a_loose_token_file_is_called_loose() {
        use std::os::unix::fs::PermissionsExt;
        let h = temp("b");
        let hh = Some(h.as_str());
        let d = install("/nowhere", hh).unwrap();
        std::fs::write(d.join("token"), "xenonet_actor_x").unwrap();
        std::fs::set_permissions(d.join("token"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(inspect("/nowhere", hh, 0.0).token, "loose");
        std::fs::set_permissions(d.join("token"), std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(inspect("/nowhere", hh, 0.0).token, "ok");
        let _ = std::fs::remove_dir_all(&h);
    }
}
