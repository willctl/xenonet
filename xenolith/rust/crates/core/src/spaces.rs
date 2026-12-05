//! Spaces: shared context kept apart, one folder each, for a project, an identity, an actor or a
//! machine. The configured folder is this machine's own space (machine:local), so a folder from before
//! spaces is that space as it is. Every other space has the same layout in `spaces/<kind>/<name>/` under it.
//!
//! Space ids read like selector terms (access.rs): `project:atlas`, `identity:adal`,
//! `actor:hermes`, `machine:local`. Names are lowercase, so an id is one folder on every OS. A
//! second space of the same kind and name, from another Xenolith, lives beside the first as
//! `<name>~<six characters of its spc_>` (`project:atlas~abc234`; chains.rs); its chain's own name
//! is still the plain one.
//! Reads of the machine space never reach into `spaces/` (wiki::read_section refuses the path),
//! so a grant on one space never shows another.

use crate::wiki::{self, Result, wiki_err};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const KINDS: [&str; 4] = ["project", "identity", "actor", "machine"];
/// The folder under the machine space that holds every other space.
pub const SPACES_DIR: &str = "spaces";
/// This machine's own space: the configured wiki folder.
pub const LOCAL: &str = "local";

static NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]{0,63}(~[a-z2-7]{6})?$").unwrap());

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SpaceId {
    pub kind: String,
    pub name: String,
}

impl SpaceId {
    /// "project:atlas" (any case) as a space id; an error says what a space id looks like.
    pub fn parse(text: &str) -> Result<SpaceId> {
        let t = text.trim().to_lowercase();
        let Some((kind, name)) = t.split_once(':') else {
            return wiki_err(format!("\"{}\" is not a space: use project:<name>, identity:<name>, actor:<slug> or machine:local.", text.trim()));
        };
        if !KINDS.contains(&kind) {
            return wiki_err(format!("\"{kind}\" is not a kind of space: use project, identity, actor or machine."));
        }
        if !NAME_RE.is_match(name) || name.contains("..") {
            return wiki_err(format!(
                "\"{name}\" is not a space name: lowercase letters, digits, '.', '_' and '-', starting with a letter or digit, up to 64 (and, for a second space of that name, ~ and six more)."
            ));
        }
        Ok(SpaceId { kind: kind.into(), name: name.into() })
    }

    pub fn local() -> SpaceId {
        SpaceId { kind: "machine".into(), name: LOCAL.into() }
    }

    pub fn is_local(&self) -> bool {
        self.kind == "machine" && self.name == LOCAL
    }

    /// The name without the `~…` a second space of that name carries: the name its chain has.
    pub fn base_name(&self) -> &str {
        self.name.split_once('~').map_or(&self.name, |(n, _)| n)
    }
}

impl std::fmt::Display for SpaceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.kind, self.name)
    }
}

/// Where a space's wiki lives: the root itself for machine:local.
pub fn space_dir(root: &Path, id: &SpaceId) -> PathBuf {
    if id.is_local() { root.to_path_buf() } else { root.join(SPACES_DIR).join(&id.kind).join(&id.name) }
}

/// A space folder that is really there: a directory, not a link to one elsewhere.
fn real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

pub fn exists(root: &Path, id: &SpaceId) -> bool {
    if id.is_local() {
        return root.is_dir();
    }
    real_dir(&root.join(SPACES_DIR)) && real_dir(&root.join(SPACES_DIR).join(&id.kind)) && real_dir(&space_dir(root, id))
}

/// Every space under `root`: machine:local first, then the others by kind and name. Folders that
/// are not valid ids, and links, are left out.
pub fn list(root: &Path) -> Vec<SpaceId> {
    let mut out = vec![SpaceId::local()];
    let base = root.join(SPACES_DIR);
    if !real_dir(&base) {
        return out;
    }
    let mut rest = vec![];
    for kind in KINDS {
        let kdir = base.join(kind);
        if !real_dir(&kdir) {
            continue;
        }
        for e in fs::read_dir(&kdir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Ok(id) = SpaceId::parse(&format!("{kind}:{name}"))
                && id.name == name
                && !id.is_local()
                && real_dir(&e.path())
            {
                rest.push(id);
            }
        }
    }
    rest.sort();
    out.extend(rest);
    out
}

/// Creates a space's folder and wiki skeleton (as wiki::ensure_wiki does for the root), and returns
/// its folder. Creating one that exists changes nothing.
pub fn create(root: &Path, id: &SpaceId) -> Result<PathBuf> {
    // Every space lives under this machine's, which comes first.
    wiki::ensure_wiki(root)?;
    if id.is_local() {
        return Ok(root.to_path_buf());
    }
    for p in [root.join(SPACES_DIR), root.join(SPACES_DIR).join(&id.kind)] {
        if fs::symlink_metadata(&p).is_ok_and(|m| !m.is_dir()) {
            return wiki_err(format!("Refused: {} is not a folder.", wiki::disp(&p)));
        }
    }
    let dir = wiki::confined_path(root, &space_dir(root, id))?;
    if fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        return wiki_err(format!("Refused: {} is not a folder.", wiki::disp(&dir)));
    }
    fs::create_dir_all(&dir)?;
    wiki::ensure_skeleton(&dir)?;
    Ok(dir)
}

