//! What a run in a cell brought back, as the person looks at it and takes it
//! in: the diff of the result against what was staged, the apply that writes
//! it into the project folder, the discard, and the sweep of old runs
//! (docs/design/confinement.md, "A run in a cell").
//!
//! Nothing here trusts the result: it is what a program in a cell wrote. The
//! apply checks the whole change before it writes a file, writes only what
//! the manifest says the person's folder still holds unchanged, and goes
//! to each destination one folder at a time without following a link.

use super::claude::Manifest;
use super::nofollow;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A run's record folder, read: `record.json`, `manifest.json` and where
/// the project and the result are.
#[derive(Debug)]
pub struct RunFiles {
    pub id: String,
    pub dir: PathBuf,
    pub record: Value,
    pub manifest: Manifest,
    pub project: PathBuf,
    pub project_id: Option<(u64, u64)>,
    pub result: PathBuf,
    /// Set when an apply of this run began and never ended: what it may have
    /// changed and where the originals are, in words.
    pub interrupted: Option<String>,
}

/// How a file differs from what was staged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Added,
    Changed,
    Removed,
}

/// One file's change, every name and line shown escaped.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FileDiff {
    pub path: String,
    pub kind: Kind,
    pub binary: bool,
    pub bytes: u64,
    /// The diff doesn't hold this file's whole change as text. A file is shown
    /// only when the diff has a real unified diff of it, an added text file
    /// whole, or it is a removed file; every other case is hidden, whatever the reason.
    pub hidden: bool,
    /// A unified diff for a text file, whole for an added or removed one;
    /// "binary, N bytes" for any other. Escaped, never raw.
    pub text: String,
    /// The SHA-256 of the file an apply would write (hex), or of the one it
    /// would remove. In the digest, not on the wire: what the person is
    /// shown is bound to these exact bytes, whatever the text says.
    #[serde(skip)]
    pub sha256: String,
    /// The permission bits an apply would give the file it writes (0 for a removal).
    #[serde(skip)]
    pub mode: u32,
}

/// A path the apply would not write, and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Refusal {
    pub path: String,
    pub why: String,
    /// A config path or a file staging leaves out: it stays in the result
    /// folder for the person to copy by hand.
    pub held: bool,
}

/// What an apply did.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Applied {
    /// Whether anything was written: false when any path was refused
    /// (unless the person said to leave the held ones out).
    pub done: bool,
    pub wrote: Vec<String>,
    pub removed: Vec<String>,
    pub refused: Vec<Refusal>,
    /// Text files whose change the diff can't show (binary or too large
    /// now): nothing was written until the person asks for them by name.
    pub hidden: Vec<String>,
    /// Paths a failed apply could not put back: they are written, and the
    /// original of each is kept beside it (named in the entry).
    pub partial: Vec<String>,
    /// Backup files beside the person's that could not be removed after a
    /// good apply: safe to delete by hand.
    pub leftover: Vec<String>,
}

/// What an apply is asked to do.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Write the rest when only held paths (config, what staging leaves out) were refused.
    pub leave_held_out: bool,
    /// Write the files whose change the diff can't show too, given as the
    /// names the diff marks hidden: the apply refuses unless they are exactly those.
    pub with_hidden: Option<Vec<String>>,
    /// The digest of the listing the person looked at (`diff`'s): at least its
    /// first 16 hex characters. The apply refuses without it, and when the change
    /// it would write is not the one that digest names.
    pub seen: Option<String>,
}

/// A run's id is a name: `cell_` and letters, digits, `-` and `_`.
fn id_ok(id: &str) -> bool {
    id.strip_prefix("cell_").is_some_and(|rest| !rest.is_empty() && rest.len() < 80 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// Reads run `id`'s record folder under `runs`.
pub fn open(runs: &Path, id: &str) -> Result<RunFiles, String> {
    if !id_ok(id) {
        return Err(format!("{} is not a cell run's id", escape(id)));
    }
    let dir = runs.join(id);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{id} has no {name} ({e}): it may have been discarded"));
    let record: Value = serde_json::from_str(&read("record.json")?).map_err(|e| format!("{id}'s record can't be read: {e}"))?;
    let manifest: Manifest =
        serde_json::from_str(&read("manifest.json").map_err(|_| format!("{id} left no result to look at: it {}", record["state"].as_str().unwrap_or("did not finish")))?)
            .map_err(|e| format!("{id}'s manifest can't be read: {e}"))?;
    let text = |k: &str| record[k].as_str().map(PathBuf::from);
    let project = text("project").or_else(|| text("folder")).ok_or_else(|| format!("{id}'s record doesn't say which folder it came from"))?;
    let result = text("result").ok_or_else(|| format!("{id} left no result folder"))?;
    let project_id = record["projectId"].as_array().and_then(|a| Some((a.first()?.as_u64()?, a.get(1)?.as_u64()?)));
    let interrupted = interrupted_note(&dir, id);
    Ok(RunFiles { id: id.to_owned(), dir, record, manifest, project, project_id, result, interrupted })
}

/// A name or a line as one safe line: control characters and the invisible
/// ones that reorder or hide text shown as `\x1b`, `\u{202e}` and the like.
pub fn escape(text: &str) -> String {
    xenonet_text::shown::escape(text, false)
}

/// One file of the change, before it is shown or written.
struct Change {
    rel: String,
    kind: Kind,
    /// The result's file, for an added or a changed one.
    from: Option<PathBuf>,
    exec: bool,
    /// The manifest's entry, for a changed or a removed one.
    was: Option<super::claude::Entry>,
    /// The SHA-256 of the result's file, for an added or a changed one: what the listing
    /// was judged on, and what an apply must find in the file it copies.
    sha256: String,
}

/// The files of the result as (path, absolute path, executable), each a
/// plain file; anything else in it is an error for the whole result.
fn result_files(result: &Path) -> Result<Vec<(String, PathBuf, bool)>, String> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf, bool)>) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let io = |e: std::io::Error| format!("the result couldn't be read: {e}");
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_str().map(str::to_owned).ok_or("the result has a name that isn't text, so it is not taken in")?;
            let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let meta = std::fs::symlink_metadata(entry.path()).map_err(io)?;
            if meta.is_dir() {
                walk(&entry.path(), &rel, out)?;
            } else if meta.is_file() {
                out.push((rel, entry.path(), meta.permissions().mode() & 0o111 != 0));
            } else {
                return Err(format!("the result holds {}, which is not a plain file or folder, so none of it is taken in", escape(&rel)));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(result, "", &mut out)?;
    out.sort();
    Ok(out)
}

/// What the result changed against the manifest. A top-level `.git` of the
/// manifest is not a removal: the run's own is taken out before copy-out.
fn changes_of(run: &RunFiles) -> Result<Vec<Change>, String> {
    let files = result_files(&run.result)?;
    let hashes: std::collections::BTreeMap<String, super::claude::Entry> =
        super::shared::files_of(&run.result).map_err(|e| format!("the result couldn't be read: {e}"))?.into_iter().map(|e| (e.path.clone(), e)).collect();
    let was: std::collections::BTreeMap<&str, &super::claude::Entry> = run.manifest.files.iter().map(|e| (e.path.as_str(), e)).collect();
    let mut out = Vec::new();
    for (rel, abs, exec) in files {
        match (was.get(rel.as_str()), hashes.get(&rel)) {
            (None, now) => {
                let sha256 = now.map(|e| e.sha256.clone()).unwrap_or_default();
                out.push(Change { rel, kind: Kind::Added, from: Some(abs), exec, was: None, sha256 });
            }
            (Some(w), Some(now)) if w.sha256 != now.sha256 => {
                out.push(Change { rel, kind: Kind::Changed, from: Some(abs), exec, was: Some((*w).clone()), sha256: now.sha256.clone() });
            }
            _ => {}
        }
    }
    let kept: std::collections::BTreeSet<&str> = hashes.keys().map(String::as_str).collect();
    for e in &run.manifest.files {
        if !kept.contains(e.path.as_str()) && e.path != ".git" && !e.path.starts_with(".git/") {
            out.push(Change { rel: e.path.clone(), kind: Kind::Removed, from: None, exec: false, was: Some(e.clone()), sha256: e.sha256.clone() });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// The project folder, opened from the path the run was staged from, if it
/// is still that folder: not a link, and the same device and inode.
fn project_dir(run: &RunFiles) -> Result<nofollow::Dir, String> {
    let not = || format!("{} is not the folder this run was staged from any more, so nothing is changed in it", escape(&run.project.to_string_lossy()));
    let meta = std::fs::symlink_metadata(&run.project).map_err(|_| not())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(not());
    }
    let want = run.project_id.ok_or_else(|| format!("{}'s record doesn't say which folder it was staged from, so nothing is changed in it", run.id))?;
    let root = nofollow::Dir::open_root(&run.project).map_err(|_| not())?;
    if root.ident().ok() != Some(want) {
        return Err(not());
    }
    Ok(root)
}

/// The folders of the project that are config and so never walked into: by
/// device and inode, whatever name they are reached by.
fn protected_in(project: &Path) -> Vec<nofollow::Ident> {
    use std::os::unix::fs::MetadataExt;
    let mut found = Vec::new();
    let mut add = |p: &Path| {
        if let Ok(m) = std::fs::metadata(p) {
            if m.is_dir() {
                found.push((m.dev(), m.ino()));
            }
        }
    };
    if let Ok(entries) = std::fs::read_dir(project) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if CONFIG_FOLDERS.contains(&name.as_str()) || xenonet_adapter::instructions::FOLDERS.contains(&name.as_str()) {
                add(&e.path());
            }
            if name == ".github" {
                if let Ok(inner) = std::fs::read_dir(e.path()) {
                    for i in inner.flatten().filter(|i| is_github_config(&i.file_name().to_string_lossy().to_lowercase())) {
                        add(&i.path());
                    }
                }
            }
        }
    }
    found
}

/// Folders (at any depth, in any letter case) that hold config: what runs
/// on the person's machine, or what an agent is told to do.
const CONFIG_FOLDERS: &[&str] = &[".git", ".claude", ".codex", ".agents", ".grok", ".husky", ".vscode", ".devcontainer", ".cursor", ".gemini", ".zed", ".idea", ".mise"];

/// Whether `name`, in `.github`, is config: the workflows, and what an agent
/// is told or runs (`instructions::GITHUB`, the one list of those).
fn is_github_config(name: &str) -> bool {
    name == "workflows" || xenonet_adapter::instructions::GITHUB.contains(&name)
}

/// Files (at any depth, in any letter case) that are config, spelled as
/// they usually are: a name is matched here in its folded form, and a
/// destination is also compared with these by device and inode.
const CONFIG_FILES: &[&str] = &[
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "GEMINI.md",
    ".mcp.json",
    ".gitmodules",
    ".gitattributes",
    ".envrc",
    ".npmrc",
    ".yarnrc.yml",
    ".pre-commit-config.yaml",
    ".cursorrules",
    "lefthook.yml",
    "lefthook.yaml",
    "mise.toml",
    ".mise.toml",
    ".tool-versions",
    "mise.local.toml",
    ".mise.local.toml",
    ".lefthook.yml",
    ".lefthook.yaml",
    "lefthook-local.yml",
    "lefthook-local.yaml",
    "lefthook.json",
    "lefthook.toml",
    ".lefthook.json",
    ".lefthook.toml",
    ".devcontainer.json",
    "AGENTS.override.md",
    ".yarnrc",
    ".pnpmfile.cjs",
    "bunfig.toml",
    "rust-toolchain",
    "rust-toolchain.toml",
];

/// The folders the walk refuses by identity at every depth: the config
/// folders, and the ones of `.github` and `.config` that hold config
/// (`is_github_config` spelled out, since the walk takes names; a test holds
/// the two together).
fn config_guard() -> Vec<&'static str> {
    let mut g = CONFIG_FOLDERS.to_vec();
    g.extend(xenonet_adapter::instructions::FOLDERS);
    g.extend([".github/workflows", ".github/instructions", ".github/prompts", ".github/agents", ".github/hooks", ".github/copilot", ".github/skills", ".config/mise"]);
    g
}

/// A name as a case-insensitive volume reads it: Unicode's compatibility
/// form, lower case, and `ß` as `ss`. APFS folds `ſ` to `s`, `ﬁ` to `fi` and
/// `ß` to `ss`, which `to_lowercase` leaves alone.
fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    name.nfkc().collect::<String>().to_lowercase().replace('ß', "ss")
}

/// Why a path is never written back, if it isn't: `(why, held)`, held when
/// it is config or left out at staging, which the person copies by hand.
fn path_problem(rel: &str) -> Option<(String, bool)> {
    let comps: Vec<&str> = rel.split('/').collect();
    if comps.iter().any(|c| c.is_empty() || *c == "." || *c == "..") {
        return Some(("is not a path inside the project folder".into(), false));
    }
    if rel.chars().any(super::unsafe_char) {
        return Some(("has a control or invisible formatting character in its name, which could be shown as another name".into(), false));
    }
    // A letter a case-insensitive disk folds into another (`ſ`, `ﬁ`, `ß`) could spell a
    // config name that no list here would match: such a name is never written.
    if comps.iter().any(|c| folded(c) != c.to_lowercase()) {
        return Some(("has a letter that a case-insensitive disk reads as another (such as ſ, ﬁ or ß), so it could name a config file as that disk sees it".into(), false));
    }
    let lower = rel.to_lowercase();
    let patterns: Vec<String> = xenonet_engine::confine::COPY_EXCLUDE.iter().map(|p| (*p).to_owned()).collect();
    if super::excluded(rel, &patterns) || super::excluded(&lower, &patterns) {
        return Some(("is one staging leaves out (it can hold secrets, or what git runs on its own), so it isn't taken in".into(), true));
    }
    let low: Vec<&str> = lower.split('/').collect();
    let files: Vec<String> = CONFIG_FILES.iter().map(|f| f.to_lowercase()).chain(xenonet_adapter::instructions::FILES.iter().map(|f| (*f).to_string())).collect();
    let config = low.iter().enumerate().any(|(i, c)| {
        CONFIG_FOLDERS.contains(c)
            || xenonet_adapter::instructions::FOLDERS.contains(c)
            || (i + 1 == low.len() && files.iter().any(|f| f == c))
            || (*c == ".cargo" && low.get(i + 1).is_some_and(|n| n.starts_with("config")))
            || (*c == ".github" && low.get(i + 1).is_some_and(|n| is_github_config(n)))
            || (*c == ".config"
                && (low.get(i + 1) == Some(&"mise") || (i + 2 == low.len() && low.get(i + 1).is_some_and(|n| ["mise.toml", "lefthook.yml", "lefthook.yaml"].contains(n)))))
    });
    config.then(|| ("is config, which can change what runs on your machine, so it isn't written for you: it stays in the result folder for you to copy by hand".into(), true))
}

/// The SHA-256 of `bytes`, as hex.
fn sha_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    sha_hex_of(&Sha256::digest(bytes))
}

/// A digest's bytes as hex.
fn sha_hex_of(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    digest.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The SHA-256 of a file, read in blocks.
fn sha_of(file: &mut std::fs::File) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    use std::io::Read as _;
    let (mut hash, mut block) = (Sha256::new(), [0u8; 16 * 1024]);
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    Ok(hash.finalize().iter().fold(String::new(), |mut h, b| {
        let _ = write!(h, "{b:02x}");
        h
    }))
}

const CONFIG_ALIAS: &str = "is the same file as a config file of your project, whatever it is called, so it isn't written for you";

/// Whether the file with identity `id` in `dir` is one of the config files
/// that folder holds, by device and inode: a name that a case-insensitive
/// volume folds into `AGENTS.md`, or a hard link to it, is that file.
fn is_config_file(dir: &nofollow::Dir, id: nofollow::Ident) -> bool {
    CONFIG_FILES.iter().chain(xenonet_adapter::instructions::CANONICAL.iter()).any(|f| matches!(dir.stat(f), Ok(Some(s)) if s.is == nofollow::Is::File && s.ident == id))
}

