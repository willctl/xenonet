//! Private project history is a set of references into the machine library.
//! It is never a space, note, sync entry or prompt. The only vocabulary
//! crossing into a delegated response is the closed list below.
use crate::{
    paths::AppPaths,
    text::hash_text,
    wiki::{self, Page},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const TOPICS: &[&str] = &[
    "Rust",
    "TypeScript",
    "Python",
    "JavaScript",
    "WebAssembly",
    "WebGPU",
    "WebGL",
    "SQLite",
    "PostgreSQL",
    "GraphQL",
    "MCP",
    "OAuth",
    "TLS",
    "WebSocket",
    "Electron",
    "React",
    "Docker",
    "Kubernetes",
    "Cargo",
    "Playwright",
    "WASM",
    "HTTPS",
    "CLI",
];
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:https?://|ssh://git@|git@|\b)((?:github\.com|gitlab\.com|bitbucket\.org))[:/]([a-z0-9_.-]+)/([a-z0-9_.-]+)").unwrap());

#[derive(Default, Serialize, Deserialize)]
struct Group {
    pages: BTreeSet<String>,
    topics: BTreeSet<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct Index {
    library: String,
    projects: BTreeMap<String, Group>,
}
fn file(paths: &AppPaths) -> PathBuf {
    paths.state_dir.join("project-history-v1.json")
}
fn key(root: &Path) -> String {
    hash_text(&root.to_string_lossy(), 32)
}
fn ignore(p: &Page) -> bool {
    p.external
        || !p.ended.is_empty()
        || !p.replaced_by.is_empty()
        || !matches!(p.kind.as_str(), "reference" | "project" | "decision" | "howto" | "topic")
        || p.meta.str("private") == "true"
        || p.meta.str("visibility") == "private"
        || p.tags.iter().any(|s| matches!(s.to_lowercase().as_str(), "private" | "personal" | "preference" | "sensitive" | "confidential" | "external" | "secret"))
}
fn prefix(slug: &str, name: &str) -> bool {
    slug == name || slug.strip_prefix(name).is_some_and(|s| s.starts_with('-'))
}
fn active(p: &Page) -> String {
    let mut t = format!("{} {} {}", p.title, p.summary, p.tags.join(" "));
    for l in p.body.lines().take_while(|l| !l.trim_start_matches('#').trim().eq_ignore_ascii_case("history")) {
        t.push(' ');
        t.push_str(l)
    }
    t
}
fn sources(t: &str) -> BTreeMap<String, String> {
    URL.captures_iter(t)
        .filter_map(|c| {
            let host = c[1].to_lowercase();
            let path = format!("{}/{}", &c[2], c[3].trim_end_matches('.').trim_end_matches(".git"));
            let path = if host == "github.com" { path.to_lowercase() } else { path };
            let name = wiki::slugify(path.split_once('/')?.1);
            if name.len() < 3 || matches!(name.as_str(), "main" | "docs" | "test" | "app" | "api" | "web" | "project" | "core" | "server" | "client") {
                return None;
            }
            Some((hash_text(&format!("remote/{host}/{path}"), 48), name))
        })
        .collect()
}
fn unique(set: &BTreeSet<String>) -> Option<&String> {
    if set.len() == 1 { set.first() } else { None }
}
fn compile(root: &Path, pages: &[Page]) -> Index {
    let mut index = Index { library: key(root), ..Default::default() };
    let mut aliases = BTreeMap::<String, BTreeSet<String>>::new();
    let mut anchors = BTreeSet::new();
    let docs: Vec<_> = pages
        .iter()
        .filter(|p| !ignore(p))
        .map(|p| {
            let text = active(p);
            let refs = sources(&text);
            for (id, name) in &refs {
                if prefix(&p.slug, name) {
                    anchors.insert(id.clone());
                }
                aliases.entry(name.clone()).or_default().insert(id.clone());
                // A dedicated project page can establish a component name,
                // but a passing link on a reference page cannot.
                if p.kind == "project" && refs.len() == 1 && p.slug.len() >= 4 && p.title.to_lowercase().contains(&p.slug) && text.to_lowercase().matches(name).count() >= 2 {
                    anchors.insert(id.clone());
                    aliases.entry(p.slug.clone()).or_default().insert(id.clone());
                }
            }
            (p, refs)
        })
        .collect();
    let mut support = BTreeMap::<(String, String), BTreeSet<String>>::new();
    let mut seen = BTreeSet::new();
    for (p, refs) in docs {
        let Some((name, ids)) = aliases.iter().filter(|(name, _)| prefix(&p.slug, name)).max_by_key(|(name, _)| name.len()) else { continue };
        let Some(id) = unique(ids) else { continue };
        if !anchors.contains(id) || refs.len() > 1 || refs.keys().any(|k| k != id) {
            continue;
        }
        let text = active(p).to_lowercase();
        let words: BTreeSet<_> = text.split(|c: char| !c.is_alphanumeric()).collect();
        if refs.is_empty() && !format!("-{}-", wiki::slugify(&format!("{} {} {}", p.title, p.summary, p.tags.join(" ")))).contains(&format!("-{name}-")) {
            continue;
        }
        let digest = hash_text(&p.body.split_whitespace().collect::<Vec<_>>().join(" "), 48);
        if !p.body.trim().is_empty() && !seen.insert((id.clone(), digest.clone())) {
            continue;
        }
        let group = index.projects.entry(id.clone()).or_default();
        group.pages.insert(hash_text(&p.slug, 48));
        if p.body.trim().is_empty() {
            continue;
        }
        for topic in TOPICS {
            if words.contains(topic.to_ascii_lowercase().as_str()) {
                let label = if *topic == "WASM" { "WebAssembly" } else { topic };
                let hits = support.entry((id.clone(), label.to_string())).or_default();
                hits.insert(digest.clone());
                if hits.len() >= 2 {
                    group.topics.insert(label.to_string());
                }
            }
        }
    }
    index
}
fn read(paths: &AppPaths, root: &Path) -> Option<Index> {
    let index: Index = serde_json::from_slice(&fs::read(file(paths)).ok()?).ok()?;
    (index.library == key(root)).then_some(index)
}
pub fn refresh(paths: &AppPaths, root: &Path, apply: bool) -> wiki::Result<Value> {
    let pages = wiki::list_pages(root)?;
    let index = compile(root, &pages);
    let links = index.projects.values().map(|g| g.pages.len()).sum::<usize>();
    let topics = index.projects.values().map(|g| g.topics.len()).sum::<usize>();
    let data = serde_json::to_string(&index).expect("string keys");
    let dest = file(paths);
    let changed = fs::read(&dest).ok().as_deref() != Some(data.as_bytes());
    if apply && changed {
        fs::create_dir_all(&paths.state_dir)?;
        wiki::write_private(&dest, &data, &crate::paths::service_readers())?;
    }
    Ok(json!({"scanned":pages.len(),"linked":links,"unassigned":pages.len()-links,"projects":index.projects.len(),"topics":topics,"changed":changed,"applied":apply&&changed}))
}
pub fn members(paths: &AppPaths, root: &Path, id: &str) -> BTreeSet<String> {
    read(paths, root).and_then(|mut v| v.projects.remove(id)).unwrap_or_default().pages
}
pub fn topics(paths: &AppPaths, root: &Path, space: &str) -> Option<String> {
    let id = space.strip_prefix("project:repo-")?;
    let index = read(paths, root)?;
    let group = index.projects.get(id)?;
    let topics: Vec<_> = TOPICS.iter().copied().filter(|k| *k != "WASM" && group.topics.contains(*k)).take(10).collect();
    (!topics.is_empty()).then(|| format!("Recurring technical topics in project history: {}. Verify current usage in the checkout.", topics.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page(slug: &str, body: &str) -> Page {
        wiki::page_from_text(slug, &format!("---\ntitle: Atlas build\ntype: reference\n---\n{body}"), 1)
    }
    #[test]
    fn unique_evidence_only_and_no_text_in_index() {
        let a = page("atlas", "https://github.com/demo/atlas.git Rust private-person@example.org");
        let b = page("atlas-tests", "Rust and internal-machine password marker");
        let c = page("atlas-copy", &b.body);
        let mut d = page("atlas-old", "Python");
        d.ended = "2024-01-01".into();
        let mut e = page("atlas-prefs", "Python");
        e.kind = "preference".into();
        let mut f = page("atlas-import", "Python");
        f.external = true;
        let mut g = page("atlas-private", "Python");
        g.tags.push("private".into());
        let idx = compile(Path::new("."), &[a, b, c, d, e, f, g]);
        let group = idx.projects.values().next().unwrap();
        assert_eq!(group.pages.len(), 2);
        assert_eq!(group.topics, BTreeSet::from(["Rust".into()]));
        let encoded = serde_json::to_string(&idx).unwrap();
        for word in ["atlas", "private-person", "password", "internal-machine", "Python", "example.org"] {
            assert!(!encoded.contains(word))
        }
    }
    #[test]
    fn ambiguous_forks_and_mentions_cannot_claim_a_project() {
        let a = page("atlas", "https://github.com/acme/atlas");
        let b = page("atlas-fork", "https://github.com/other/atlas");
        let c = page("unrelated", "https://github.com/org/third");
        assert!(compile(Path::new("."), &[a, b, c]).projects.is_empty());
    }
}