/// The space a path in the root's `spaces/` folder belongs to, for refusing such paths in the root.
pub fn is_spaces_path(rel: &str) -> bool {
    rel.replace('\\', "/").trim_start_matches("./").split('/').next().is_some_and(|first| first.eq_ignore_ascii_case(SPACES_DIR))
}

// ---------------------------------------------------------------- this machine's default space

/// config.json's key for the space a call works in when it names none.
pub const DEFAULT_KEY: &str = "defaultSpace";

/// config.json's `defaultSpace`, checked against what this machine holds. A machine that follows
/// another's `machine:local` holds it under a suffixed address (`machine:local~l5goue`), and sets
/// that address here so a call that names no space reads and writes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultSpace {
    /// No `defaultSpace`: calls with no space go to machine:local.
    Unset,
    /// A space this machine holds (curates or follows, with its folder here).
    Held(SpaceId),
    /// A value that isn't a space, or names one this machine doesn't hold: calls fall back to
    /// machine:local, and `why` says what is wrong, for doctor and context_start.
    Unusable { text: String, why: String },
}

impl DefaultSpace {
    /// Reads the key out of config.json's JSON. A default is never started: a space with no
    /// folder here counts as one this machine doesn't hold.
    pub fn from_config(root: &Path, config: &serde_json::Value) -> DefaultSpace {
        let text = match &config[DEFAULT_KEY] {
            serde_json::Value::Null => return DefaultSpace::Unset,
            serde_json::Value::String(s) if s.trim().is_empty() => return DefaultSpace::Unset,
            serde_json::Value::String(s) => s.trim().to_string(),
            other => return DefaultSpace::Unusable { text: other.to_string(), why: "it must be a space address in text".into() },
        };
        match SpaceId::parse(&text) {
            Err(e) => DefaultSpace::Unusable { text, why: e.to_string() },
            Ok(id) if exists(root, &id) => DefaultSpace::Held(id),
            Ok(_) => DefaultSpace::Unusable { text, why: "this machine neither curates nor follows a space at that address".into() },
        }
    }

    /// The usable default, if there is one.
    pub fn space(&self) -> Option<&SpaceId> {
        match self {
            DefaultSpace::Held(id) => Some(id),
            _ => None,
        }
    }

    /// What is wrong with the setting, in a sentence.
    pub fn problem(&self) -> Option<String> {
        match self {
            DefaultSpace::Unusable { text, why } => Some(format!("config.json's {DEFAULT_KEY} \"{text}\" is not usable ({why}); calls that name no space use machine:local")),
            _ => None,
        }
    }
}

/// This machine's default space, read from config.json now (never cached, so a change takes
/// effect in a running service at once).
pub fn default_here(root: &Path) -> DefaultSpace {
    DefaultSpace::from_config(root, &wiki::read_config(&crate::paths::process_env()).unwrap_or_default())
}

