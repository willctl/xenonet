//! Find Xenolith's shared context and its MCP server by xenolith/FORMAT.md.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use xenonet_os::paths;

pub fn is_context_server(server: &str) -> bool {
    server == "xenolith"
}

/// Xenolith's tools. Under the server the config names for the shared
/// context (wikiServer), a call to one of them goes to the shared context
/// whatever that server is called.
pub const CONTEXT_TOOLS: [&str; 5] = ["context_start", "context_search", "context_read", "context_log", "context_upsert_page"];

/// Whether an MCP call goes to the shared context: any call to a server of
/// a known name, or a call to one of Xenolith's tools under `named`.
pub fn is_context_call(server: &str, tool: Option<&str>, named: Option<&str>) -> bool {
    is_context_server(server) || (named.is_some_and(|n| !n.is_empty() && n == server) && tool.is_some_and(|t| CONTEXT_TOOLS.contains(&t)))
}

/// The version of Xenolith's folder format XenoNet reads.
pub const CONTEXT_FORMAT: u64 = 1;
/// The marker at the folder's root that says which version a folder
/// follows and which MCP server writes it.
pub const MARKER_FILE: &str = "xenolith.json";
// The marker is a line of JSON; anything much bigger isn't one.
const MARKER_MAX: u64 = 64 * 1024;

/// What a folder's marker says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub format: u64,
    /// None when it isn't a server's name: the folder's server is then
    /// found as if it had no marker.
    pub server: Option<String>,
}

// /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/: a name an MCP server goes by in a
// session's tool names (mcp__<server>__<tool>) and on the map
// (resource:<server>).
fn server_name(s: &str) -> bool {
    let b = s.as_bytes();
    b.first().is_some_and(u8::is_ascii_alphanumeric) && b.len() <= 64 && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// What a folder's marker says. None when there's no marker, or one
/// XenoNet can't take: not a file, not a JSON object, or without a format
/// that's a whole number from 1 (Number.isSafeInteger in JS).
pub fn read_marker(dir: &str) -> Option<Marker> {
    let file = paths::join(dir, MARKER_FILE);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MARKER_MAX {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(&file).ok()?).into_owned();
    let v = xenonet_text::json::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
    let m = v.as_object()?;
    let format = m.get("format").and_then(Value::as_i64).filter(|n| (1..=9_007_199_254_740_991).contains(n))?;
    let server = m.get("server").and_then(Value::as_str).filter(|s| server_name(s)).map(String::from);
    Some(Marker { format: format.unsigned_abs(), server })
}

/// Why XenoNet can't read a folder whose marker gives this format, in a
/// sentence for the map, or None when it can. A folder in a later format
/// than XenoNet knows may have changed in ways it would misread, so
/// XenoNet doesn't guess at it.
pub fn format_problem(format: u64) -> Option<String> {
    (format > CONTEXT_FORMAT).then(|| {
        format!("This folder follows version {format} of Xenolith's format, and this XenoNet reads version {CONTEXT_FORMAT}, so it doesn't show its pages, log or inbox. Update XenoNet to see them.")
    })
}

/// The environment, as a test or the process gives it.
pub type Env = BTreeMap<String, String>;

fn var<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

fn is_absolute(p: &str) -> bool {
    Path::new(p).is_absolute()
}

// Xenolith's config folder, as its programs find it
// (xenolith/rust/crates/core/src/paths.rs): XENOLITH_CONFIG_DIR, then
// XENOLITH_HOME (portable mode, everything in one folder), then the
// platform's own place.
fn config_dir(env: &Env, home: &str, platform: &str) -> String {
    if let Some(dir) = var(env, "XENOLITH_CONFIG_DIR") {
        return paths::resolve(dir);
    }
    if let Some(portable) = var(env, "XENOLITH_HOME") {
        return paths::resolve(portable);
    }
    if platform == "win32" {
        let appdata = var(env, "APPDATA").map_or_else(|| paths::join_all(&[home, "AppData", "Roaming"]), String::from);
        return paths::join(&appdata, "Xenolith");
    }
    let xdg = var(env, "XDG_CONFIG_HOME").filter(|v| is_absolute(v));
    if platform == "darwin" {
        return match xdg {
            Some(x) => paths::join(x, "xenolith"),
            None => paths::join_all(&[home, "Library", "Application Support", "Xenolith"]),
        };
    }
    paths::join(&xdg.map_or_else(|| paths::join(home, ".config"), String::from), "xenolith")
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

// The config.json Xenolith reads (Xenolith's config_path in
// xenolith/rust/crates/core/src/wiki.rs): the one in its config folder,
// or, until its installer has moved it there, the one in its old folder in
// home. Never the old one in portable mode or with XENOLITH_CONFIG_DIR set.
fn config_file(env: &Env, home: &str, platform: &str) -> String {
    let file = paths::join(&config_dir(env, home, platform), "config.json");
    if var(env, "XENOLITH_HOME").is_none() && !env.contains_key("XENOLITH_CONFIG_DIR") && !exists(&file) {
        let legacy = paths::join_all(&[home, ".xenolith", "config.json"]);
        if exists(&legacy) {
            return legacy;
        }
    }
    file
}

// The wikiDir a config file names, there or not.
fn named_in(file: &str) -> Option<String> {
    let text = String::from_utf8_lossy(&xenonet_os::fs::read_capped(Path::new(file), MARKER_MAX).ok()?).into_owned();
    let v = xenonet_text::json::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
    let dir = v.get("wikiDir")?.as_str()?;
    (!xenonet_text::text::trim(dir).is_empty()).then(|| dir.to_string())
}

/// Xenolith can create an explicitly configured folder on first use.
pub fn find_context_dir(env: &Env, home: &str, platform: &str) -> Option<(String, String)> {
    let dir = var(env, "XENOLITH_DIR")
        .map(paths::resolve)
        .or_else(|| named_in(&config_file(env, home, platform)))
        .or_else(|| Some(paths::join(home, "Xenolith")).filter(|dir| exists(dir)))?;
    let server = context_server_of(&dir);
    Some((dir, server))
}

/// A custom MCP registration is recorded in the folder marker.
pub fn context_server_of(dir: &str) -> String {
    read_marker(dir).and_then(|m| m.server).unwrap_or_else(|| "xenolith".to_string())
}

/// Xenolith's spaces (xenolith/rust/crates/core/src/spaces.rs): one wiki
/// each, for a project, an identity, an actor or a machine. The wiki's own
/// folder is this machine's, machine:local; every other is laid out the
/// same way in `spaces/<kind>/<name>/` under it.
pub const SPACE_KINDS: [&str; 4] = ["project", "identity", "actor", "machine"];

/// The space a context_* call works in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Space {
    /// This machine's own, the wiki's folder (also when none is given).
    Local,
    /// Another, by its id (project:atlas).
    Other(String),
    /// One Xenolith refuses, so that the call wrote nothing.
    Refused,
}

// /^[a-z0-9][a-z0-9._-]{0,63}(~[a-z2-7]{6})?$/, and no "..": a second
// space of a kind and name, from another Xenolith, carries `~` and the
// first six characters of its chain's id (xenolith/FORMAT.md, "Spaces").
fn space_name(name: &str) -> bool {
    let (base, suffix) = name.split_once('~').map_or((name, None), |(b, s)| (b, Some(s)));
    xenonet_model::ids::is_space_name(base) && suffix.is_none_or(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c)))
}