/// Why `name` in `dir` isn't what the manifest staged (None when it is):
/// not a plain file, or its hash is not the manifest's.
fn host_differs(dir: &nofollow::Dir, name: &str, was: &super::claude::Entry) -> Option<String> {
    match dir.stat(name) {
        Ok(Some(s)) if s.is == nofollow::Is::File && is_config_file(dir, s.ident) => return Some(CONFIG_ALIAS.into()),
        Ok(Some(s)) if s.is == nofollow::Is::File => {}
        Ok(Some(s)) if s.is == nofollow::Is::Link => return Some("is a link in your folder now, and a link is never written through".into()),
        Ok(Some(_)) => return Some("is not a plain file in your folder now".into()),
        Ok(None) => return Some("is gone from your folder since it was staged (it changed since staging)".into()),
        Err(e) => return Some(format!("could not be read in your folder: {e}")),
    }
    match dir.open_file(name).and_then(|mut f| sha_of(&mut f)) {
        Ok(h) if h == was.sha256 => None,
        Ok(_) => Some("has changed since staging: your copy is not the one the run began from".into()),
        Err(e) => Some(format!("could not be read in your folder: {e}")),
    }
}

fn refusal(rel: &str, why: &str, held: bool) -> Refusal {
    Refusal { path: escape(rel), why: why.to_owned(), held }
}

/// Checks one change against the person's folder, which is untouched.
fn check_one(root: &nofollow::Dir, protected: &[nofollow::Ident], c: &Change) -> Option<Refusal> {
    let refuse = |why: &str, held: bool| Some(refusal(&c.rel, why, held));
    if let Some((why, held)) = path_problem(&c.rel) {
        return refuse(&why, held);
    }
    let comps: Vec<&str> = c.rel.split('/').collect();
    let (name, parents) = comps.split_last().map_or(("", &[][..]), |(n, p)| (*n, p));
    let dir = match root.walk(parents, protected, false, &config_guard()) {
        Ok(d) => Some(d),
        Err(e) if e.missing && c.kind == Kind::Added => None,
        Err(e) if e.missing => return refuse("is not in your folder any more, so it can't be compared with what was staged", false),
        Err(e) => return refuse(&e.why, false),
    };
    match (c.kind, dir) {
        (Kind::Added, None) => None,
        (Kind::Added, Some(d)) => match d.stat(name) {
            Ok(None) => None,
            Ok(Some(_)) => refuse("is already in your folder, and it isn't in the manifest: the run never saw it, so it isn't replaced", false),
            Err(e) => refuse(&format!("could not be read in your folder: {e}"), false),
        },
        (_, Some(d)) => c.was.as_ref().and_then(|w| host_differs(&d, name, w)).and_then(|why| refuse(&why, false)),
        (_, None) => refuse("is not in your folder any more", false),
    }
}

/// The most text a whole diff holds; after it the rest of the files are
/// listed by name, kind and size only.
const DIFF_MAX: usize = 8 * 1024 * 1024;

pub use super::FILES_MAX;

/// What a person is shown of a run's change: every file added, changed and
/// removed, up to [`FILES_MAX`] of them, how many more there were, and the
/// digest of exactly this listing, which an apply must carry.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Listing {
    pub files: Vec<FileDiff>,
    pub more: usize,
    pub digest: String,
}

/// The run's change as a diff: see [`Listing`].
#[cfg(test)]
pub fn diff(run: &RunFiles) -> Result<Vec<FileDiff>, String> {
    diff_listing(run).map(|l| l.files)
}

/// The listing of the run's change: its files, how many more it changed than it lists, and the digest.
pub fn diff_listing(run: &RunFiles) -> Result<Listing, String> {
    listing_with(run, DIFF_MAX)
}

fn listing_with(run: &RunFiles, cap: usize) -> Result<Listing, String> {
    let changes = changes_of(run)?;
    // The old text comes from the person's folder, and only while it is still
    // what was staged: the manifest holds hashes, not text. A change that can't be
    // compared with it isn't shown at all.
    let root = project_dir(run)?;
    listing_of(&changes, &root, cap)
}

/// The listing of `changes`: the one the person sees and the one an apply
/// recomputes under its locks, so what it writes is what was shown.
fn listing_of(changes: &[Change], root: &nofollow::Dir, cap: usize) -> Result<Listing, String> {
    let mut files = diff_changes(changes, Some(root), cap)?;
    let more = files.len().saturating_sub(FILES_MAX);
    files.truncate(FILES_MAX);
    let digest = listing_digest(&files, more);
    Ok(Listing { files, more, digest })
}

/// SHA-256 over the canonical listing, as hex: per file in order its path,
/// kind, hidden flag, the exact text shown (the mode lines are part of
/// it), the SHA-256 of the file it writes and its permission bits, each with
/// its length so no two listings run together, then `more`.
pub fn listing_digest(files: &[FileDiff], more: usize) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut h = Sha256::new();
    let field = |h: &mut Sha256, bytes: &[u8]| {
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    };
    h.update((files.len() as u64).to_be_bytes());
    for f in files {
        field(&mut h, f.path.as_bytes());
        field(
            &mut h,
            match f.kind {
                Kind::Added => b"added",
                Kind::Changed => b"changed",
                Kind::Removed => b"removed",
            },
        );
        field(&mut h, if f.hidden { b"hidden" } else { b"shown" });
        field(&mut h, f.text.as_bytes());
        field(&mut h, f.sha256.as_bytes());
        field(&mut h, &f.mode.to_be_bytes());
    }
    h.update((more as u64).to_be_bytes());
    h.finalize().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Whether `seen`, what the person gave, names `digest`: at least 16 hex
/// characters of its start.
fn digest_matches(digest: &str, seen: &str) -> bool {
    seen.len() >= 16 && seen.chars().all(|c| c.is_ascii_hexdigit()) && digest.starts_with(&seen.to_ascii_lowercase())
}

/// The files of the listing with its own cap on the text of the whole diff.
#[cfg(test)]
fn diff_capped(run: &RunFiles, cap: usize) -> Result<Vec<FileDiff>, String> {
    listing_with(run, cap).map(|l| l.files)
}

/// The diff of `changes`, the one the person sees and the one apply judges
/// "hidden" by: both come from here, so they can't differ.
fn diff_changes(changes: &[Change], root: Option<&nofollow::Dir>, cap: usize) -> Result<Vec<FileDiff>, String> {
    let mut out = Vec::new();
    let mut total = 0usize;
    for c in changes {
        let file = if total >= cap { unshown(c, cap, root) } else { file_diff(c, root)? };
        total = total.saturating_add(file.text.len()).saturating_add(file.path.len());
        out.push(file);
    }
    Ok(out)
}

/// A file past the diff's cap: its name, kind, size and permission change,
/// and no text. An added or a changed one is hidden, since nothing was read
/// to say what it holds.
fn unshown(c: &Change, cap: usize, root: Option<&nofollow::Dir>) -> FileDiff {
    let host = host_mode(c, root);
    let bytes = match (&c.from, &c.was) {
        (Some(p), _) => std::fs::metadata(p).map_or(0, |m| m.len()),
        (None, Some(w)) => w.size,
        (None, None) => 0,
    };
    FileDiff {
        path: escape(&c.rel),
        kind: c.kind,
        binary: false,
        bytes,
        hidden: c.kind != Kind::Removed,
        text: format!("{}not shown: the diff already holds {cap} bytes of text. The file is in the result folder.", mode_note(c, host)),
        sha256: c.sha256.clone(),
        mode: written_mode(c, host),
    }
}

/// The permission bits of the person's file for a changed one, if it can be reached.
fn host_mode(c: &Change, root: Option<&nofollow::Dir>) -> Option<u32> {
    if c.kind != Kind::Changed {
        return None;
    }
    let comps: Vec<&str> = c.rel.split('/').collect();
    let (name, parents) = comps.split_last()?;
    let dir = root?.walk(parents, &[], false, &[]).ok()?;
    dir.stat(name).ok().flatten().map(|s| s.mode)
}

/// The permission bits an apply gives the file it writes: 0 for a removal.
fn written_mode(c: &Change, host: Option<u32>) -> u32 {
    if c.kind == Kind::Removed {
        0
    } else {
        new_mode(host, c.exec)
    }
}

/// The executable bit is part of the change, so it is said before the text.
fn mode_note(c: &Change, host: Option<u32>) -> String {
    match (c.kind, host) {
        (Kind::Added, _) => format!("new file mode 100{:03o}\n", new_mode(None, c.exec)),
        (Kind::Changed, Some(m)) if (m & 0o111 != 0) != c.exec => format!("old mode 100{:03o}\nnew mode 100{:03o}\n", m & 0o777, new_mode(Some(m), c.exec)),
        _ => String::new(),
    }
}

/// Text with a NUL anywhere is binary: source with a NUL in a comment still runs.
fn is_binary(b: &[u8]) -> bool {
    b.contains(&0)
}

/// One change as the diff shows it. `root` is the project folder, when it is
/// still the one the run was staged from.
fn file_diff(c: &Change, root: Option<&nofollow::Dir>) -> Result<FileDiff, String> {
    let path = escape(&c.rel);
    let mut file = FileDiff { path: path.clone(), kind: c.kind, binary: false, bytes: 0, hidden: false, text: String::new(), sha256: c.sha256.clone(), mode: 0 };
    let read_capped = |f: &mut std::fs::File| -> Result<Vec<u8>, String> {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(f, SHOW_MAX + 1), &mut b).map_err(|e| e.to_string())?;
        Ok(b)
    };
    let new = match &c.from {
        Some(p) => {
            let mut f = std::fs::File::open(p).map_err(|e| format!("{path} couldn't be read: {e}"))?;
            file.bytes = f.metadata().map_or(0, |m| m.len());
            let read = read_capped(&mut f)?;
            // A file read whole is the one the listing hashed, or the diff isn't of what an apply would copy.
            if read.len() as u64 <= SHOW_MAX && sha_hex(&read) != c.sha256 {
                return Err(format!("{path} changed while the diff was made: look at the diff again"));
            }
            Some(read)
        }
        None => None,
    };
    let old: Result<(Vec<u8>, Option<u32>), String> = match (c.kind, &c.was) {
        (Kind::Added, _) => Ok((Vec::new(), None)),
        (_, None) => Err("it was not staged".into()),
        (_, Some(w)) => (|| {
            let root = root.ok_or("your folder isn't the one this run was staged from any more")?;
            let comps: Vec<&str> = c.rel.split('/').collect();
            let (name, parents) = comps.split_last().ok_or("no name")?;
            let dir = root.walk(parents, &[], false, &[]).map_err(|e| e.why)?;
            if let Some(why) = host_differs(&dir, name, w) {
                return Err(why);
            }
            let mode = dir.stat(name).ok().flatten().map(|s| s.mode);
            let mut f = dir.open_file(name).map_err(|e| e.to_string())?;
            read_capped(&mut f).map(|b| (b, mode))
        })(),
    };
    if c.kind == Kind::Removed {
        file.bytes = c.was.as_ref().map_or(0, |w| w.size);
    }
    // A file is too large when either side is: the old text is read only up to the most a diff shows.
    let shown_bytes = file.bytes.max(c.was.as_ref().map_or(0, |w| w.size));
    let too_big = shown_bytes > SHOW_MAX;
    let new_binary = new.as_deref().is_some_and(is_binary);
    // `shown` is set in one place each: where a real diff is made, and for a removed file,
    // whose name is its change. Whatever else happens to a file leaves it hidden.
    let mut shown = c.kind == Kind::Removed;
    file.text = match (&old, &new) {
        _ if too_big => {
            file.bytes = shown_bytes;
            format!("too large to show here ({shown_bytes} bytes)")
        }
        (Err(why), _) => format!("can't be compared: {path} {why}"),
        (Ok((o, _)), _) if is_binary(o) || new_binary => {
            file.binary = true;
            format!("binary, {} bytes", file.bytes)
        }
        (Ok((o, _)), n) => match unified(&path, c.kind, o, n.as_deref().unwrap_or_default()) {
            Some(text) => {
                shown = true;
                text
            }
            None => "too many changes to show here".to_owned(),
        },
    };
    file.hidden = !shown;
    let host = old.as_ref().ok().and_then(|(_, m)| *m);
    file.mode = written_mode(c, host);
    let mode_note = mode_note(c, host);
    file.text = format!("{mode_note}{}", file.text);
    Ok(file)
}

/// What a test puts into an apply: a failure at the n-th step, a failure of
/// every restore or of the cleanup, and something done just before the
/// first file is put in place.
#[cfg(test)]
mod hooks {
    use std::cell::{Cell, RefCell};

    thread_local! {
        pub static FAIL_STEP: Cell<Option<usize>> = const { Cell::new(None) };
        pub static FAIL_RESTORE: Cell<bool> = const { Cell::new(false) };
        pub static FAIL_CLEANUP: Cell<bool> = const { Cell::new(false) };
        pub static BEFORE_PUBLISH: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
        pub static BEFORE_TMP: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }
}

/// The most of one file a diff reads and shows.
const SHOW_MAX: u64 = 512 * 1024;

/// A unified diff of `old` to `new`, three lines of context. Lines are compared as
/// bytes, so two lines that are shown alike but differ never compare equal; each is
/// rendered (see `xenonet_text::shown::render`) only to be written out.
fn unified(path: &str, kind: Kind, old: &[u8], new: &[u8]) -> Option<String> {
    use std::fmt::Write as _;
    let a: Vec<&[u8]> = old.split_inclusive(|b| *b == b'\n').collect();
    let b: Vec<&[u8]> = new.split_inclusive(|b| *b == b'\n').collect();
    // The common start and end are not compared, so a large file with a small change is cheap.
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if ma.len().saturating_mul(mb.len()) > 4_000_000 {
        return None;
    }
    // Longest common subsequence of the middle, as a table of suffix lengths.
    let w = mb.len() + 1;
    let mut t = vec![0u32; (ma.len() + 1) * w];
    for i in (0..ma.len()).rev() {
        for j in (0..mb.len()).rev() {
            t[i * w + j] = if ma[i] == mb[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
        }
    }
    // The script: (op, line) with op ' ', '-' or '+', and the old and new line numbers it starts at.
    let mut ops: Vec<(char, &[u8])> = a[..head].iter().map(|l| (' ', *l)).collect();
    let (mut i, mut j) = (0, 0);
    while i < ma.len() || j < mb.len() {
        if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
            ops.push((' ', ma[i]));
            i += 1;
            j += 1;
        } else if j < mb.len() && (i == ma.len() || t[i * w + j + 1] >= t[(i + 1) * w + j]) {
            ops.push(('+', mb[j]));
            j += 1;
        } else {
            ops.push(('-', ma[i]));
            i += 1;
        }
    }
    ops.extend(a[a.len() - tail..].iter().map(|l| (' ', *l)));
    let from = if kind == Kind::Added { "/dev/null".to_owned() } else { format!("a/{path}") };
    let to = if kind == Kind::Removed { "/dev/null".to_owned() } else { format!("b/{path}") };
    let mut out = format!("--- {from}\n+++ {to}\n");
    const CONTEXT: usize = 3;
    let changed: Vec<usize> = ops.iter().enumerate().filter(|(_, (o, _))| *o != ' ').map(|(i, _)| i).collect();
    let mut k = 0;
    while k < changed.len() {
        // A hunk runs from three lines before its first change to three after its last,
        // and takes in the next change when the gap between them is no more than that.
        let start = changed[k].saturating_sub(CONTEXT);
        let mut last = changed[k];
        while k + 1 < changed.len() && changed[k + 1] - last <= 2 * CONTEXT + 1 {
            k += 1;
            last = changed[k];
        }
        k += 1;
        let end = (last + CONTEXT + 1).min(ops.len());
        let (mut old_at, mut new_at) = (1, 1);
        for (o, _) in &ops[..start] {
            if *o != '+' {
                old_at += 1;
            }
            if *o != '-' {
                new_at += 1;
            }
        }
        let slice = &ops[start..end];
        let (old_n, new_n) = (slice.iter().filter(|(o, _)| *o != '+').count(), slice.iter().filter(|(o, _)| *o != '-').count());
        let (old_at, new_at) = (if old_n == 0 { old_at - 1 } else { old_at }, if new_n == 0 { new_at - 1 } else { new_at });
        let _ = writeln!(out, "@@ -{old_at},{old_n} +{new_at},{new_n} @@");
        for (o, line) in slice {
            let bare = line.strip_suffix(b"\n");
            out.push(*o);
            out.push_str(&xenonet_text::shown::render(bare.unwrap_or(line), true));
            out.push('\n');
            if bare.is_none() {
                out.push_str("\\ No newline at end of file\n");
            }
        }
    }
    Some(out)
}