/// Sets (or, with None, clears) `defaultSpace` in config.json, keeping every other key. Refuses a
/// space this machine doesn't hold. Returns the file written.
pub fn set_default(env: &crate::paths::Env, root: &Path, space: Option<&SpaceId>) -> Result<PathBuf> {
    if let Some(id) = space.filter(|id| !exists(root, id)) {
        return wiki_err(format!("{id} isn't held here: this machine neither curates nor follows it (`xenolith spaces` lists what it holds)."));
    }
    let file = wiki::config_path(env);
    let mut config = wiki::read_config(env)?;
    match space {
        Some(id) => config[DEFAULT_KEY] = serde_json::Value::String(id.to_string()),
        None => {
            config.as_object_mut().map(|o| o.remove(DEFAULT_KEY));
        }
    }
    wiki::atomic_write(&file, &format!("{}\n", serde_json::to_string_pretty(&config).unwrap_or_default()), None, None)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::random_hex;

    #[test]
    fn ids_parse_lowercase_and_refuse_what_is_not_a_folder_name() {
        assert_eq!(SpaceId::parse("Project:XenoNet").unwrap().to_string(), "project:xenonet");
        assert_eq!(SpaceId::parse(" actor:hermes ").unwrap(), SpaceId { kind: "actor".into(), name: "hermes".into() });
        assert!(SpaceId::parse("machine:local").unwrap().is_local());
        let second = SpaceId::parse("project:atlas~abc234").unwrap();
        assert_eq!((second.name.as_str(), second.base_name()), ("atlas~abc234", "atlas"));
        assert!(!SpaceId::parse("machine:local~abc234").unwrap().is_local());
        for bad in [
            "xenonet",
            "app:claude",
            "project:",
            "project:../x",
            "project:a/b",
            "project:-x",
            "project:a b",
            "project:.hidden",
            "project:a..b",
            "project:a~",
            "project:a~abc",
            "project:a~abc2345",
            "project:a~abc189",
            "project:~abc234",
        ] {
            assert!(SpaceId::parse(bad).is_err(), "{bad}");
        }
        assert!(SpaceId::parse(&format!("project:{}", "a".repeat(65))).is_err());
    }

    #[test]
    fn spaces_live_under_the_root_and_list_in_order() {
        let root = std::env::temp_dir().join(format!("xenolith-spaces-{}", random_hex(8)));
        fs::create_dir_all(&root).unwrap();
        assert_eq!(list(&root), vec![SpaceId::local()]);
        let atlas = SpaceId::parse("project:atlas").unwrap();
        let dir = create(&root, &atlas).unwrap();
        assert!(dir.ends_with("spaces/project/atlas"));
        assert!(dir.join("pages").is_dir() && dir.join("PROTOCOL.md").is_file());
        create(&root, &SpaceId::parse("actor:hermes").unwrap()).unwrap();
        fs::create_dir_all(root.join("spaces/project/Not-An-Id")).unwrap();
        fs::create_dir_all(root.join("spaces/other/x")).unwrap();
        let names: Vec<String> = list(&root).iter().map(ToString::to_string).collect();
        assert_eq!(names, ["machine:local", "actor:hermes", "project:atlas"]);
        assert!(exists(&root, &atlas));
        assert!(!exists(&root, &SpaceId::parse("project:nope").unwrap()));
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_space_folder_is_not_a_space() {
        let base = std::env::temp_dir().join(format!("xenolith-spaces-link-{}", random_hex(8)));
        let (root, outside) = (base.join("wiki"), base.join("outside"));
        fs::create_dir_all(root.join("spaces/project")).unwrap();
        fs::create_dir_all(outside.join("pages")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("spaces/project/elsewhere")).unwrap();
        let id = SpaceId::parse("project:elsewhere").unwrap();
        assert!(!exists(&root, &id));
        assert_eq!(list(&root), vec![SpaceId::local()]);
        assert!(create(&root, &id).is_err(), "creating through the link is refused");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn spaces_paths_are_recognised_however_they_are_written() {
        for p in ["spaces/project/x/pages/a.md", "./spaces", "Spaces/x", "spaces\\project\\x"] {
            assert!(is_spaces_path(p), "{p}");
        }
        for p in ["pages/spaces.md", "log/2026", "spacesuit.md"] {
            assert!(!is_spaces_path(p), "{p}");
        }
    }

    fn with_followed(root: &Path) -> SpaceId {
        let followed = SpaceId::parse("machine:local~l5goue").unwrap();
        create(root, &followed).unwrap();
        followed
    }

    #[test]
    fn the_default_is_a_held_space_and_anything_else_says_why() {
        use serde_json::json;
        let root = std::env::temp_dir().join(format!("xenolith-default-{}", random_hex(8)));
        fs::create_dir_all(&root).unwrap();
        let followed = with_followed(&root);
        let of = |v: serde_json::Value| DefaultSpace::from_config(&root, &v);
        assert_eq!(of(json!({})), DefaultSpace::Unset);
        assert_eq!(of(json!({ "defaultSpace": "  " })), DefaultSpace::Unset, "empty is unset");
        assert_eq!(of(json!({ "defaultSpace": "Machine:Local~L5GOUE" })).space(), Some(&followed), "any case, as a space id reads");
        assert_eq!(of(json!({ "defaultSpace": "machine:local" })).space(), Some(&SpaceId::local()));
        for bad in [json!("project:missing"), json!("machine:local~abc234"), json!("not a space"), json!("project:../x"), json!(7), json!(["machine:local"])] {
            let d = of(json!({ "defaultSpace": bad }));
            assert_eq!(d.space(), None, "{bad}");
            assert!(d.problem().is_some_and(|p| p.contains("defaultSpace") && p.contains("machine:local")), "{bad}: {:?}", d.problem());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn setting_the_default_keeps_the_other_keys_and_refuses_a_space_not_held() {
        let base = std::env::temp_dir().join(format!("xenolith-default-set-{}", random_hex(8)));
        let (root, home) = (base.join("wiki"), base.join("home"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("config.json"), r#"{"writeMode":"curated","sync":{"mdns":true}}"#).unwrap();
        let env: crate::paths::Env = [("XENOLITH_HOME".to_string(), home.to_string_lossy().into_owned())].into();
        let followed = with_followed(&root);
        let missing = SpaceId::parse("project:missing").unwrap();
        assert!(set_default(&env, &root, Some(&missing)).is_err());
        assert!(wiki::read_config(&env).unwrap().get(DEFAULT_KEY).is_none(), "a refusal writes nothing");
        set_default(&env, &root, Some(&followed)).unwrap();
        let c = wiki::read_config(&env).unwrap();
        assert_eq!((c["defaultSpace"].as_str(), c["writeMode"].as_str(), c["sync"]["mdns"].as_bool()), (Some("machine:local~l5goue"), Some("curated"), Some(true)));
        set_default(&env, &root, None).unwrap();
        let c = wiki::read_config(&env).unwrap();
        assert!(c.get(DEFAULT_KEY).is_none() && c["writeMode"] == "curated");
        fs::remove_dir_all(&base).unwrap();
    }
}