/// A space's name without the `~…` a second space of that name carries:
/// the name both are shown and tied by.
pub fn base_name(name: &str) -> &str {
    name.split_once('~').map_or(name, |(b, _)| b)
}

/// The space a context_* call works in, from its `space` as Xenolith's
/// server reads it (SpaceId::parse).
pub fn space_of(v: Option<&Value>) -> Space {
    let Some(text) = v.and_then(Value::as_str).filter(|s| !xenonet_text::text::trim(s).is_empty()) else { return Space::Local };
    let t = xenonet_text::text::trim(text).to_lowercase();
    let Some((kind, name)) = t.split_once(':') else { return Space::Refused };
    if !SPACE_KINDS.contains(&kind) || !space_name(name) {
        return Space::Refused;
    }
    if kind == "machine" && name == "local" {
        Space::Local
    } else {
        Space::Other(format!("{kind}:{name}"))
    }
}

/// The environment from a JS object of strings.
pub fn env_of(v: &Value) -> Env {
    v.as_object().map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect()).unwrap_or_default()
}

// Spelled as on a unix host, as Node's posix path module would.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::fs;

    struct Home(std::path::PathBuf);
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn home(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("xenonet-xenolith-rs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Home(fs::canonicalize(&dir).unwrap())
    }
    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn config(dir: &Path, wiki: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("config.json"), format!("{{\"wikiDir\":{}}}", serde_json::to_string(wiki).unwrap())).unwrap();
    }
    fn at(dir: &str, server: &str) -> (String, String) {
        (dir.to_string(), server.to_string())
    }

    #[test]
    fn xenoliths_config_where_xenolith_looks() {
        let h = home("find");
        let home = h.0.to_str().unwrap();
        let find = |e: &[(&str, &str)]| find_context_dir(&env(e), home, "linux");
        let later = format!("{home}/not-yet");
        assert_eq!(find(&[("XENOLITH_DIR", &later)]), Some(at(&later, "xenolith")), "before Xenolith made it");
        let legacy = format!("{home}/legacy");
        fs::create_dir_all(&legacy).unwrap();
        config(&h.0.join(".xenolith"), &legacy);
        assert_eq!(find(&[]), Some(at(&legacy, "xenolith")), "the old config in home");
        assert_eq!(find(&[("XENOLITH_CONFIG_DIR", "")]), None, "not with XENOLITH_CONFIG_DIR set");
        let cfg = h.0.join("cfg");
        let cfg_wiki = format!("{home}/cfg-wiki");
        fs::create_dir_all(&cfg_wiki).unwrap();
        config(&cfg, &cfg_wiki);
        let portable = h.0.join("portable");
        config(&portable, &legacy);
        assert_eq!(
            find(&[("XENOLITH_HOME", portable.to_str().unwrap()), ("XENOLITH_CONFIG_DIR", cfg.to_str().unwrap())]),
            Some(at(&cfg_wiki, "xenolith")),
            "the config folder wins"
        );
        let not_yet = format!("{home}/not-yet-from-config");
        config(&h.0.join(".config/xenolith"), &not_yet);
        assert_eq!(find(&[]), Some(at(&not_yet, "xenolith")), "its config's wikiDir, before Xenolith made it");
    }

    #[test]
    fn the_marker_names_the_folders_server_and_format() {
        let h = home("marker");
        let home = h.0.to_str().unwrap();
        let wiki = h.0.join("Xenolith");
        fs::create_dir_all(&wiki).unwrap();
        let dir = wiki.to_str().unwrap();
        let mark = |text: &str| fs::write(wiki.join(MARKER_FILE), text).unwrap();
        let find = || find_context_dir(&env(&[]), home, "linux");
        let of = context_server_of;
        assert_eq!((read_marker(dir), find()), (None, Some(at(dir, "xenolith"))), "no marker: the lookup's");

        mark("\u{feff}{\n  \"format\": 1,\n  \"server\": \"ctx\"\n}\n");
        assert_eq!(read_marker(dir), Some(Marker { format: 1, server: Some("ctx".into()) }));
        assert_eq!((find(), of(dir)), (Some(at(dir, "ctx")), "ctx".to_string()), "the marker's, before the lookup's");

        // A server that isn't a name: the lookup's. The format still counts.
        mark("{\"format\":2,\"server\":\"my context\"}");
        assert_eq!(read_marker(dir), Some(Marker { format: 2, server: None }));
        assert_eq!(find(), Some(at(dir, "xenolith")));

        // Markers XenoNet can't take: as if there were none.
        for bad in [
            "{",
            "[]",
            "null",
            "{\"server\":\"ctx\"}",
            "{\"format\":\"1\",\"server\":\"ctx\"}",
            "{\"format\":0,\"server\":\"ctx\"}",
            "{\"format\":1.5,\"server\":\"ctx\"}",
            "{\"format\":9007199254740992,\"server\":\"ctx\"}",
        ] {
            mark(bad);
            assert_eq!((read_marker(dir), of(dir)), (None, "xenolith".to_string()), "{bad}");
        }
        fs::remove_file(wiki.join(MARKER_FILE)).unwrap();
        fs::create_dir(wiki.join(MARKER_FILE)).unwrap();
        assert_eq!(read_marker(dir), None, "a folder");
        fs::remove_dir(wiki.join(MARKER_FILE)).unwrap();
        let elsewhere = h.0.join("elsewhere.json");
        fs::write(&elsewhere, "{\"format\":1,\"server\":\"ctx\"}").unwrap();
        std::os::unix::fs::symlink(&elsewhere, wiki.join(MARKER_FILE)).unwrap();
        assert_eq!(read_marker(dir), None, "a link");
    }

    #[test]
    fn a_later_format_is_not_read() {
        assert_eq!(format_problem(CONTEXT_FORMAT), None);
        let problem = format_problem(2).unwrap();
        assert!(problem.contains("version 2") && problem.contains("reads version 1"), "{problem}");
    }

    #[test]
    fn xenoliths_tools_count_under_the_server_the_config_names() {
        assert!(is_context_call("xenolith", Some("anything"), None), "a known name, any tool");
        for tool in CONTEXT_TOOLS {
            assert!(is_context_call("ctx", Some(tool), Some("ctx")), "{tool}");
        }
        assert!(!is_context_call("ctx", Some("context_log"), None), "no name in the config");
        assert!(!is_context_call("ctx", Some("context_log"), Some("")));
        assert!(!is_context_call("ctx", Some("write_page"), Some("ctx")), "another of its tools");
        assert!(!is_context_call("ctx", None, Some("ctx")));
        assert!(!is_context_call("github", Some("context_log"), Some("ctx")), "another server");
    }
}