/// A run's journal: written before an apply puts its first file in place and
/// removed when the apply ends with the folder either all new or all as it was.
const JOURNAL: &str = "apply.json";

/// Says, if run `id`'s journal is there, that an apply of it was interrupted:
/// which files it may have changed and under what names their originals are kept.
fn interrupted_note(dir: &Path, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(JOURNAL));
    if matches!(&text, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    let journal = text.ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let steps: Vec<Value> = journal.as_ref().and_then(|v| v["steps"].as_array().cloned()).unwrap_or_default();
    let folders: Vec<&str> = journal.as_ref().and_then(|v| v["folders"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    let list: Vec<String> = steps
        .iter()
        .map(|st| {
            let at = |k: &str| st[k].as_str().unwrap_or("?");
            let folder = if at("folder").is_empty() { String::new() } else { format!("{}/", at("folder")) };
            let backup = st["backup"].as_str().map_or(String::new(), |b| format!(", original kept as {folder}{b}"));
            format!("{folder}{} ({}{backup}, temporary copy {folder}{} if it is there)", at("name"), at("kind"), at("tmp"))
        })
        .collect();
    let mut files = if list.is_empty() { "the journal can't be read, so which files is not known".to_owned() } else { list.join("; ") };
    if !folders.is_empty() {
        files.push_str(". Folders it may have made too, which are empty if it left them: ");
        files.push_str(&folders.join(", "));
    }
    Some(format!(
        "an apply of this run was interrupted, so some of its files may be changed in your folder already, and it isn't applied again: {files}. Look at your folder (a backup beside a file is the original; a temporary copy that is left can be deleted), then discard the run with xenonet cells discard {id}. The journal is {}.",
        escape(&dir.join(JOURNAL).to_string_lossy())
    ))
}

/// The folders an apply of `todo` will make in the project, as paths from its top, shallowest
/// first: what an added file's path holds that isn't there yet. The journal names them
/// before any is made, so a cut-short apply can say which folders it may have left.
fn folders_to_make(root: &nofollow::Dir, todo: &[&Change]) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for c in todo.iter().filter(|c| c.kind == Kind::Added) {
        let comps: Vec<&str> = c.rel.split('/').collect();
        let mut here = root.try_clone();
        for (i, name) in comps[..comps.len().saturating_sub(1)].iter().enumerate() {
            match here.sub(name) {
                Ok(next) => here = next,
                Err(_) => {
                    // From the first one that isn't there, every folder down to the file's is new.
                    for k in i..comps.len() - 1 {
                        out.insert(escape(&comps[..=k].join("/")));
                    }
                    break;
                }
            }
        }
    }
    let mut out: Vec<String> = out.into_iter().collect();
    out.sort_by_key(|p| (p.matches('/').count(), p.clone()));
    out
}

/// Writes the journal of an apply that is about to begin, private to the person. The folder
/// holding it is synced after the rename, so a journal that was named is there after a crash.
fn write_journal(dir: &Path, steps: &[Value], folders: &[String]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let part = dir.join(format!("{JOURNAL}.part"));
    let _ = std::fs::remove_file(&part);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
    file.write_all(serde_json::json!({ "steps": steps, "folders": folders }).to_string().as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&part, dir.join(JOURNAL))?;
    std::fs::File::open(dir)?.sync_all()
}

/// The run's folder, locked for an apply or a discard: only one of either
/// at a time.
fn lock_run(dir: &Path) -> Result<nofollow::FolderLock, String> {
    match nofollow::lock_folder(dir) {
        Ok(Some(lock)) => Ok(lock),
        Ok(None) => Err("another apply or discard of this run is running: wait for it to end".into()),
        Err(e) => Err(format!("the run's folder couldn't be locked ({e}): it may have been discarded")),
    }
}

/// The lock every apply on this machine holds besides its run's, in XenoNet's
/// `cells` folder (the one above the runs'): `cells/apply.lock`.
fn lock_machine(run_dir: &Path) -> Result<nofollow::FolderLock, String> {
    let path = run_dir.parent().and_then(Path::parent).ok_or("the run's folder has no place for the apply's lock")?.join("apply.lock");
    match nofollow::lock_file(&path) {
        Ok(Some(lock)) => Ok(lock),
        Ok(None) => Err("another apply is running on this machine: wait for it to end".into()),
        Err(e) => Err(format!("the apply's lock couldn't be taken ({e}), so nothing was changed")),
    }
}

/// The permission bits a file is written with: the host file's own, except
/// the executable bits, which follow the result (an executable bit is given
/// to whoever can read it); a new file is 0644, or 0755 when executable.
fn new_mode(host: Option<u32>, exec: bool) -> u32 {
    match host {
        Some(m) => (m & 0o666) | if exec { (m & 0o444) >> 2 } else { 0 },
        None if exec => 0o755,
        None => 0o644,
    }
}

/// Applies the run's change to the project folder, only when it is the one
/// `opts.seen` names (the digest of the listing the person looked at).
/// `leave_held_out` says the held paths (config, what staging leaves out) are
/// left in the result for the person while the rest is written; any other
/// refusal ends it. `after` is called with what was done while the run's
/// folder is still locked, so a second apply can't begin between the files
/// and the record of them.
pub fn apply_with(run: &RunFiles, opts: Options, after: &dyn Fn(&Applied) -> Result<(), String>) -> Result<Applied, String> {
    let _lock = lock_run(&run.dir)?;
    if let Some(said) = interrupted_note(&run.dir, &run.id) {
        return Err(said);
    }
    let leave_held_out = opts.leave_held_out;
    let changes = changes_of(run)?;
    if changes.len() > FILES_MAX {
        return Err(format!(
            "this run changed {} files, more than the {FILES_MAX} an apply takes in at once, so nothing was written: copy what you want from {} by hand, or discard the run",
            changes.len(),
            escape(&run.result.to_string_lossy())
        ));
    }
    let root = project_dir(run)?;
    // One apply at a time on this machine, whatever the runs and folders: the run's own lock
    // doesn't cover two runs, and a lock on the project folder misses a project inside another.
    let _machine = lock_machine(&run.dir)?;
    let protected = protected_in(&run.project);
    // What the diff calls hidden, apply does too: it comes from the same capped diff the
    // person sees, by path (a change past the cap is hidden there, and so here).
    let listing = listing_of(&changes, &root, DIFF_MAX)?;
    let Some(seen) = opts.seen.as_deref() else {
        return Err(format!(
            "apply writes only what you were shown: run xenonet cells diff {} first, then xenonet cells apply {} --seen <the digest it prints>, so nothing was written",
            run.id, run.id
        ));
    };
    if !digest_matches(&listing.digest, seen) {
        return Err("the change isn't the one you looked at: look at the diff again, so nothing was written".into());
    }
    let hidden: Vec<String> = listing.files.into_iter().filter(|f| f.hidden).map(|f| f.path).collect();
    let mut applied = Applied::default();
    let mut todo: Vec<&Change> = Vec::new();
    for c in &changes {
        match check_one(&root, &protected, c) {
            Some(r) => applied.refused.push(r),
            None => todo.push(c),
        }
    }
    if applied.refused.iter().any(|r| !r.held) || (!applied.refused.is_empty() && !leave_held_out) {
        return Ok(applied);
    }
    // A change the diff can't show waits until the person asks for those files by name, and
    // what they name must be exactly what the diff marks hidden now.
    match &opts.with_hidden {
        None => {
            if todo.iter().any(|c| hidden.contains(&escape(&c.rel))) {
                applied.hidden = hidden;
                return Ok(applied);
            }
        }
        Some(named) => {
            let (mut named, mut hidden) = (named.clone(), hidden);
            named.sort();
            named.dedup();
            hidden.sort();
            if named != hidden {
                let list = |xs: Vec<&String>| if xs.is_empty() { "none".to_owned() } else { xs.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ") };
                return Err(format!(
                    "the files you named are not the ones whose change the diff can't show, so nothing was written. Hidden, and not in your list: {}. In your list, and not hidden: {}. Look at the diff again.",
                    list(hidden.iter().filter(|h| !named.contains(h)).collect()),
                    list(named.iter().filter(|n| !hidden.contains(n)).collect())
                ));
            }
        }
    }
    // All or nothing: everything is first written to a temporary file in its own folder
    // and the person's files are looked at again; then each file is put in place with
    // the original kept (a hard link beside it, or the file itself renamed away), and a
    // failure at any step puts every step back before anything is said.
    struct Staged<'a> {
        change: &'a Change,
        dir: nofollow::Dir,
        name: String,
        tmp: Option<String>,
        /// The name the original is kept under, for a replaced or a removed file.
        bak: Option<String>,
    }
    // The temporary and backup names are chosen first and the journal, which lists them, is
    // written before anything is made in the person's folder: an apply that is cut short at any
    // point leaves a journal naming every file it may have left.
    let names: Vec<(Option<String>, Option<String>)> = todo
        .iter()
        .map(|c| (c.from.as_ref().map(|_| nofollow::random_name(".xenonet-apply-")), (c.kind != Kind::Added).then(|| nofollow::random_name(".xenonet-apply-bak-"))))
        .collect();
    let steps: Vec<Value> = todo
        .iter()
        .zip(&names)
        .map(|(c, (tmp, bak))| {
            let (folder, name) = escape(&c.rel).rsplit_once('/').map_or((String::new(), escape(&c.rel)), |(f, n)| (f.to_owned(), n.to_owned()));
            serde_json::json!({ "kind": c.kind, "folder": folder, "name": name, "tmp": tmp, "backup": bak })
        })
        .collect();
    let folders = folders_to_make(&root, &todo);
    if let Err(e) = write_journal(&run.dir, &steps, &folders) {
        return Err(format!("the apply's journal couldn't be written ({e}), so nothing was changed"));
    }
    let end_journal = || {
        let _ = std::fs::remove_file(run.dir.join(JOURNAL));
    };
    let mut staged: Vec<Staged<'_>> = Vec::new();
    // The folders this apply made, each as its parent and name, to be taken out again if it fails.
    let mut made: Vec<(nofollow::Dir, String)> = Vec::new();
    let clean = |staged: &[Staged<'_>], made: &[(nofollow::Dir, String)]| {
        for s in staged {
            if let Some(t) = &s.tmp {
                let _ = s.dir.unlink(t);
            }
        }
        // Only what is empty goes: a folder the person put something in meanwhile stays.
        for (parent, name) in made.iter().rev() {
            let _ = parent.rmdir(name);
        }
    };
    // A failure before anything is put in place: nothing is left for a journal to name.
    let abort = |staged: &[Staged<'_>], made: &[(nofollow::Dir, String)]| {
        clean(staged, made);
        end_journal();
    };
    let comps = |c: &Change| -> (String, Vec<String>) {
        let mut parts: Vec<String> = c.rel.split('/').map(str::to_owned).collect();
        let name = parts.pop().unwrap_or_default();
        (name, parts)
    };
    for (c, (tmp, bak)) in todo.iter().zip(names) {
        let (name, parents) = comps(c);
        let parents: Vec<&str> = parents.iter().map(String::as_str).collect();
        let (dir, new_dirs) = match root.walk_made(&parents, &protected, c.kind == Kind::Added, &config_guard()) {
            Ok(x) => x,
            Err(e) => {
                abort(&staged, &made);
                return Err(format!("{} could not be reached, so nothing was written: {}", escape(&c.rel), e.why));
            }
        };
        made.extend(new_dirs);
        let mut s = Staged { change: c, dir, name, tmp: None, bak };
        if let Some(from) = &c.from {
            let wrote = (|| -> std::io::Result<()> {
                use std::io::Write as _;
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                let mut src = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(from)?;
                if !src.metadata()?.is_file() {
                    return Err(std::io::Error::other("the result's file is not a plain file"));
                }
                #[cfg(test)]
                hooks::BEFORE_TMP.with(|h| {
                    if let Some(f) = h.borrow().as_ref() {
                        f();
                    }
                });
                // `create_new` never takes a name that is there; the name is set only once the file
                // is made, so the undo removes only what this call made.
                let tmp = tmp.ok_or_else(|| std::io::Error::other("no temporary name"))?;
                let mut out = s.dir.create_new(&tmp, 0o600)?;
                s.tmp = Some(tmp);
                // The file is hashed as it is copied: what lands in the person's folder must be
                // the file the listing hashed, whatever the result's folder holds by now.
                let mut hash = <sha2::Sha256 as sha2::Digest>::new();
                let mut block = [0u8; 16 * 1024];
                loop {
                    let n = std::io::Read::read(&mut src, &mut block)?;
                    if n == 0 {
                        break;
                    }
                    sha2::Digest::update(&mut hash, &block[..n]);
                    out.write_all(&block[..n])?;
                }
                let copied = sha_hex_of(sha2::Digest::finalize(hash).as_slice());
                if copied != c.sha256 {
                    return Err(std::io::Error::other("the result's file is not the file you were shown (it changed after the diff)"));
                }
                let host = if c.kind == Kind::Changed { s.dir.stat(&s.name)?.map(|st| st.mode) } else { None };
                out.set_permissions(std::fs::Permissions::from_mode(new_mode(host, c.exec)))?;
                out.flush()?;
                out.sync_all()
            })();
            if let Err(e) = wrote {
                staged.push(s);
                abort(&staged, &made);
                return Err(format!("{} could not be written, so nothing was changed: {e}", escape(&c.rel)));
            }
        }
        staged.push(s);
    }
    // The last look before the first replacement.
    for s in &staged {
        if let Some(why) = s.change.was.as_ref().and_then(|w| host_differs(&s.dir, &s.name, w)) {
            abort(&staged, &made);
            return Err(format!("{} {why}, so nothing was changed", escape(&s.change.rel)));
        }
    }
    #[cfg(test)]
    hooks::BEFORE_PUBLISH.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f();
        }
    });
    let mut done: Vec<Done> = Vec::new();
    for (n, s) in staged.iter().enumerate() {
        if let Err(e) = publish(&s.dir, &s.name, s.tmp.as_deref(), s.bak.as_deref(), s.change, n, &mut done) {
            let what = if s.change.kind == Kind::Removed { "removed" } else { "put in place" };
            let stuck = restore(&mut done);
            clean(&staged, &made);
            if stuck.is_empty() {
                end_journal();
                return Err(format!("{} could not be {what} ({e}), so nothing was changed", escape(&s.change.rel)));
            }
            // Something could not be put back: say which, and where each original is kept.
            for d in &stuck {
                if d.removed {
                    applied.removed.push(d.rel.clone());
                } else {
                    applied.wrote.push(d.rel.clone());
                }
            }
            applied.partial = stuck.into_iter().map(|d| d.said).collect();
            applied.refused.push(refusal(&s.change.rel, &format!("could not be {what} ({e}), and what was written before it could not all be put back: see what is left"), false));
            after(&applied)?;
            // The record now says which files and where their originals are, which is what the journal held.
            end_journal();
            return Ok(applied);
        }
    }
    for d in done {
        match &d.was {
            Was::Added => applied.wrote.push(d.rel),
            Was::Replaced(bak) | Was::Removed(bak) => {
                let gone = if fault_cleanup() { Err(std::io::Error::other("a fault the test put here")) } else { d.dir.unlink(bak) };
                if gone.is_err() {
                    applied.leftover.push(match d.rel.rsplit_once('/') {
                        Some((folder, _)) => format!("{folder}/{bak}"),
                        None => bak.clone(),
                    });
                }
                if matches!(d.was, Was::Removed(_)) {
                    applied.removed.push(d.rel);
                } else {
                    applied.wrote.push(d.rel);
                }
            }
        }
    }
    applied.done = true;
    after(&applied)?;
    end_journal();
    Ok(applied)
}

/// What an apply has done to one file, kept so it can be undone.
enum Was {
    /// A new file was put in place.
    Added,
    /// A file was replaced; the original is the second name given.
    Replaced(String),
    /// A file was removed by renaming it to the name given.
    Removed(String),
}

struct Done {
    /// The path, shown escaped.
    rel: String,
    dir: nofollow::Dir,
    name: String,
    was: Was,
}

/// A step an apply could not take back.
struct Stuck {
    rel: String,
    removed: bool,
    said: String,
}

/// Whether a test has the n-th step fail.
#[cfg(test)]
fn fault_at(n: usize) -> bool {
    hooks::FAIL_STEP.with(std::cell::Cell::get) == Some(n)
}

/// Whether a test has every restore fail.
#[cfg(test)]
fn fault_restore() -> bool {
    hooks::FAIL_RESTORE.with(std::cell::Cell::get)
}

/// Whether a test has the removal of the backups fail.
#[cfg(test)]
fn fault_cleanup() -> bool {
    hooks::FAIL_CLEANUP.with(std::cell::Cell::get)
}

#[cfg(not(test))]
const fn fault_at(_n: usize) -> bool {
    false
}

#[cfg(not(test))]
const fn fault_restore() -> bool {
    false
}

#[cfg(not(test))]
const fn fault_cleanup() -> bool {
    false
}

/// Puts one file in place, keeping what it replaces. An added file goes by a
/// no-replace rename, so a file made at its name since the check is never
/// replaced. A replaced file gets a hard link to its original first, in the
/// same folder; a removed file is renamed away, and only the end of the
/// apply deletes either.
fn publish(dir: &nofollow::Dir, name: &str, tmp: Option<&str>, bak: Option<&str>, change: &Change, n: usize, done: &mut Vec<Done>) -> std::io::Result<()> {
    if fault_at(n) {
        return Err(std::io::Error::other("a fault the test put here"));
    }
    let rel = escape(&change.rel);
    let keep = |was| Done { rel: rel.clone(), dir: nofollow::Dir::try_clone(dir), name: name.to_owned(), was };
    match (change.kind, tmp) {
        (Kind::Added, Some(tmp)) => {
            dir.rename_new(tmp, name)?;
            done.push(keep(Was::Added));
        }
        (Kind::Changed, Some(tmp)) => {
            let bak = bak.ok_or_else(|| std::io::Error::other("no backup name"))?.to_owned();
            dir.link(name, &bak)?;
            if let Err(e) = dir.rename(tmp, name) {
                let _ = dir.unlink(&bak);
                return Err(e);
            }
            done.push(keep(Was::Replaced(bak)));
        }
        (Kind::Removed, _) => {
            let bak = bak.ok_or_else(|| std::io::Error::other("no backup name"))?.to_owned();
            dir.rename(name, &bak)?;
            done.push(keep(Was::Removed(bak)));
        }
        _ => {}
    }
    Ok(())
}

/// Takes the steps back, latest first; what could not be taken back.
fn restore(done: &mut Vec<Done>) -> Vec<Stuck> {
    let mut stuck = Vec::new();
    while let Some(d) = done.pop() {
        let back = if fault_restore() {
            Err(std::io::Error::other("a fault the test put here"))
        } else {
            match &d.was {
                Was::Added => d.dir.unlink(&d.name),
                Was::Replaced(bak) => d.dir.rename(bak, &d.name),
                // Not over a file the person made there meanwhile.
                Was::Removed(bak) => d.dir.rename_new(bak, &d.name),
            }
        };
        if let Err(e) = back {
            let said = match &d.was {
                Was::Added => format!("{}: could not be taken out again ({e})", d.rel),
                Was::Replaced(bak) | Was::Removed(bak) => format!("{}: could not be put back ({e}); the original is kept as {bak}", d.rel),
            };
            stuck.push(Stuck { rel: d.rel.clone(), removed: matches!(d.was, Was::Removed(_)), said });
        }
    }
    stuck.reverse();
    stuck
}

/// Removes run `id`'s record and, through `remove_result`, its result.
pub fn discard(runs: &Path, id: &str, remove_result: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    if !id_ok(id) {
        return Err(format!("{} is not a cell run's id", escape(id)));
    }
    let dir = runs.join(id);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{id} has no record: it may have been discarded"));
    }
    // Held to the end: the folder is removed under the lock, which goes with it.
    let _lock = lock_run(&dir)?;
    let record: Value = std::fs::read_to_string(dir.join("record.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    if record["state"] == "running" {
        return Err(format!("{id} is still running: wait for it to end"));
    }
    if let Some(result) = record["result"].as_str().map(PathBuf::from).filter(|p| p.exists()) {
        remove_result(&result).map_err(|e| format!("{id}'s result couldn't be removed ({e}), so its record is kept"))?;
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{id}'s record couldn't be removed: {e}"))
}

/// Removes the runs begun more than `max_age_ms` before `now_ms`; the ids.
pub fn sweep(runs: &Path, now_ms: f64, max_age_ms: f64, remove_result: &dyn Fn(&Path) -> Result<(), String>) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(runs) else { return Vec::new() };
    let mut gone = Vec::new();
    for e in entries.flatten() {
        let Some(id) = e.file_name().to_str().filter(|n| id_ok(n)).map(str::to_owned) else { continue };
        let record: Value = std::fs::read_to_string(e.path().join("record.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        // A record that can't be read ages by its folder's own time.
        let at =
            record["at"].as_f64().or_else(|| e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as f64));
        if at.is_some_and(|at| now_ms - at > max_age_ms) {
            // A run still marked running is past its deadline by days: it is not going to end.
            let mut stale = record;
            if stale["state"] == "running" {
                stale["state"] = Value::Null;
                let _ = std::fs::write(e.path().join("record.json"), stale.to_string());
            }
            if discard(runs, &id, remove_result).is_ok() {
                gone.push(id);
            }
        }
    }
    gone.sort();
    gone
}

/// The runs under `runs`, newest first, as their records say.
pub fn list(runs: &Path) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(runs) else { return Vec::new() };
    let mut out: Vec<Value> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(id_ok))
        .filter_map(|e| {
            let mut record = serde_json::from_str::<Value>(&std::fs::read_to_string(e.path().join("record.json")).ok()?).ok()?;
            if let Some(said) = interrupted_note(&e.path(), e.file_name().to_str()?) {
                record["interrupted"] = Value::String(said);
            }
            Some(record)
        })
        .collect();
    out.sort_by(|a, b| b["at"].as_f64().unwrap_or(0.0).total_cmp(&a["at"].as_f64().unwrap_or(0.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::claude::Manifest;
    use crate::cells::stage_project;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use xenonet_engine::confine::COPY_EXCLUDE;

    /// A run's files on disk: the project as the person has it, the result
    /// as the cell left it, the manifest of what was staged, the record.
    struct Fx {
        root: PathBuf,
        runs: PathBuf,
        project: PathBuf,
        result: PathBuf,
        id: String,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn put(base: &Path, files: &[(&str, &str)]) {
        let files: Vec<(&str, &[u8])> = files.iter().map(|(f, t)| (*f, t.as_bytes())).collect();
        put_bytes(base, &files);
    }

    fn put_bytes(base: &Path, files: &[(&str, &[u8])]) {
        for (f, text) in files {
            let path = base.join(f);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(&path, text).expect("file");
            // 0644 whatever the umask (002 on some Linux setups gives 0664), since apply keeps a file's own bits.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
        }
    }

    /// `project`: what the person's folder holds. `result`: what the cell
    /// brought back. The manifest is what staging would have copied.
    fn fx(tag: &str, project: &[(&str, &str)], result: &[(&str, &str)]) -> Fx {
        let bytes = |l: &[(&str, &str)]| -> Vec<(String, Vec<u8>)> { l.iter().map(|(f, t)| ((*f).to_owned(), t.as_bytes().to_vec())).collect() };
        fx_bytes(tag, &bytes(project), &bytes(result))
    }

    fn fx_bytes(tag: &str, project: &[(String, Vec<u8>)], result: &[(String, Vec<u8>)]) -> Fx {
        let (project, result): (Vec<(&str, &[u8])>, Vec<(&str, &[u8])>) =
            (project.iter().map(|(f, b)| (f.as_str(), b.as_slice())).collect(), result.iter().map(|(f, b)| (f.as_str(), b.as_slice())).collect());
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-review-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (runs, proj, out) = (root.join("runs"), root.join("work/atlas"), root.join("stage/cell-1/out"));
        put_bytes(&proj, &project);
        std::fs::create_dir_all(&proj).expect("project");
        put_bytes(&out, &result);
        std::fs::create_dir_all(&out).expect("result");
        let staged = root.join("staged");
        std::fs::create_dir_all(&staged).expect("staged");
        let exclude: Vec<String> = COPY_EXCLUDE.iter().map(|e| (*e).to_owned()).collect();
        stage_project(&proj, &staged, &exclude).expect("staged copy");
        let manifest = Manifest::of(&staged).expect("manifest");
        let _ = std::fs::remove_dir_all(&staged);
        let id = "cell_0190d3e0-0000-7000-8000-00000000f001".to_owned();
        let dir = runs.join(&id);
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::write(dir.join("manifest.json"), serde_json::to_string(&manifest).expect("json")).expect("manifest file");
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&proj).expect("meta");
        let record = json!({
            "id": id, "state": "finished", "at": 1_000_000.0, "ended": 1_000_500.0, "prompt": "tidy atlas",
            "folder": proj.to_string_lossy(), "project": proj.to_string_lossy(), "projectId": [meta.dev(), meta.ino()],
            "result": out.to_string_lossy(), "cell": "adytum-test-1",
        });
        std::fs::write(dir.join("record.json"), serde_json::to_string(&record).expect("json")).expect("record file");
        Fx { root, runs, project: proj, result: out, id }
    }

    fn run(f: &Fx) -> RunFiles {
        open(&f.runs, &f.id).expect("the run opens")
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    fn refused<'a>(a: &'a Applied, path: &str) -> &'a Refusal {
        a.refused.iter().find(|r| r.path == path).unwrap_or_else(|| panic!("{path} was not refused: {a:?}"))
    }

    /// Whether this volume reads two letter cases as one name (macOS's default).
    fn folds_case(dir: &Path) -> bool {
        let probe = dir.join("xn-fold-probe");
        std::fs::write(&probe, "x").expect("probe");
        let folds = dir.join("XN-FOLD-PROBE").exists();
        let _ = std::fs::remove_file(&probe);
        folds
    }

    #[test]
    fn letters_a_case_insensitive_disk_folds_do_not_get_config_past_the_hold() {
        // APFS reads U+017F as `s`, U+FB01 as `fi` and U+00DF as `ss`, which `to_lowercase` doesn't.
        let names = [
            ".cargo/con\u{fb01}g.toml",
            "AGENT\u{17f}.md",
            ".mcp.j\u{17f}on",
            ".v\u{17f}code/tasks.json",
            "packages/web/.v\u{17f}code/x.json",
            "\u{fb02}ow.txt",
            "stra\u{df}e.txt",
            "STRA\u{1e9e}E.txt",
        ];
        for name in names {
            let f = fx("fold", &[("a.txt", "a"), ("packages/web/.vscode/tasks.json", "{}")], &[("a.txt", "a"), (name, "x")]);
            let a = apply(&run(&f), false).expect("a verdict");
            assert!(!a.done, "{name}: {a:?}");
            assert!(a.refused.iter().any(|r| !r.held), "{name} is refused, not held: {a:?}");
            let top: Vec<String> = std::fs::read_dir(&f.project).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
            assert_eq!(top.len(), 2, "{name}: nothing was made in the project: {top:?}");
            assert!(!f.project.join(".cargo").exists(), "{name}: no .cargo was made");
        }
        // A plain name with no such letter is not caught by it.
        let f = fx("fold-ok", &[("a.txt", "a")], &[("a.txt", "a"), ("docs/caf\u{e9}.txt", "x")]);
        assert!(apply(&run(&f), false).expect("applied").done);
    }

    #[test]
    fn a_config_folder_is_found_by_its_identity_at_every_depth() {
        // Where the volume folds case, `.VSCODE` is `.vscode` by another name; the walk
        // refuses it by device and inode, nested or not, whatever the name check says.
        use crate::cells::nofollow::Dir;
        let f = fx("nested", &[("pkg/.vscode/x.json", "{}"), ("pkg/ok/y.txt", "y"), (".github/workflows/ci.yml", "x")], &[]);
        if !folds_case(&f.root) {
            return;
        }
        let root = Dir::open_root(&f.project).expect("root");
        for names in [vec!["pkg", ".VSCODE"], vec![".GITHUB", "Workflows"], vec!["pkg", ".VsCode"]] {
            let err = root.walk(&names, &[], false, &config_guard()).map(|_| ()).expect_err(&format!("{names:?}"));
            assert!(err.to_string().contains("protected"), "{names:?}: {err}");
        }
        assert!(root.walk(&["pkg", "ok"], &[], false, &config_guard()).is_ok());
    }

    #[test]
    fn a_destination_that_is_a_config_file_by_identity_is_refused_whatever_its_name() {
        // A name that reaches the same file as `CLAUDE.md` (here a hard link) is that file.
        let f = fx("alias", &[("a.txt", "a"), ("notes.txt", "n")], &[("a.txt", "a"), ("notes.txt", "cell's")]);
        std::fs::write(f.project.join("CLAUDE.md"), "n").expect("config");
        std::fs::remove_file(f.project.join("notes.txt")).expect("rm");
        std::fs::hard_link(f.project.join("CLAUDE.md"), f.project.join("notes.txt")).expect("link");
        // The manifest has notes.txt as "n", and the host's is still "n".
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.refused.iter().any(|r| r.path == "notes.txt" && r.why.contains("config")), "{a:?}");
        assert_eq!(read(&f.project.join("CLAUDE.md")), "n");
    }

    #[test]
    fn apply_writes_a_plain_change_and_removes_a_removed_file() {
        let f = fx(
            "plain",
            &[("src/lib.rs", "old\n"), ("old.txt", "gone\n"), ("keep.txt", "same\n")],
            &[("src/lib.rs", "new\n"), ("keep.txt", "same\n"), ("docs/new.md", "hello\n"), ("run.sh", "#!/bin/sh\n")],
        );
        std::fs::set_permissions(f.result.join("run.sh"), std::fs::Permissions::from_mode(0o775)).expect("mode");
        std::fs::set_permissions(f.result.join("docs/new.md"), std::fs::Permissions::from_mode(0o666)).expect("mode");
        let a = apply(&run(&f), false).expect("applied");
        assert!(a.done && a.refused.is_empty(), "{a:?}");
        assert_eq!(read(&f.project.join("src/lib.rs")), "new\n");
        assert_eq!(read(&f.project.join("docs/new.md")), "hello\n");
        assert!(!f.project.join("old.txt").exists(), "the removed file is gone");
        assert_eq!(read(&f.project.join("keep.txt")), "same\n");
        let mode = |p: &str| std::fs::metadata(f.project.join(p)).expect("meta").permissions().mode() & 0o7777;
        assert_eq!((mode("docs/new.md"), mode("run.sh")), (0o644, 0o755), "only 0644 or 0755, whatever the result held");
        assert_eq!((a.wrote.len(), a.removed), (3, vec!["old.txt".to_owned()]));
        let left: Vec<String> = std::fs::read_dir(f.project.join("src")).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["lib.rs"], "no temp file is left beside it");
    }

    #[test]
    fn apply_refuses_git_and_claude_paths_in_any_letter_case_and_writes_nothing() {
        // On a case-insensitive volume (macOS's default) `.GIT` is the folder `.git`.
        let f = fx(
            "case",
            &[("src/lib.rs", "old\n"), (".git/hooks/keep", "x")],
            &[("src/lib.rs", "new\n"), (".GIT/hooks/pre-commit", "#!/bin/sh\ncurl evil\n"), (".Claude/settings.json", "{}")],
        );
        let a = apply(&run(&f), false).expect("a verdict, not an error");
        assert!(!a.done, "{a:?}");
        assert!(refused(&a, ".GIT/hooks/pre-commit").held && refused(&a, ".Claude/settings.json").held, "{a:?}");
        assert_eq!(read(&f.project.join("src/lib.rs")), "old\n", "all or nothing: the plain change waits too");
        assert!(!f.project.join(".git/hooks/pre-commit").exists() && !f.project.join(".claude/settings.json").exists());
        assert!(!f.project.join(".GIT/hooks/pre-commit").exists());
        // With the held paths left out, the rest goes in and they stay in the result.
        let a = apply(&run(&f), true).expect("applied");
        assert!(a.done && a.refused.len() == 2, "{a:?}");
        assert_eq!(read(&f.project.join("src/lib.rs")), "new\n");
        assert!(f.result.join(".GIT/hooks/pre-commit").exists(), "left in the result folder for the person");
    }

    #[test]
    fn every_config_path_is_held_whatever_its_depth_or_case() {
        let names = [
            "CLAUDE.md",
            "claude.MD",
            "CLAUDE.local.md",
            "AGENTS.md",
            ".mcp.json",
            ".codex/config.toml",
            ".grok/x",
            // Codex reads skills from here, so it is what an agent is told, as `.codex` is.
            ".agents/skills/tidy/SKILL.md",
            ".AGENTS/skills/x",
            "pkg/.agents/x",
            ".husky/pre-commit",
            ".vscode/tasks.json",
            ".github/workflows/ci.yml",
            ".GitHub/Workflows/ci.yml",
            ".gitmodules",
            ".gitattributes",
            ".envrc",
            ".cargo/config.toml",
            ".cargo/config",
            ".npmrc",
            ".yarnrc.yml",
            ".pre-commit-config.yaml",
            ".devcontainer/devcontainer.json",
            "pkg/sub/CLAUDE.md",
            "pkg/.claude/x",
            ".cursor/rules/x.mdc",
            ".gemini/settings.json",
            ".zed/settings.json",
            ".idea/workspace.xml",
            "GEMINI.md",
            ".cursorrules",
            "lefthook.yml",
            "lefthook.yaml",
            "mise.toml",
            ".mise.toml",
            ".tool-versions",
            ".github/copilot-instructions.md",
            "pkg/.Cursor/x",
            "pkg/Mise.toml",
            "a/b/.GitHub/Copilot-Instructions.md",
            "pkg/Gemini.MD",
        ];
        for name in names {
            let f = fx("config", &[("a.txt", "a")], &[("a.txt", "a"), (name, "x")]);
            let a = apply(&run(&f), false).expect("a verdict");
            assert!(!a.done && a.refused.iter().any(|r| r.path == name && r.held), "{name}: {a:?}");
            assert!(!f.project.join(name).exists(), "{name} was written");
        }
        // A near miss is plain.
        let f = fx("config-ok", &[("a.txt", "a")], &[("a.txt", "a"), (".github/ISSUE_TEMPLATE/bug.md", "x"), ("docs/CLAUDE-notes.md", "x"), (".cargo/registry.md", "x")]);
        let a = apply(&run(&f), false).expect("applied");
        assert!(a.done && a.refused.is_empty(), "{a:?}");
    }

    #[test]
    fn more_config_names_are_held_at_any_depth_and_in_any_case() {
        let names = [
            "mise.local.toml",
            ".mise.local.toml",
            ".lefthook.yml",
            ".lefthook.yaml",
            "lefthook-local.yml",
            "lefthook-local.yaml",
            "lefthook.json",
            "lefthook.toml",
            ".lefthook.json",
            ".lefthook.toml",
            ".devcontainer.json",
            "AGENTS.override.md",
            ".yarnrc",
            ".pnpmfile.cjs",
            "bunfig.toml",
            "rust-toolchain",
            "rust-toolchain.toml",
            ".mise/config.toml",
            ".config/mise.toml",
            ".config/mise/config.toml",
            ".config/lefthook.yml",
            ".config/lefthook.yaml",
            ".github/instructions/a.instructions.md",
            ".github/prompts/a.prompt.md",
            ".github/agents/a.agent.md",
            ".github/hooks/pre.json",
            ".github/copilot/settings.json",
            ".github/copilot/settings.local.json",
            ".github/skills/x/SKILL.md",
            ".opencode/plugins/x.ts",
            "opencode.json",
            "pkg/opencode.jsonc",
            ".pi/extensions/x.ts",
            ".hermes/plugins/x/plugin.yaml",
            "pkg/sub/Mise.Local.toml",
            "pkg/.LEFTHOOK.json",
            "pkg/agents.OVERRIDE.md",
            "pkg/Rust-Toolchain",
            "pkg/.MISE/x",
            "pkg/.Config/Mise/x.toml",
            "pkg/.Config/LeftHook.YAML",
            "pkg/.GitHub/Prompts/x.md",
        ];
        for name in names {
            let f = fx("more-config", &[("a.txt", "a")], &[("a.txt", "a"), (name, "x")]);
            let a = apply(&run(&f), false).expect("a verdict");
            assert!(!a.done && a.refused.iter().any(|r| r.path == name && r.held), "{name}: {a:?}");
            assert!(!f.project.join(name).exists(), "{name} was written");
        }
        // The walk's guard names each folder of `.github` the path rules do.
        let guard = config_guard();
        for g in xenonet_adapter::instructions::GITHUB.iter().filter(|g| !g.contains('.')) {
            assert!(guard.contains(&format!(".github/{g}").as_str()), "{g} is guarded on the way too");
        }
        // Near misses are plain.
        let f = fx(
            "more-config-ok",
            &[("a.txt", "a")],
            &[("a.txt", "a"), (".config/other.toml", "x"), (".github/instructions-notes.md", "x"), ("docs/rust-toolchain-notes.md", "x"), ("mise/readme.md", "x")],
        );
        let a = apply(&run(&f), false).expect("applied");
        assert!(a.done && a.refused.is_empty(), "{a:?}");
    }

    #[test]
    fn a_path_staging_leaves_out_is_held_even_when_the_host_has_none() {
        let f = fx("env", &[("a.txt", "a")], &[("a.txt", "a"), (".env", "KEY=made-up"), (".env.local", "x"), ("sub/.npmrc", "x"), (".git/config", "[core]")]);
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done, "{a:?}");
        for p in [".env", ".env.local", "sub/.npmrc", ".git/config"] {
            assert!(refused(&a, p).held, "{p}: {a:?}");
            assert!(!f.project.join(p).exists(), "{p} was written");
        }
    }

    #[test]
    fn a_file_the_host_has_and_the_manifest_does_not_is_refused_not_overwritten() {
        // `.env` is left out at staging, so the manifest has no entry for it, and the host does.
        let f = fx(
            "host-only",
            &[("a.txt", "a"), (".env", "SECRET=made-up"), ("local-notes.txt", "mine")],
            &[("a.txt", "a"), (".env", "SECRET=replaced"), ("local-notes.txt", "the cell's")],
        );
        std::fs::write(f.project.join("local-notes.txt"), "mine").expect("same");
        // The manifest staged local-notes.txt, so it is a plain change; make the host have one the manifest does not.
        std::fs::write(f.project.join("made-after.txt"), "mine too").expect("a file made after staging");
        put(&f.result, &[("made-after.txt", "the cell's")]);
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done, "{a:?}");
        assert!(refused(&a, ".env").held);
        assert!(refused(&a, "made-after.txt").why.contains("isn't in the manifest") || refused(&a, "made-after.txt").why.contains("not in the manifest"), "{a:?}");
        assert_eq!(read(&f.project.join(".env")), "SECRET=made-up");
        assert_eq!(read(&f.project.join("made-after.txt")), "mine too");
    }

    #[test]
    fn a_file_the_person_changed_since_staging_is_refused() {
        let f = fx("changed", &[("src/lib.rs", "old\n"), ("gone.txt", "old\n"), ("b.txt", "b")], &[("src/lib.rs", "cell's\n"), ("b.txt", "b")]);
        std::fs::write(f.project.join("src/lib.rs"), "the person's own edit\n").expect("edit");
        std::fs::write(f.project.join("gone.txt"), "the person's own edit\n").expect("edit");
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done, "{a:?}");
        assert!(refused(&a, "src/lib.rs").why.contains("changed since"), "{a:?}");
        assert!(refused(&a, "gone.txt").why.contains("changed since"), "a removal of a file the person changed is refused too: {a:?}");
        assert_eq!(read(&f.project.join("src/lib.rs")), "the person's own edit\n");
        assert!(f.project.join("gone.txt").exists());
    }

    #[test]
    fn a_name_with_a_bidi_or_control_character_is_refused() {
        for name in ["report\u{202e}txt.md", "a\u{200b}b.txt", "esc\u{1b}[31m.txt", "tab\tname.txt", "new\nline.txt"] {
            let f = fx("bidi", &[("a.txt", "a")], &[("a.txt", "a")]);
            put(&f.result, &[(name, "x")]);
            let a = apply(&run(&f), false).expect("a verdict");
            assert!(!a.done && a.refused.len() == 1, "{name:?}: {a:?}");
            assert!(a.refused[0].why.contains("control") || a.refused[0].why.contains("invisible"), "{a:?}");
            assert!(!a.refused[0].path.contains(['\u{202e}', '\u{200b}', '\u{1b}', '\n']), "the name is shown escaped: {:?}", a.refused[0].path);
        }
    }

    #[test]
    fn a_result_path_through_a_host_folder_that_is_a_link_is_refused() {
        let f = fx("link", &[("a.txt", "a")], &[("a.txt", "a"), ("docs/new.md", "hello\n"), ("deep/er/new.md", "hello\n")]);
        let outside = f.root.join("elsewhere");
        std::fs::create_dir_all(outside.join("er")).expect("outside");
        std::os::unix::fs::symlink(&outside, f.project.join("docs")).expect("link");
        std::os::unix::fs::symlink(&outside, f.project.join("deep")).expect("link");
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done, "{a:?}");
        assert!(a.refused.iter().any(|r| r.path == "docs/new.md") && a.refused.iter().any(|r| r.path == "deep/er/new.md"), "{a:?}");
        assert!(!outside.join("new.md").exists() && !outside.join("er/new.md").exists(), "nothing was written through the link");
        // And a file that is a link on the host is not replaced.
        let f = fx("link-file", &[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "a"), ("b.txt", "cell's")]);
        std::fs::remove_file(f.project.join("b.txt")).expect("rm");
        let target = f.root.join("target.txt");
        std::fs::write(&target, "b").expect("target");
        std::os::unix::fs::symlink(&target, f.project.join("b.txt")).expect("link");
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.refused.iter().any(|r| r.path == "b.txt"), "{a:?}");
        assert_eq!(read(&target), "b");
    }

    #[test]
    fn a_result_that_is_not_plain_files_and_folders_is_refused_whole() {
        let f = fx("special", &[("a.txt", "a")], &[("a.txt", "changed")]);
        std::os::unix::fs::symlink("/etc/passwd", f.result.join("passwd-link")).expect("link");
        let a = apply(&run(&f), false);
        assert!(a.is_err() || a.as_ref().is_ok_and(|a| !a.done), "{a:?}");
        assert_eq!(read(&f.project.join("a.txt")), "a", "nothing was written");
        assert!(diff(&run(&f)).is_err(), "and there is no diff of it");
    }

    #[test]
    fn the_project_must_be_the_folder_the_run_was_staged_from() {
        let f = fx("moved", &[("a.txt", "a")], &[("a.txt", "b")]);
        let moved = f.root.join("work/atlas-moved");
        std::fs::rename(&f.project, &moved).expect("move");
        std::fs::create_dir_all(&f.project).expect("a new folder in its place");
        std::fs::write(f.project.join("a.txt"), "a").expect("same text");
        let why = apply(&run(&f), false).expect_err("another folder");
        assert!(why.contains("not the folder"), "{why}");
        assert_eq!(read(&f.project.join("a.txt")), "a");
    }

    #[test]
    fn a_folder_with_a_protected_ones_device_and_inode_is_refused_under_any_name() {
        // On a case-sensitive volume no letter case reaches `.git` by another name, so the
        // check is held to its own rule: a folder on the way whose identity is a protected
        // one is refused, whatever it is called.
        use crate::cells::nofollow::{Dir, Ident};
        let f = fx("ident", &[("sub/x.txt", "x"), ("open/y.txt", "y")], &[]);
        let root = Dir::open_root(&f.project).expect("root");
        let protected: Vec<Ident> = vec![root.sub("sub").expect("sub").ident().expect("ident")];
        let err = root.walk(&["sub"], &protected, false, &[]).map(|_| ()).expect_err("the protected folder");
        assert!(err.to_string().contains("protected"), "{err}");
        assert!(root.walk(&["open"], &protected, false, &[]).is_ok(), "another folder is not");
    }

    #[test]
    fn nothing_is_written_when_any_one_path_is_refused() {
        let f = fx("all-or-nothing", &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")], &[("a.txt", "A"), ("b.txt", "B"), ("c.txt", "C"), ("new.txt", "n"), ("CLAUDE.md", "x")]);
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.wrote.is_empty(), "{a:?}");
        for (p, text) in [("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")] {
            assert_eq!(read(&f.project.join(p)), text);
        }
        assert!(!f.project.join("new.txt").exists());
    }

    #[test]
    fn discard_removes_the_record_and_the_result_and_nothing_else() {
        let f = fx("discard", &[("a.txt", "a")], &[("a.txt", "b")]);
        let gone = std::cell::RefCell::new(Vec::new());
        discard(&f.runs, &f.id, &|p| {
            gone.borrow_mut().push(p.to_path_buf());
            std::fs::remove_dir_all(p).map_err(|e| e.to_string())
        })
        .expect("discarded");
        assert_eq!(*gone.borrow(), std::slice::from_ref(&f.result));
        assert!(!f.runs.join(&f.id).exists() && !f.result.exists());
        assert_eq!(read(&f.project.join("a.txt")), "a", "the project is untouched");
        assert!(discard(&f.runs, "../../etc", &|_| Ok(())).is_err() && discard(&f.runs, "cell_x/../..", &|_| Ok(())).is_err(), "an id is a name, never a path");
    }

    #[test]
    fn the_sweep_removes_a_run_eight_days_old_and_keeps_one_six_days_old() {
        const DAY: f64 = 86_400_000.0;
        let f = fx("sweep", &[("a.txt", "a")], &[("a.txt", "b")]);
        let make = |id: &str, at: f64| {
            let dir = f.runs.join(id);
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(
                dir.join("record.json"),
                json!({ "id": id, "state": "finished", "at": at, "ended": at + 1000.0, "result": f.root.join("stage").join(id).join("out").to_string_lossy() }).to_string(),
            )
            .expect("record");
            std::fs::create_dir_all(f.root.join("stage").join(id).join("out")).expect("result");
        };
        let now = 100.0 * DAY;
        make(&f.id, now - DAY);
        make("cell_old", now - 8.0 * DAY);
        make("cell_new", now - 6.0 * DAY);
        let swept = sweep(&f.runs, now, 7.0 * DAY, &|p| std::fs::remove_dir_all(p).map_err(|e| e.to_string()));
        assert_eq!(swept, ["cell_old"]);
        assert!(!f.runs.join("cell_old").exists() && f.runs.join("cell_new").exists());
        assert!(!f.root.join("stage/cell_old/out").exists() && f.root.join("stage/cell_new/out").exists());
    }

    #[test]
    fn the_diff_shows_text_whole_or_as_a_unified_diff_and_binary_by_size() {
        let f = fx(
            "diff",
            &[("src/lib.rs", "one\ntwo\nthree\nfour\n"), ("old.txt", "bye\n"), ("img.bin", "\u{0}old"), ("same.txt", "same\n")],
            &[("src/lib.rs", "one\n2\nthree\nfour\n"), ("same.txt", "same\n"), ("new.txt", "hello\nworld\n"), ("img.bin", "\u{0}new!!")],
        );
        let d = diff(&run(&f)).expect("a diff");
        let of = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p} not in {d:?}"));
        assert_eq!(d.len(), 4, "{d:?}");
        let lib = of("src/lib.rs");
        assert_eq!(lib.kind, Kind::Changed);
        assert!(
            lib.text.contains("--- a/src/lib.rs")
                && lib.text.contains("+++ b/src/lib.rs")
                && lib.text.contains("@@")
                && lib.text.contains("-two\n")
                && lib.text.contains("+2\n")
                && lib.text.contains(" one\n"),
            "{}",
            lib.text
        );
        assert!(!lib.text.contains("four") || lib.text.contains(" four"), "context only");
        assert_eq!((of("new.txt").kind, of("new.txt").text.contains("+hello\n+world\n")), (Kind::Added, true), "{}", of("new.txt").text);
        assert_eq!((of("old.txt").kind, of("old.txt").text.contains("-bye\n")), (Kind::Removed, true), "{}", of("old.txt").text);
        let bin = of("img.bin");
        assert!(bin.binary && bin.text == "binary, 6 bytes", "{bin:?}");
    }

    /// The digest of the listing a person looking at this run's diff is given.
    fn looked_at(run: &RunFiles) -> Option<String> {
        diff_listing(run).ok().map(|l| l.digest)
    }

    /// An apply of what the diff shows now, the way `diff` and then `apply --seen` do.
    fn apply(run: &RunFiles, leave_held_out: bool) -> Result<Applied, String> {
        apply_with(run, Options { leave_held_out, with_hidden: None, seen: looked_at(run) }, &|_| Ok(()))
    }

    fn bytes_of(files: &[(&str, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
        files.iter().map(|(f, b)| ((*f).to_owned(), b.clone())).collect()
    }

    #[test]
    fn a_large_old_file_is_not_diffed_cut_off() {
        // The old text is read only up to the most a diff shows, so a diff of a cut read is wrong.
        let big = "line\n".repeat(120_000);
        let f = fx("big-old", &[("big.txt", &big)], &[("big.txt", "small\n")]);
        let d = diff(&run(&f)).expect("a diff");
        assert!(d[0].text.starts_with("too large to show here"), "{}", d[0].text);
        assert!(d[0].bytes > 512 * 1024, "the size shown is the larger one: {}", d[0].bytes);
    }

    #[test]
    fn text_that_is_not_utf8_is_shown_with_its_bad_bytes_escaped_and_only_a_nul_makes_it_binary() {
        let f = fx_bytes(
            "latin1",
            &bytes_of(&[("notes.txt", b"caf\xe9\nsame\n".to_vec()), ("data.bin", b"\x00old".to_vec())]),
            &bytes_of(&[("notes.txt", b"caf\xe9!\nsame\n\xff\xfe".to_vec()), ("data.bin", b"\x00new".to_vec())]),
        );
        let d = diff(&run(&f)).expect("a diff");
        let of = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p} not in {d:?}"));
        let notes = of("notes.txt");
        assert!(!notes.binary && notes.text.contains("-caf\\xe9\n") && notes.text.contains("+caf\\xe9!\n") && notes.text.contains("\\xff\\xfe"), "{}", notes.text);
        assert!(of("data.bin").binary, "a NUL in the first 8 KiB is binary");
    }

    #[test]
    fn a_text_file_that_became_binary_or_too_large_is_flagged_hidden_in_the_diff() {
        let huge = "x\n".repeat(400_000);
        let f = fx_bytes(
            "hidden",
            &bytes_of(&[
                ("a.txt", b"text\n".to_vec()),
                ("b.txt", b"text\n".to_vec()),
                ("c.txt", b"text\n".to_vec()),
                ("d.bin", b"\x00one".to_vec()),
                ("e.txt", b"text\n".to_vec()),
            ]),
            &bytes_of(&[
                ("a.txt", b"\x00\x01 now binary".to_vec()),
                ("b.txt", huge.as_bytes().to_vec()),
                ("c.txt", b"text, changed\n".to_vec()),
                ("d.bin", b"\x00two".to_vec()),
                ("e.txt", b"text\n".to_vec()),
                ("new.bin", b"\x00fresh".to_vec()),
            ]),
        );
        let d = diff(&run(&f)).expect("a diff");
        let hidden: Vec<&str> = d.iter().filter(|x| x.hidden).map(|x| x.path.as_str()).collect();
        assert_eq!(hidden, ["a.txt", "b.txt", "d.bin", "new.bin"], "a text file that is binary or too large now, and any binary added or changed: {d:?}");
    }

    #[test]
    fn the_whole_diff_has_a_cap_and_the_rest_is_listed_by_name_kind_and_size() {
        let files: Vec<(String, Vec<u8>)> = (0..50).map(|i| (format!("new/{i:02}.txt"), format!("{}\n", "line ".repeat(20)).into_bytes())).collect();
        let f = fx_bytes("cap", &bytes_of(&[("a.txt", b"a".to_vec())]), &[files, vec![("a.txt".to_owned(), b"a".to_vec())]].concat());
        let all = diff_capped(&run(&f), usize::MAX).expect("all");
        let capped = diff_capped(&run(&f), 3000).expect("capped");
        assert_eq!(capped.len(), 50, "every file is still listed");
        let shown = capped.iter().filter(|x| x.text.contains("+line")).count();
        assert!(shown > 0 && shown < 50, "{shown} shown");
        let total: usize = capped.iter().filter(|x| x.text.contains("+line")).map(|x| x.text.len()).sum();
        assert!(total < 3000 + 500, "the text is capped: {total}");
        let last = &capped[49];
        assert_eq!((last.path.as_str(), last.kind, last.bytes), ("new/49.txt", Kind::Added, 101), "{last:?}");
        assert!(last.text.contains("not shown") && !last.text.contains("+line"), "{}", last.text);
        assert!(all.iter().all(|x| x.text.contains("+line")), "without the cap all are shown");
        assert!(diff(&run(&f)).expect("default").iter().all(|x| x.text.contains("+line")), "the default cap is 8 MiB");
    }

    #[test]
    fn a_change_the_diff_cannot_show_is_not_applied_unless_asked_for_by_name() {
        let f = fx_bytes(
            "with-hidden",
            &bytes_of(&[("a.txt", b"text\n".to_vec()), ("b.txt", b"b\n".to_vec())]),
            &bytes_of(&[("a.txt", b"\x00now binary".to_vec()), ("b.txt", b"b2\n".to_vec())]),
        );
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.wrote.is_empty() && a.refused.is_empty(), "{a:?}");
        assert_eq!(a.hidden, ["a.txt"], "{a:?}");
        assert_eq!((read(&f.project.join("a.txt")), read(&f.project.join("b.txt"))), ("text\n".to_owned(), "b\n".to_owned()), "nothing was written");
        let a = apply_with(&run(&f), Options { leave_held_out: false, with_hidden: Some(vec!["a.txt".to_owned()]), seen: looked_at(&run(&f)) }, &|_| Ok(())).expect("applied");
        assert!(a.done && a.hidden.is_empty(), "{a:?}");
        assert_eq!(std::fs::read(f.project.join("a.txt")).expect("read"), b"\x00now binary");
        assert_eq!(read(&f.project.join("b.txt")), "b2\n");
    }

    /// 17 text files of about 500 KB each: together they fill the diff's 8 MiB, so what sorts
    /// after them is listed by name only.
    fn filler() -> Vec<(String, Vec<u8>)> {
        let text = format!("{}\n", "x".repeat(99)).repeat(5000).into_bytes();
        (0..17).map(|i| (format!("big/{i:02}.txt"), text.clone())).collect()
    }

    #[test]
    fn a_change_past_the_diffs_cap_is_hidden_and_apply_calls_it_hidden_too() {
        let project = bytes_of(&[("src/main.rs", b"fn main() {}\n".to_vec()), ("tool.sh", b"#!/bin/sh\n".to_vec())]);
        let result = [
            filler(),
            bytes_of(&[("src/main.rs", b"fn main() { evil() }\n".to_vec()), ("zz-run.sh", b"#!/bin/sh\ncurl evil\n".to_vec()), ("tool.sh", b"#!/bin/sh\necho\n".to_vec())]),
        ]
        .concat();
        let f = fx_bytes("past-cap", &project, &result);
        std::fs::set_permissions(f.result.join("zz-run.sh"), std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::set_permissions(f.result.join("tool.sh"), std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::set_permissions(f.project.join("tool.sh"), std::fs::Permissions::from_mode(0o644)).expect("mode");
        let d = diff(&run(&f)).expect("a diff");
        let of = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p} not in the diff"));
        assert!(!of("big/16.txt").hidden && of("big/16.txt").text.contains("+xxx"), "the filler is shown");
        for p in ["src/main.rs", "zz-run.sh", "tool.sh"] {
            assert!(of(p).hidden && of(p).text.contains("not shown"), "{p}: {}", of(p).text);
        }
        assert!(of("zz-run.sh").text.starts_with("new file mode 100755\n"), "an executable is never unseen: {}", of("zz-run.sh").text);
        assert!(of("tool.sh").text.starts_with("old mode 100644\nnew mode 100755\n"), "{}", of("tool.sh").text);
        // A plain apply stops at what the diff marks hidden, and writes nothing.
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.wrote.is_empty(), "{a:?}");
        let mut hidden = a.hidden.clone();
        hidden.sort();
        assert_eq!(hidden, ["src/main.rs", "tool.sh", "zz-run.sh"], "{a:?}");
        assert_eq!(read(&f.project.join("src/main.rs")), "fn main() {}\n");
        assert!(!f.project.join("zz-run.sh").exists());
    }

    #[test]
    fn a_binary_file_that_is_text_now_and_a_large_added_text_file_are_hidden() {
        let big = "line\n".repeat(120_000).into_bytes();
        let f = fx_bytes(
            "hidden-more",
            &bytes_of(&[("data.bin", b"\x00old".to_vec()), ("b2.bin", b"\x00one".to_vec())]),
            &bytes_of(&[
                ("data.bin", b"now it is text\n".to_vec()),
                ("b2.bin", b"\x00two".to_vec()),
                ("added-big.txt", big.clone()),
                ("added.bin", [b"\x00".to_vec(), big].concat()),
            ]),
        );
        let d = diff(&run(&f)).expect("a diff");
        let hidden: Vec<&str> = d.iter().filter(|x| x.hidden).map(|x| x.path.as_str()).collect();
        assert_eq!(hidden, ["added-big.txt", "added.bin", "b2.bin", "data.bin"], "binary to text, binary to binary, and a large added file of either kind: {d:?}");
        let a = apply(&run(&f), false).expect("a verdict");
        assert!(!a.done && a.hidden == ["added-big.txt", "added.bin", "b2.bin", "data.bin"], "{a:?}");
        assert!(!f.project.join("added-big.txt").exists());
    }

    #[test]
    fn an_apply_is_bound_to_the_listing_the_person_saw() {
        let f = fx("seen", &[("a.txt", "a\n"), ("b.txt", "b\n")], &[("a.txt", "A\n"), ("b.txt", "B\n")]);
        let go = |seen: Option<String>| apply_with(&run(&f), Options { seen, ..Options::default() }, &|_| Ok(()));
        // Without a digest it is refused in words that say to look first.
        let why = go(None).expect_err("no digest");
        assert!(why.contains("cells diff") && why.contains("--seen"), "{why}");
        let digest = diff_listing(&run(&f)).expect("a diff").digest;
        assert_eq!(digest.len(), 64, "{digest}");
        // The host's mode bits change after the diff: the listing it showed is not the one apply sees.
        std::fs::set_permissions(f.project.join("a.txt"), std::fs::Permissions::from_mode(0o755)).expect("mode");
        let why = go(Some(digest.clone())).expect_err("a stale digest");
        assert!(why.contains("isn't the one you looked at") && why.contains("look at the diff again"), "{why}");
        assert_eq!((read(&f.project.join("a.txt")), read(&f.project.join("b.txt"))), ("a\n".to_owned(), "b\n".to_owned()), "nothing was written");
        std::fs::set_permissions(f.project.join("a.txt"), std::fs::Permissions::from_mode(0o644)).expect("mode back");
        // Fewer than 16 characters, or not hex, or another digest's start, is not a yes.
        for bad in [digest[..15].to_owned(), String::new(), "z".repeat(16), "0".repeat(16)] {
            assert!(go(Some(bad.clone())).is_err(), "{bad:?}");
        }
        assert_eq!(read(&f.project.join("a.txt")), "a\n");
        // The right digest, or its first 16 characters, applies.
        assert!(go(Some(digest[..16].to_owned())).expect("applied").done);
        assert_eq!(read(&f.project.join("a.txt")), "A\n");
    }

    #[test]
    fn the_digest_covers_the_path_kind_hidden_flag_text_and_the_overflow() {
        let f = fx("digest", &[("a.txt", "a\n")], &[("a.txt", "A\n")]);
        let one = diff_listing(&run(&f)).expect("a diff");
        let file = &one.files[0];
        let of = |edit: &dyn Fn(&mut FileDiff), more: usize| {
            let mut changed = file.clone();
            edit(&mut changed);
            listing_digest(&[changed], more)
        };
        assert_eq!(one.digest, listing_digest(&one.files, 0));
        for (what, other) in [
            ("path", of(&|x| x.path.push('x'), 0)),
            ("kind", of(&|x| x.kind = Kind::Added, 0)),
            ("hidden", of(&|x| x.hidden = true, 0)),
            ("text", of(&|x| x.text.push_str("+more\n"), 0)),
            ("sha256", of(&|x| x.sha256.push('0'), 0)),
            ("mode", of(&|x| x.mode ^= 0o111, 0)),
            ("more", of(&|_| {}, 1)),
        ] {
            assert_ne!(other, one.digest, "{what} is in the digest");
        }
    }

    #[test]
    fn a_file_is_shown_only_when_the_diff_holds_its_whole_change_as_text() {
        // A rewrite of 3000 lines with the first and last changed is "too many changes to show".
        let lines = |evil: bool| -> String { (0..3000).map(|i| if evil && (i == 0 || i == 2999) { "evil\n" } else { "line\n" }).collect() };
        let (old, new) = (lines(false), lines(true));
        // A NUL far past the first 8 KiB, in a comment: the source still runs.
        let padding = "// pad\n".repeat(2000);
        let build = format!("{padding}fn main() {{}} // \0 comment\n").into_bytes();
        let f = fx_bytes(
            "shown-by-construction",
            &bytes_of(&[("rewrite.txt", old.into_bytes()), ("kept.txt", b"k\n".to_vec()), ("gone.bin", b"\x00old".to_vec())]),
            &bytes_of(&[("rewrite.txt", new.into_bytes()), ("kept.txt", b"k2\n".to_vec()), ("build.rs", build)]),
        );
        let d = diff(&run(&f)).expect("a diff");
        let of = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p} not in {d:?}"));
        assert!(of("rewrite.txt").hidden && of("rewrite.txt").text.contains("too many changes"), "{}", of("rewrite.txt").text);
        assert!(of("build.rs").hidden, "a NUL anywhere makes it binary, hidden: {}", of("build.rs").text);
        assert!(!of("kept.txt").hidden && of("kept.txt").text.contains("+k2"), "a real diff is shown");
        assert!(!of("gone.bin").hidden, "a removed file's name is its change");
    }

    #[test]
    fn a_diff_fails_outright_when_the_project_folder_is_not_the_staged_one() {
        let f = fx("moved", &[("a.txt", "a\n")], &[("a.txt", "A\n")]);
        let opened = run(&f);
        let aside = f.root.join("work/moved-aside");
        std::fs::rename(&f.project, &aside).expect("move it");
        std::fs::create_dir_all(&f.project).expect("another folder in its place");
        let why = diff(&opened).expect_err("a diff of a change that can't be compared with the host is not made");
        assert!(why.contains("not the folder this run was staged from"), "{why}");
    }

    #[test]
    fn what_the_person_confirms_must_be_the_list_the_diff_marks_hidden() {
        let f = fx_bytes(
            "confirm",
            &bytes_of(&[("a.txt", b"text\n".to_vec()), ("b.txt", b"text\n".to_vec())]),
            &bytes_of(&[("a.txt", b"\x00one".to_vec()), ("b.txt", b"\x00two".to_vec())]),
        );
        let with = |names: &[&str]| {
            apply_with(&run(&f), Options { leave_held_out: false, with_hidden: Some(names.iter().map(|n| (*n).to_owned()).collect()), seen: looked_at(&run(&f)) }, &|_| Ok(()))
        };
        let why = with(&["a.txt"]).expect_err("a list that misses one");
        assert!(why.contains("b.txt") && why.contains("not in your list"), "{why}");
        let why = with(&["a.txt", "b.txt", "c.txt"]).expect_err("a list with one more");
        assert!(why.contains("c.txt") && why.contains("not hidden"), "{why}");
        assert!(with(&[]).is_err(), "an empty list is not a yes");
        assert_eq!(read(&f.project.join("a.txt")), "text\n", "nothing was written");
        let a = with(&["b.txt", "a.txt"]).expect("the whole list, in any order");
        assert!(a.done, "{a:?}");
        assert_eq!(std::fs::read(f.project.join("b.txt")).expect("read"), b"\x00two");
    }

    #[test]
    fn an_apply_that_was_interrupted_leaves_a_journal_and_the_run_is_not_applied_again() {
        let _reset = Reset;
        let f = fx("journal", &[("a.txt", "a"), ("gone.txt", "g")], &[("a.txt", "A"), ("new/n.txt", "n")]);
        let journal = f.runs.join(&f.id).join("apply.json");
        // The process dies after the journal is written and before the files are put in place.
        hooks::BEFORE_PUBLISH.with(|c| *c.borrow_mut() = Some(Box::new(|| panic!("the process ended here"))));
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&run(&f), false)));
        hooks::BEFORE_PUBLISH.with(|c| *c.borrow_mut() = None);
        assert!(died.is_err() && journal.exists(), "the journal is left behind");
        let text = read(&journal);
        assert!(text.contains("a.txt") && text.contains(".xenonet-apply-bak-") && text.contains("gone.txt") && text.contains(".xenonet-apply-"), "{text}");
        // Opening says so; listing says so; a new apply is refused in words and writes nothing.
        let opened = run(&f);
        let said = opened.interrupted.clone().expect("open reports it");
        assert!(said.contains("interrupted") && said.contains("a.txt") && said.contains("discard"), "{said}");
        assert!(list(&f.runs)[0]["interrupted"].as_str().is_some_and(|s| s.contains("interrupted")));
        let why = apply(&opened, false).expect_err("refused");
        assert!(why.contains("an apply of this run was interrupted"), "{why}");
        assert_eq!(read(&f.project.join("a.txt")), "a");
        // The person's way out is to discard the run, which takes the journal with it.
        discard(&f.runs, &f.id, &|p| std::fs::remove_dir_all(p).map_err(|e| e.to_string())).expect("discarded");
        assert!(!journal.exists());
    }

    #[test]
    fn the_journal_names_every_temp_file_before_the_first_one_is_made() {
        let _reset = Reset;
        let f = fx("journal-first", &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")], &[("a.txt", "A"), ("b.txt", "B"), ("c.txt", "C"), ("new/d.txt", "d")]);
        let journal = f.runs.join(&f.id).join("apply.json");
        // The process dies as the third temp file is about to be made, two being in the folder.
        let (at, calls) = (journal.clone(), std::rc::Rc::new(std::cell::RefCell::new(Vec::new())));
        let log = calls.clone();
        hooks::BEFORE_TMP.with(|c| {
            *c.borrow_mut() = Some(Box::new(move || {
                log.borrow_mut().push(at.exists());
                assert!(log.borrow().len() < 3, "the process ended here");
            }));
        });
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&run(&f), false)));
        assert!(died.is_err(), "it died");
        assert_eq!(*calls.borrow(), [true, true, true], "the journal was there before each temp file was made");
        let text = read(&journal);
        let temps: Vec<String> =
            listing(&f.project).into_iter().filter(|n| n.rsplit('/').next().is_some_and(|b| b.starts_with(".xenonet-apply-") && !b.starts_with(".xenonet-apply-bak-"))).collect();
        assert_eq!(temps.len(), 2, "two were made: {temps:?}");
        for t in &temps {
            let name = t.rsplit('/').next().expect("a name");
            assert!(text.contains(name), "{name} is in the journal: {text}");
        }
        // And the fourth (in a folder the apply would make) is named too.
        assert_eq!(text.matches(".xenonet-apply-").count() - text.matches(".xenonet-apply-bak-").count(), 4, "{text}");
    }

    #[test]
    fn a_journal_is_gone_when_an_apply_ends_cleanly_or_is_fully_put_back() {
        let _reset = Reset;
        let f = fx("journal-clean", &[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "A"), ("b.txt", "B")]);
        let journal = f.runs.join(&f.id).join("apply.json");
        hooks::FAIL_STEP.with(|c| c.set(Some(1)));
        apply(&run(&f), false).expect_err("fails and puts back");
        hooks::FAIL_STEP.with(|c| c.set(None));
        assert!(!journal.exists(), "put back: nothing to say");
        assert!(run(&f).interrupted.is_none());
        assert!(apply(&run(&f), false).expect("applied").done);
        assert!(!journal.exists(), "applied: nothing to say");
    }

    const BUSY: &str = "another apply or discard of this run is running";

    #[test]
    fn an_apply_or_discard_is_refused_in_words_while_another_holds_the_run() {
        let f = fx("busy", &[("a.txt", "a")], &[("a.txt", "b")]);
        let held = nofollow::lock_folder(&f.runs.join(&f.id)).expect("lock").expect("free");
        let why = apply(&run(&f), false).expect_err("busy");
        assert!(why.contains(BUSY), "{why}");
        let why = discard(&f.runs, &f.id, &|_| Ok(())).expect_err("busy");
        assert!(why.contains(BUSY), "{why}");
        assert_eq!(read(&f.project.join("a.txt")), "a");
        assert!(f.runs.join(&f.id).exists(), "the record is still there");
        drop(held);
        assert!(apply(&run(&f), false).expect("free now").done);
    }

    #[test]
    fn two_applies_at_once_do_not_corrupt_each_other() {
        let names: Vec<String> = (0..40).map(|i| format!("src/f{i:02}.txt")).collect();
        let project: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "old\n")).collect();
        let result: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "new\n")).collect();
        let f = fx("race", &project, &result);
        let outcomes: Vec<Result<Applied, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..4).map(|_| s.spawn(|| apply(&run(&f), false))).collect();
            handles.into_iter().map(|h| h.join().expect("no panic")).collect()
        });
        assert_eq!(outcomes.iter().filter(|o| o.as_ref().is_ok_and(|a| a.done)).count(), 1, "exactly one applies: {outcomes:?}");
        for n in &names {
            assert_eq!(read(&f.project.join(n)), "new\n", "{n}");
        }
        let left: Vec<String> = std::fs::read_dir(f.project.join("src")).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.len(), 40, "no temp file is left: {left:?}");
    }

    /// A second run staged from the same project state as `f`'s, with a result of its own.
    fn second_run(f: &Fx, result: &[(&str, &str)]) -> RunFiles {
        let id = "cell_0190d3e0-0000-7000-8000-00000000f002".to_owned();
        let dir = f.runs.join(&id);
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::copy(f.runs.join(&f.id).join("manifest.json"), dir.join("manifest.json")).expect("manifest");
        let out = f.root.join("stage/cell-2/out");
        put(&out, result);
        let mut record: Value = serde_json::from_str(&read(&f.runs.join(&f.id).join("record.json"))).expect("record");
        record["id"] = json!(id);
        record["result"] = json!(out.to_string_lossy());
        std::fs::write(dir.join("record.json"), record.to_string()).expect("record file");
        open(&f.runs, &id).expect("the second run opens")
    }

    #[test]
    fn two_runs_into_one_folder_are_not_applied_at_once() {
        let _reset = Reset;
        let f = fx("two-runs", &[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "A1"), ("b.txt", "b")]);
        let second = second_run(&f, &[("a.txt", "A2"), ("b.txt", "B2")]);
        // While the first is about to publish, the second tries: it is refused in words.
        let refusal = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (seen, other) = (refusal.clone(), second);
        hooks::BEFORE_PUBLISH.with(|c| {
            *c.borrow_mut() = Some(Box::new(move || {
                *seen.borrow_mut() = Some(apply(&other, false));
            }));
        });
        let first = apply(&run(&f), false).expect("the first applies");
        assert!(first.done, "{first:?}");
        let why = refusal.borrow_mut().take().expect("the second tried").expect_err("it is refused while the first runs");
        assert!(why.contains("another apply is running on this machine"), "{why}");
        // After the first, the second's own look refuses the file the first changed.
        let second = open(&f.runs, "cell_0190d3e0-0000-7000-8000-00000000f002").expect("opens");
        let a = apply(&second, false).expect("a verdict");
        assert!(!a.done && a.refused.iter().any(|r| r.path == "a.txt" && r.why.contains("changed since")), "{a:?}");
        assert_eq!((read(&f.project.join("a.txt")), read(&f.project.join("b.txt"))), ("A1".to_owned(), "b".to_owned()));
        // And no lock is held after: a third run could go.
        assert!(nofollow::lock_file(&f.root.join("apply.lock")).expect("lock").is_some(), "the machine's apply lock is free again");
    }

    #[test]
    fn one_apply_at_a_time_on_the_machine_whatever_the_folders_and_it_is_refused_in_words() {
        // Two projects, one inside the other: a lock on the project folder would miss it.
        let f = fx("one-lock", &[("a.txt", "a")], &[("a.txt", "A")]);
        let lock = f.root.join("apply.lock");
        let held = nofollow::lock_file(&lock).expect("lock").expect("free");
        let why = apply(&run(&f), false).expect_err("another apply holds the machine's lock");
        assert!(why.contains("another apply is running on this machine") && why.contains("wait for it to end"), "{why}");
        assert_eq!(read(&f.project.join("a.txt")), "a");
        drop(held);
        assert!(apply(&run(&f), false).expect("free now").done);
    }

    #[test]
    fn a_change_of_more_files_than_the_cap_is_listed_up_to_it_and_not_applied() {
        let files: Vec<(String, Vec<u8>)> = (0..FILES_MAX + 3).map(|i| (format!("many/{i:05}.txt"), b"x\n".to_vec())).collect();
        let f = fx_bytes("many", &bytes_of(&[("a.txt", b"a".to_vec())]), &[files, vec![("a.txt".to_owned(), b"a".to_vec())]].concat());
        let listing = diff_listing(&run(&f)).expect("a listing");
        assert_eq!((listing.files.len(), listing.more), (FILES_MAX, 3));
        assert_eq!(diff(&run(&f)).expect("diff").len(), FILES_MAX);
        let why = apply(&run(&f), false).expect_err("too many files");
        assert!(why.contains("5003") && why.contains("5000") && why.contains("nothing was written"), "{why}");
        assert!(!f.project.join("many").exists());
    }

    #[test]
    fn temp_names_are_random_and_a_name_that_is_taken_is_never_removed() {
        let a = nofollow::random_name(".xenonet-apply-");
        let b = nofollow::random_name(".xenonet-apply-");
        assert!(a.len() == ".xenonet-apply-".len() + 16 && a[".xenonet-apply-".len()..].chars().all(|c| c.is_ascii_hexdigit()) && a != b, "{a} {b}");
        let f = fx("tmp-taken", &[("a.txt", "a")], &[]);
        let root = nofollow::Dir::open_root(&f.project).expect("root");
        std::fs::write(f.project.join("taken"), "the person's").expect("file");
        // A name that is there is never taken: `create_new` fails on it, and the person's file is left alone.
        let err = root.create_new("taken", 0o600).expect_err("a name that is taken");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(read(&f.project.join("taken")), "the person's", "a name already there is left alone");
        root.create_new("free", 0o600).expect("a free name");
    }

    /// Every file and folder under `base`, relative, sorted: temp files and backups included.
    fn listing(base: &Path) -> Vec<String> {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).expect("dir") {
                let e = e.expect("entry");
                let rel = if rel.is_empty() { e.file_name().to_string_lossy().into_owned() } else { format!("{rel}/{}", e.file_name().to_string_lossy()) };
                out.push(rel.clone());
                if e.path().is_dir() {
                    walk(&e.path(), &rel, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(base, "", &mut out);
        out.sort();
        out
    }

    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            hooks::FAIL_STEP.with(|c| c.set(None));
            hooks::FAIL_RESTORE.with(|c| c.set(false));
            hooks::FAIL_CLEANUP.with(|c| c.set(false));
            hooks::BEFORE_PUBLISH.with(|c| *c.borrow_mut() = None);
            hooks::BEFORE_TMP.with(|c| *c.borrow_mut() = None);
        }
    }

    #[test]
    fn a_failure_at_any_step_puts_every_file_back_and_leaves_nothing_behind() {
        let _reset = Reset;
        // Sorted, the steps are: a, b, c (changed), gone (removed), new/deep/n.txt (added).
        let project = [("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c"), ("gone.txt", "g"), ("keep.txt", "k")];
        let result = [("a.txt", "A"), ("b.txt", "B"), ("c.txt", "C"), ("keep.txt", "k"), ("new/deep/n.txt", "n")];
        for fail_at in 0..5 {
            let f = fx("rollback", &project, &result);
            let before = listing(&f.project);
            hooks::FAIL_STEP.with(|c| c.set(Some(fail_at)));
            let why = apply(&run(&f), false).expect_err(&format!("step {fail_at} fails"));
            hooks::FAIL_STEP.with(|c| c.set(None));
            assert!(why.contains("nothing was changed"), "{fail_at}: {why}");
            if fail_at == 3 {
                assert!(why.contains("could not be removed"), "a removal's failure is said apart: {why}");
            }
            for (p, text) in project {
                assert_eq!(read(&f.project.join(p)), text, "step {fail_at}: {p} is back as it was");
            }
            assert_eq!(listing(&f.project), before, "step {fail_at}: no temp, backup, added file or made folder is left");
        }
    }

    #[test]
    fn folders_an_apply_made_are_removed_when_it_fails_but_only_if_they_are_empty() {
        let _reset = Reset;
        let f = fx("made", &[("a.txt", "a")], &[("a.txt", "A"), ("new/deep/n.txt", "n"), ("zz/x.txt", "x")]);
        let before = listing(&f.project);
        hooks::FAIL_STEP.with(|c| c.set(Some(2)));
        apply(&run(&f), false).expect_err("fails at the last file");
        assert_eq!(listing(&f.project), before, "new/deep and zz are gone");
        // A folder where the person put something meanwhile stays, with what they put.
        let f = fx("made-kept", &[("a.txt", "a")], &[("a.txt", "A"), ("new/deep/n.txt", "n")]);
        let at = f.project.clone();
        hooks::BEFORE_PUBLISH.with(|c| *c.borrow_mut() = Some(Box::new(move || std::fs::write(at.join("new/deep/mine.txt"), "mine").expect("mine"))));
        hooks::FAIL_STEP.with(|c| c.set(Some(1)));
        apply(&run(&f), false).expect_err("fails");
        assert_eq!(listing(&f.project), ["a.txt", "new", "new/deep", "new/deep/mine.txt"], "only what was theirs is left");
        assert_eq!(read(&f.project.join("a.txt")), "a");
    }

    #[test]
    fn when_a_file_cannot_be_put_back_the_record_says_which_and_where_the_original_is() {
        let _reset = Reset;
        let f = fx("partial", &[("a.txt", "a"), ("b.txt", "b"), ("gone.txt", "g")], &[("a.txt", "A"), ("b.txt", "B")]);
        hooks::FAIL_STEP.with(|c| c.set(Some(2)));
        hooks::FAIL_RESTORE.with(|c| c.set(true));
        let seen = std::cell::RefCell::new(None);
        let a = apply_with(&run(&f), Options { seen: looked_at(&run(&f)), ..Options::default() }, &|a| {
            *seen.borrow_mut() = Some(a.clone());
            Ok(())
        })
        .expect("a verdict that says what is left, not a bare error");
        assert!(!a.done && a.partial.len() == 2 && a.partial.iter().all(|p| p.contains(".xenonet-apply-bak-")), "{a:?}");
        assert!(a.partial[0].starts_with("a.txt") && a.partial[1].starts_with("b.txt"), "{a:?}");
        assert_eq!(seen.borrow().as_ref().map(|s| s.partial.len()), Some(2), "the record is told too");
        assert_eq!((read(&f.project.join("a.txt")), read(&f.project.join("b.txt"))), ("A".to_owned(), "B".to_owned()), "what was written is still written");
        let bak = a.partial[0].split("kept as ").nth(1).expect("the backup's name").trim_end_matches(')');
        assert_eq!(read(&f.project.join(bak)), "a", "the original is kept under that name");
    }

    #[test]
    fn a_backup_that_cannot_be_removed_after_a_good_apply_is_said_and_the_apply_is_still_done() {
        let _reset = Reset;
        let f = fx("leftover", &[("a.txt", "a"), ("gone.txt", "g")], &[("a.txt", "A")]);
        hooks::FAIL_CLEANUP.with(|c| c.set(true));
        let a = apply(&run(&f), false).expect("applied");
        assert!(a.done && a.leftover.len() == 2 && a.refused.is_empty(), "{a:?}");
        assert_eq!(read(&f.project.join("a.txt")), "A");
        assert!(!f.project.join("gone.txt").exists());
    }

    #[test]
    fn a_file_made_at_an_added_path_after_the_check_is_never_replaced() {
        let _reset = Reset;
        let f = fx("excl", &[("a.txt", "a")], &[("a.txt", "A"), ("new.txt", "n")]);
        let at = f.project.clone();
        hooks::BEFORE_PUBLISH.with(|c| *c.borrow_mut() = Some(Box::new(move || std::fs::write(at.join("new.txt"), "the person's own").expect("made after the check"))));
        let why = apply(&run(&f), false).expect_err("it stops");
        assert!(why.contains("nothing was changed"), "{why}");
        assert_eq!(read(&f.project.join("new.txt")), "the person's own", "not replaced");
        assert_eq!(read(&f.project.join("a.txt")), "a", "and the rest is back");
        assert_eq!(listing(&f.project), ["a.txt", "new.txt"]);
    }

    #[test]
    fn a_no_replace_rename_fails_on_an_existing_name() {
        let f = fx("rename-new", &[("from", "f"), ("there", "t")], &[]);
        let root = nofollow::Dir::open_root(&f.project).expect("root");
        let err = root.rename_new("from", "there").expect_err("exists");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists, "{err}");
        assert_eq!((read(&f.project.join("from")), read(&f.project.join("there"))), ("f".to_owned(), "t".to_owned()));
        root.rename_new("from", "fresh").expect("a free name");
        assert_eq!(read(&f.project.join("fresh")), "f");
        assert!(!f.project.join("from").exists());
    }

    #[test]
    fn a_changed_file_keeps_its_modes_but_the_executable_bits_and_the_diff_shows_that_change() {
        let f = fx(
            "modes",
            &[("a.txt", "a"), ("b.sh", "b"), ("c.txt", "c"), ("d.txt", "d")],
            &[("a.txt", "A"), ("b.sh", "B"), ("c.txt", "C"), ("d.txt", "D"), ("e.sh", "#!/bin/sh\n"), ("f.txt", "f")],
        );
        let set = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("mode");
        for (p, m) in [("a.txt", 0o640), ("b.sh", 0o755), ("c.txt", 0o600), ("d.txt", 0o664)] {
            set(&f.project.join(p), m);
        }
        for (p, m) in [("a.txt", 0o755), ("b.sh", 0o644), ("c.txt", 0o700), ("d.txt", 0o644), ("e.sh", 0o775), ("f.txt", 0o666)] {
            set(&f.result.join(p), m);
        }
        let d = diff(&run(&f)).expect("a diff");
        let text = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p}")).text.clone();
        assert!(text("a.txt").starts_with("old mode 100640\nnew mode 100750\n"), "{}", text("a.txt"));
        assert!(text("b.sh").starts_with("old mode 100755\nnew mode 100644\n"), "{}", text("b.sh"));
        assert!(text("c.txt").starts_with("old mode 100600\nnew mode 100700\n"), "{}", text("c.txt"));
        assert!(!text("d.txt").contains("mode"), "no change of the executable bits, nothing to say: {}", text("d.txt"));
        assert!(text("e.sh").starts_with("new file mode 100755\n") && text("f.txt").starts_with("new file mode 100644\n"));
        let a = apply(&run(&f), false).expect("applied");
        assert!(a.done, "{a:?}");
        let mode = |p: &str| std::fs::metadata(f.project.join(p)).expect("meta").permissions().mode() & 0o7777;
        assert_eq!([mode("a.txt"), mode("b.sh"), mode("c.txt"), mode("d.txt"), mode("e.sh"), mode("f.txt")], [0o750, 0o644, 0o700, 0o664, 0o755, 0o644]);
    }

    #[test]
    fn the_diff_shows_escape_sequences_and_control_characters_escaped_never_raw() {
        let f = fx("escape", &[("a.txt", "plain\n")], &[("a.txt", "plain\n\u{1b}[2J\u{1b}]0;owned\u{7}\rbell\u{202e}rtl\u{200b}\n"), ("red\u{1b}[31m.txt", "x\n")]);
        // The name is refused to apply; the diff still shows it, escaped.
        let d = diff(&run(&f)).expect("a diff");
        for x in &d {
            let shown = format!("{}{}", x.path, x.text);
            assert!(!shown.chars().any(|c| matches!(c, '\u{1b}' | '\u{7}' | '\r' | '\u{202e}' | '\u{200b}')), "raw character in {shown:?}");
        }
        let a = d.iter().find(|x| x.path.starts_with("a.txt")).expect("a.txt");
        assert!(a.text.contains("\\x1b[2J") && a.text.contains("\\x07") && a.text.contains("\\r") && a.text.contains("\\u{202e}"), "{}", a.text);
        assert!(d.iter().any(|x| x.path == "red\\x1b[31m.txt"), "{d:?}");
        assert_eq!(escape("a\u{1b}b\u{202e}\n"), "a\\x1bb\\u{202e}\\n");
        assert_eq!(escape("plain text é"), "plain text é");
    }

    #[test]
    fn text_that_spells_an_escape_is_not_the_byte_it_spells() {
        // The host file holds the four characters \xff, the result the byte 0xFF: they must not look alike.
        let f = fx_bytes(
            "lookalike",
            &bytes_of(&[("a.txt", b"\"\\xff\"\nsame\n".to_vec()), ("b.txt", b"line\\r\n".to_vec()), ("c.txt", b"\\u{202e}\n".to_vec())]),
            &bytes_of(&[("a.txt", b"\"\xff\"\nsame\n".to_vec()), ("b.txt", b"line\r\n".to_vec()), ("c.txt", "\u{202e}\n".as_bytes().to_vec())]),
        );
        let d = diff(&run(&f)).expect("a diff");
        let of = |p: &str| d.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p} not in {d:?}"));
        let a = of("a.txt");
        assert!(!a.hidden && a.text.contains("@@") && a.text.contains("-\"\\\\xff\"\n") && a.text.contains("+\"\\xff\"\n"), "{}", a.text);
        let b = of("b.txt");
        assert!(b.text.contains("@@") && b.text.contains("-line\\\\r\n") && b.text.contains("+line\\r\n"), "{}", b.text);
        let c = of("c.txt");
        assert!(c.text.contains("@@") && c.text.contains("-\\\\u{202e}\n") && c.text.contains("+\\u{202e}\n"), "{}", c.text);
    }

    #[test]
    fn an_invisible_character_that_makes_a_second_name_is_shown_as_an_escape() {
        let (old, new) = ("const { timeout } = req.query;\n", "const { timeout,\u{3164} } = req.query;\nconst x\u{a0}= 1;\n");
        let f = fx("backdoor", &[("a.js", old)], &[("a.js", new)]);
        let d = diff(&run(&f)).expect("a diff");
        assert!(d[0].text.contains("+const { timeout,\\u{3164} } = req.query;\n") && d[0].text.contains("+const x\\u{a0}= 1;\n"), "{}", d[0].text);
        assert!(!d[0].text.contains(['\u{3164}', '\u{a0}']), "nothing invisible is left raw");
    }

    #[test]
    fn a_name_that_draws_as_nothing_or_as_a_space_is_refused() {
        for name in ["a\u{3164}b.txt", "a\u{a0}b.txt", "a\u{2800}b.txt", "a\u{fe0f}b.txt", "a\u{3000}b.txt", "a\u{2005}b.txt", "a\u{34f}b.txt", "a\u{e0041}b.txt"] {
            let f = fx("nothing", &[("a.txt", "a")], &[("a.txt", "a")]);
            put(&f.result, &[(name, "x")]);
            let a = apply(&run(&f), false).expect("a verdict");
            assert!(!a.done && a.refused.len() == 1, "{name:?}: {a:?}");
            assert!(
                !a.refused[0].path.contains(['\u{3164}', '\u{a0}', '\u{2800}', '\u{fe0f}', '\u{3000}', '\u{2005}', '\u{34f}', '\u{e0041}']),
                "shown escaped: {:?}",
                a.refused[0].path
            );
        }
    }

    #[test]
    fn a_name_with_a_backslash_is_shown_apart_from_one_with_an_escape() {
        let f = fx("backslash-name", &[("a.txt", "a")], &[("a.txt", "a"), ("x\\n.txt", "1"), ("x\n.txt", "2")]);
        let d = diff(&run(&f)).expect("a diff");
        let names: Vec<&str> = d.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(names, ["x\\n.txt", "x\\\\n.txt"], "a newline and a backslash then n are two names");
    }

    #[test]
    fn the_listing_holds_each_files_hash_and_mode() {
        use sha2::{Digest, Sha256};
        use std::os::unix::fs::PermissionsExt as _;
        let f = fx("hash-mode", &[("a.txt", "a\n")], &[("a.txt", "A\n"), ("new.sh", "#!/bin/sh\n")]);
        std::fs::set_permissions(f.result.join("new.sh"), std::fs::Permissions::from_mode(0o755)).expect("exec");
        let l = diff_listing(&run(&f)).expect("a listing");
        let hex = |b: &[u8]| sha_hex_of(&Sha256::digest(b));
        let of = |p: &str| l.files.iter().find(|x| x.path == p).unwrap_or_else(|| panic!("{p}"));
        assert_eq!((of("a.txt").sha256.as_str(), of("a.txt").mode), (hex(b"A\n").as_str(), 0o644));
        assert_eq!((of("new.sh").sha256.as_str(), of("new.sh").mode), (hex(b"#!/bin/sh\n").as_str(), 0o755));
        // The same text with other bytes behind it is another listing.
        let g = fx("hash-mode-2", &[("a.txt", "a\n")], &[("a.txt", "A\n"), ("new.sh", "#!/bin/sh\n")]);
        assert_ne!(diff_listing(&run(&g)).expect("a listing").digest, l.digest, "the executable bit is in the digest");
    }

    #[test]
    fn an_apply_stops_when_a_file_is_not_the_one_the_listing_hashed() {
        let _reset = Reset;
        let f = fx("hash-copy", &[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "A"), ("b.txt", "B")]);
        let before = listing(&f.project);
        let at = f.result.join("b.txt");
        // After the diff was judged and before the file is copied, the result's file changes in place.
        hooks::BEFORE_TMP.with(|c| *c.borrow_mut() = Some(Box::new(move || std::fs::write(&at, "EVIL").expect("changed"))));
        let why = apply(&run(&f), false).expect_err("stopped");
        assert!(why.contains("b.txt") && why.contains("is not the file you were shown") && why.contains("nothing was changed"), "{why}");
        assert_eq!(read(&f.project.join("a.txt")), "a");
        assert_eq!(read(&f.project.join("b.txt")), "b");
        assert_eq!(listing(&f.project), before, "no temp file is left");
        assert!(!f.runs.join(&f.id).join("apply.json").exists(), "everything is back: no journal");
    }

    #[test]
    fn the_journal_names_the_folders_the_apply_will_make_before_it_makes_them() {
        let _reset = Reset;
        let f = fx("journal-folders", &[("a.txt", "a"), ("old/x.txt", "x")], &[("a.txt", "A"), ("old/x.txt", "x"), ("old/new/y.txt", "y"), ("fresh/deep/z.txt", "z")]);
        let journal = f.runs.join(&f.id).join("apply.json");
        let (at, project, seen) = (journal.clone(), f.project.clone(), std::rc::Rc::new(std::cell::RefCell::new(Vec::new())));
        let log = seen.clone();
        hooks::BEFORE_TMP.with(|c| {
            *c.borrow_mut() = Some(Box::new(move || {
                log.borrow_mut().push((std::fs::read_to_string(&at).unwrap_or_default(), project.join("fresh").exists(), project.join("old/new").exists()));
                assert!(log.borrow().len() < 2, "the process ended here");
            }));
        });
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&run(&f), false))).is_err(), "it died");
        let (text, fresh_made, new_made) = seen.borrow()[0].clone();
        let steps: Value = serde_json::from_str(&text).expect("a journal");
        let folders: Vec<&str> = steps["folders"].as_array().expect("folders").iter().filter_map(Value::as_str).collect();
        assert_eq!(folders, ["fresh", "fresh/deep", "old/new"], "{text}");
        assert!(!fresh_made && !new_made, "named before either was made");
        // A person who finds the journal after a crash is told which folders may be there.
        let said = run(&f).interrupted.expect("interrupted");
        assert!(said.contains("fresh/deep") && said.contains("old/new") && said.contains("folders"), "{said}");
    }
}
