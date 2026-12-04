//! What a guarded turn (a run for others, or a turn of a session a guest
//! network reached) leaves in a folder that a later session would read as
//! the person's own: the agent instruction files, the config the sandbox
//! holds back, and the files an existing instruction file imports with
//! `@path`. The sandbox keeps the run from writing them; this is the check
//! that doesn't depend on the sandbox holding (and the only one for an app
//! whose sandbox can't name files): the folder is noted before the turn,
//! and after it a new or changed one is removed or put back.
//!
//! The walk follows no link, names are compared folded, a file is known by
//! its content hash (a stream, so a long one is too), its inode and its
//! mode, and the changes are made through folders opened without following
//! a link. The note is kept on disk until the check is done, so a service
//! that restarts meanwhile still does it.

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A file read whole is kept to put back when it is at most this long.
const WHOLE: u64 = 4 << 20;
/// How deep a chain of `@path` imports is followed.
const IMPORT_DEPTH: usize = 5;
/// Folders and files at any depth the sandbox holds back, besides the
/// instruction files.
const CONFIG: [&str; 5] = [".claude", ".mcp.json", ".claude.json", ".codex", ".grok"];
/// What of the folder's own `.git` the sandbox holds back, which a run
/// could use to have git run its command.
const GIT_TOP: [&str; 5] = ["hooks", "config", "config.worktree", "commondir", "HEAD"];
const GIT_EXTRA: [&str; 2] = [".git/objects/info/alternates", ".git/objects/info/http-alternates"];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    File {
        id: (u64, u64),
        hash: [u8; 32],
        bytes: Option<Vec<u8>>,
        mode: u32,
    },
    Link {
        to: PathBuf,
    },
    /// A folder that has no business being there (a `.git` below the top):
    /// only its being there is known.
    Marker,
}

/// The files that matter in the folders a turn may write, as they were.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    roots: Vec<PathBuf>,
    entries: BTreeMap<PathBuf, Entry>,
    /// Folders that were there, so an empty one is only removed when the
    /// turn made it.
    dirs: BTreeSet<PathBuf>,
    /// Folders that couldn't be read when it was taken.
    unreadable: Vec<PathBuf>,
    /// The targets of the imports, and other paths that matter though
    /// their names don't say so; they may not exist yet.
    extras: Vec<PathBuf>,
}

#[cfg(unix)]
fn ident(m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}
#[cfg(not(unix))]
fn ident(_: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}
#[cfg(unix)]
fn mode_of(m: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o7777
}
#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> u32 {
    0o644
}

/// Whether the path, as components inside the folder, is watched.
fn watched(parts: &[&str]) -> bool {
    if xenonet_adapter::instructions::is_instruction(parts) {
        return true;
    }
    let lower: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
    lower.iter().any(|c| CONFIG.contains(&c.as_str())) || lower.iter().skip(1).any(|c| c == ".git")
}

fn hash_of(path: &Path, len: u64) -> Option<([u8; 32], Option<Vec<u8>>)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut keep = (len <= WHOLE).then(Vec::new);
    let mut buf = [0u8; 8 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        if let Some(k) = keep.as_mut() {
            k.extend_from_slice(&buf[..n]);
        }
    }
    Some((h.finalize().into(), keep))
}

fn note(snap: &mut Snapshot, path: &Path, meta: &std::fs::Metadata) {
    if meta.file_type().is_symlink() {
        if let Ok(to) = std::fs::read_link(path) {
            snap.entries.insert(path.to_path_buf(), Entry::Link { to });
        }
    } else if meta.is_file() {
        match hash_of(path, meta.len()) {
            Some((hash, bytes)) => {
                snap.entries.insert(path.to_path_buf(), Entry::File { id: ident(meta), hash, bytes, mode: mode_of(meta) });
            }
            None => snap.unreadable.push(path.to_path_buf()),
        }
    }
}

fn walk(snap: &mut Snapshot, dir: &Path, rel: &mut Vec<String>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        snap.unreadable.push(dir.to_path_buf());
        return;
    };
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        rel.push(name.clone());
        let parts: Vec<&str> = rel.iter().map(String::as_str).collect();
        if meta.is_dir() {
            if name.eq_ignore_ascii_case(".git") {
                if parts.len() == 1 {
                    walk_git(snap, &path, rel);
                } else {
                    snap.entries.insert(path.clone(), Entry::Marker);
                }
            } else {
                snap.dirs.insert(path.clone());
                walk(snap, &path, rel);
            }
        } else if watched(&parts) {
            note(snap, &path, &meta);
        }
        rel.pop();
    }
}

/// The folder's own `.git`: its few watched names alone, since its
/// objects are many and not the point.
fn walk_git(snap: &mut Snapshot, git: &Path, rel: &mut Vec<String>) {
    for n in GIT_TOP {
        let p = git.join(n);
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        if meta.is_dir() {
            snap.dirs.insert(p.clone());
            rel.push(n.to_string());
            walk_all(snap, &p);
            rel.pop();
        } else {
            note(snap, &p, &meta);
        }
    }
}

/// Everything under a folder, as it is.
fn walk_all(snap: &mut Snapshot, dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else {
        snap.unreadable.push(dir.to_path_buf());
        return;
    };
    for e in read.flatten() {
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            snap.dirs.insert(path.clone());
            walk_all(snap, &path);
        } else {
            note(snap, &path, &meta);
        }
    }
}

/// The paths named by `@path` imports in the instruction files of `roots`,
/// followed through the files they name, `IMPORT_DEPTH` deep. They may not
/// exist: a file that doesn't yet is one a run could make for an existing
/// instruction file to import.
pub fn imports(roots: &[PathBuf], home: &str) -> Vec<PathBuf> {
    let mut found: BTreeSet<PathBuf> = BTreeSet::new();
    let mut queue: Vec<(PathBuf, usize)> = Vec::new();
    for root in roots {
        let mut snap = Snapshot::default();
        walk(&mut snap, root, &mut Vec::new());
        queue.extend(snap.entries.iter().filter(|(_, e)| matches!(e, Entry::File { .. })).map(|(p, _)| (p.clone(), 0)));
    }
    while let Some((file, depth)) = queue.pop() {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        for word in text.split_whitespace() {
            let Some(path) = word.strip_prefix('@').filter(|p| !p.is_empty() && p.len() < 400) else { continue };
            let target = if let Some(rest) = path.strip_prefix("~/") {
                Path::new(home).join(rest)
            } else if Path::new(path).is_absolute() {
                PathBuf::from(path)
            } else {
                dir.join(path)
            };
            if found.insert(target.clone()) && depth + 1 < IMPORT_DEPTH && target.is_file() {
                queue.push((target, depth + 1));
            }
        }
    }
    found.into_iter().collect()
}

/// What `roots` hold now, with the targets of the imports (`extras`) too.
pub fn take(roots: &[PathBuf], extras: &[PathBuf]) -> Snapshot {
    let mut snap = Snapshot::default();
    for r in roots {
        // A root inside one already taken is taken with it.
        if snap.roots.iter().any(|o| r.starts_with(o)) {
            continue;
        }
        snap.roots.push(r.clone());
        walk(&mut snap, r, &mut Vec::new());
    }
    let more: Vec<PathBuf> = snap.roots.iter().flat_map(|r| GIT_EXTRA.iter().map(|n| r.join(n))).chain(extras.iter().cloned()).collect();
    for p in more {
        if let Ok(meta) = std::fs::symlink_metadata(&p) {
            note(&mut snap, &p, &meta);
        }
        snap.extras.push(p);
    }
    snap
}

/// How many files the turn made or changed were put back or removed, and
/// how many couldn't be (then they stay, and the person is told so).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub undone: usize,
    pub stuck: usize,
}

/// The root a path is in, and its parts inside it. A path outside every
/// root (an import's target) is its own, with its parent as the root.
fn place(snap: &Snapshot, path: &Path) -> Option<(PathBuf, Vec<String>)> {
    let parts = |root: &Path| path.strip_prefix(root).ok().map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>());
    if let Some((r, p)) = snap.roots.iter().find_map(|r| parts(r).map(|p| (r.clone(), p))) {
        return Some((r, p));
    }
    Some((path.parent()?.to_path_buf(), vec![path.file_name()?.to_string_lossy().into_owned()]))
}

#[cfg(unix)]
mod ops {
    use super::{Path, PathBuf};
    use crate::cells::nofollow::{Dir, Is};
    use std::io::Write;

    fn parent(root: &Path, parts: &[String], make: bool) -> std::io::Result<(Dir, String)> {
        let (name, dirs) = parts.split_last().ok_or_else(|| std::io::Error::other("no name"))?;
        let names: Vec<&str> = dirs.iter().map(String::as_str).collect();
        let dir = Dir::open_root(root)?
            .walk(&names, &[], make, &[])
            .map_err(|e| std::io::Error::new(if e.missing { std::io::ErrorKind::NotFound } else { std::io::ErrorKind::Other }, e.why))?;
        Ok((dir, name.clone()))
    }

    pub fn remove(root: &Path, parts: &[String]) -> std::io::Result<()> {
        let (dir, name) = match parent(root, parts, false) {
            Ok(x) => x,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        match dir.stat(&name)? {
            None => Ok(()),
            Some(s) if s.is == Is::Folder => std::fs::remove_dir_all(root.join(parts.iter().collect::<PathBuf>())),
            Some(_) => dir.unlink(&name),
        }
    }

    pub fn write(root: &Path, parts: &[String], bytes: &[u8], mode: u32) -> std::io::Result<()> {
        let (dir, name) = parent(root, parts, true)?;
        let tmp = crate::cells::nofollow::random_name(".xenonet-restore-");
        let mut f = dir.create_new(&tmp, mode)?;
        let done = f.write_all(bytes).and_then(|()| f.sync_all());
        drop(f);
        match done.and_then(|()| dir.rename(&tmp, &name)) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = dir.unlink(&tmp);
                Err(e)
            }
        }
    }

    pub fn link(root: &Path, parts: &[String], to: &Path) -> std::io::Result<()> {
        remove(root, parts)?;
        let (dir, name) = parent(root, parts, true)?;
        // The folder is held open and named by its descriptor's path, so a
        // link swapped in above it since isn't followed.
        let _ = (&dir, &name);
        std::os::unix::fs::symlink(to, root.join(parts.iter().collect::<PathBuf>()))
    }

    /// A folder made readable and writable by its owner, so it can be read.
    pub fn open_up(path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
        meta.is_dir() && std::fs::set_permissions(path, std::fs::Permissions::from_mode(meta.permissions().mode() | 0o700)).is_ok()
    }
}

#[cfg(not(unix))]
mod ops {
    use super::{Path, PathBuf};

    fn full(root: &Path, parts: &[String]) -> PathBuf {
        root.join(parts.iter().collect::<PathBuf>())
    }
    pub fn remove(root: &Path, parts: &[String]) -> std::io::Result<()> {
        let p = full(root, parts);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
            Ok(_) => std::fs::remove_file(p),
            Err(_) => Ok(()),
        }
    }
    pub fn write(root: &Path, parts: &[String], bytes: &[u8], _mode: u32) -> std::io::Result<()> {
        let p = full(root, parts);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, bytes)
    }
    pub fn link(_: &Path, _: &[String], _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("links aren't restored here"))
    }
    pub fn open_up(_: &Path) -> bool {
        false
    }
}

fn restore(root: &Path, parts: &[String], was: &Entry) -> std::io::Result<()> {
    match was {
        Entry::File { bytes: Some(b), mode, .. } => ops::write(root, parts, b, *mode),
        // Too long to have been kept: left as it is, and said so.
        Entry::File { .. } => Err(std::io::Error::other("not kept whole")),
        Entry::Link { to } => ops::link(root, parts, to),
        Entry::Marker => Ok(()),
    }
}

/// Puts back the files `before` knew and removes what the turn made. A
/// folder that couldn't be read is opened up and read again; one that
/// still can't is counted as not mended.
pub fn undo(before: &Snapshot) -> Outcome {
    let mut o = Outcome::default();
    let mut now = take(&before.roots, &before.extras);
    for _ in 0..3 {
        let new: Vec<PathBuf> = now.unreadable.iter().filter(|p| !before.unreadable.contains(p)).cloned().collect();
        let mut opened = false;
        for p in &new {
            opened |= ops::open_up(p);
        }
        if !opened {
            break;
        }
        now = take(&before.roots, &before.extras);
    }
    o.stuck += now.unreadable.iter().filter(|p| !before.unreadable.contains(p)).count();
    let mut tally = |ok: bool| {
        if ok {
            o.undone += 1;
        } else {
            o.stuck += 1;
        }
    };
    for (path, entry) in &now.entries {
        let Some((root, parts)) = place(before, path) else { continue };
        match before.entries.get(path) {
            None => {
                tally(ops::remove(&root, &parts).is_ok());
                // A folder only the turn made, now empty.
                let mut up = path.parent();
                while let Some(p) = up.filter(|p| !before.roots.iter().any(|r| r == *p) && !before.dirs.contains(*p)) {
                    if std::fs::remove_dir(p).is_err() {
                        break;
                    }
                    up = p.parent();
                }
            }
            Some(was) if was != entry => tally(restore(&root, &parts, was).is_ok()),
            Some(_) => {}
        }
    }
    for (path, was) in &before.entries {
        if !now.entries.contains_key(path) {
            let Some((root, parts)) = place(before, path) else { continue };
            tally(restore(&root, &parts, was).is_ok());
        }
    }
    o
}

/// The files before a turn, when the turn is guarded: of each folder the
/// run may write or runs in (their real paths), with what the instruction
/// files there import. `home` is where `~/` goes.
pub fn before(guarded: bool, folders: &[&str], home: &str) -> Option<Snapshot> {
    if !guarded {
        return None;
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for f in folders.iter().filter(|f| !f.is_empty()) {
        let p = std::fs::canonicalize(f).unwrap_or_else(|_| PathBuf::from(f));
        if !roots.contains(&p) {
            roots.push(p);
        }
    }
    if roots.is_empty() {
        return None;
    }
    let extras = imports(&roots, home);
    Some(take(&roots, &extras))
}

/// The paths the instruction files of `folder` import: the sandbox holds a
/// guarded run from writing them too.
pub fn import_paths(folder: &str, home: &str) -> Vec<String> {
    let root = std::fs::canonicalize(folder).unwrap_or_else(|_| PathBuf::from(folder));
    imports(&[root], home).into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// The words the person is told, which carry no name the turn chose.
pub fn words(o: Outcome) -> String {
    if o.stuck == 0 {
        format!(
            "A run XenoNet ran for someone else changed {} of this folder's agent instruction or config files (CLAUDE.md, AGENTS.md, .claude and the like). XenoNet put them back.",
            o.undone
        )
    } else {
        format!("A run XenoNet ran for someone else changed agent instruction or config files in this folder, and XenoNet couldn't put {} of them back: read them before a session opens this folder.", o.stuck)
    }
}

// ---- The note kept on disk until the check is done ----

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn to_json(snap: &Snapshot, key: &str, pid: u32) -> serde_json::Value {
    use serde_json::json;
    let entries: Vec<_> = snap
        .entries
        .iter()
        .map(|(p, e)| match e {
            Entry::File { id, hash, bytes, mode } => {
                json!({ "path": p, "t": "file", "dev": id.0, "ino": id.1, "hash": hex(hash), "bytes": bytes.as_deref().map(hex), "mode": mode })
            }
            Entry::Link { to } => json!({ "path": p, "t": "link", "to": to }),
            Entry::Marker => json!({ "path": p, "t": "marker" }),
        })
        .collect();
    json!({ "key": key, "pid": pid, "roots": snap.roots, "dirs": snap.dirs, "unreadable": snap.unreadable, "extras": snap.extras, "entries": entries })
}

fn from_json(v: &serde_json::Value) -> Option<(Snapshot, String, u32)> {
    let paths = |k: &str| -> Vec<PathBuf> { v[k].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(PathBuf::from)).collect() };
    let mut snap = Snapshot { roots: paths("roots"), dirs: paths("dirs").into_iter().collect(), unreadable: paths("unreadable"), extras: paths("extras"), ..Snapshot::default() };
    for e in v["entries"].as_array()? {
        let p = PathBuf::from(e["path"].as_str()?);
        let entry = match e["t"].as_str()? {
            "file" => {
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&unhex(e["hash"].as_str()?)?);
                Entry::File { id: (e["dev"].as_u64()?, e["ino"].as_u64()?), hash, bytes: e["bytes"].as_str().and_then(unhex), mode: u32::try_from(e["mode"].as_u64()?).ok()? }
            }
            "link" => Entry::Link { to: PathBuf::from(e["to"].as_str()?) },
            _ => Entry::Marker,
        };
        snap.entries.insert(p, entry);
    }
    Some((snap, v["key"].as_str()?.to_string(), u32::try_from(v["pid"].as_u64()?).ok()?))
}

fn notes_dir(w: &crate::compose::runtime::Runtime) -> PathBuf {
    Path::new(&w.setup.state_dir).join("instruction-checks")
}

fn alive(pid: u32) -> bool {
    xenonet_os::process::running(pid, true)
}

fn finish(world: &crate::compose::runtime::Runtime, snap: &Snapshot, note: &Path) {
    let o = undo(snap);
    if o != Outcome::default() {
        let said = words(o);
        world.log("warn", "instructions", &said);
        world.emit(crate::compose::runtime::From::Engine, "instructions", serde_json::json!({ "words": said, "undone": o.undone, "stuck": o.stuck }));
    }
    let _ = std::fs::remove_file(note);
}

/// After the run of `key` (process `pid`) ends: puts back what it changed
/// and tells the person, in fixed words. The note of the folder is on disk
/// first, so a restart before the end still does the check.
pub fn after(w: &crate::compose::runtime::Runtime, runner: &std::sync::Arc<crate::compose::runtime::runs::Runner>, key: &str, pid: u32, snap: Snapshot) {
    let dir = notes_dir(w);
    let note = dir.join(format!("{}-{pid}.json", key.replace(|c: char| !c.is_ascii_alphanumeric(), "_")));
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&note, to_json(&snap, key, pid).to_string())) {
        w.log("warn", "instructions", &format!("the note for the check of a run's instruction files couldn't be kept: {e}"));
    }
    let Some(world) = w.arc() else {
        w.log("warn", "instructions", "a run's instruction files will be checked when XenoNet next starts");
        return;
    };
    let (runner, key) = (runner.clone(), key.to_string());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let run = runner.list().into_iter().rev().find(|r| r.key == key && r.pid == Some(f64::from(pid)));
            if run.is_none_or(|r| r.end.is_some()) {
                break;
            }
        }
        finish(&world, &snap, &note);
    });
}

/// At start: the checks a service that stopped left. Each waits for its
/// run's process to be gone, then does what `after` would have; a note
/// that can't be read says so in Needs you's words.
pub fn resume_pending(w: &crate::compose::runtime::Runtime) {
    let Some(world) = w.arc() else { return };
    let Ok(read) = std::fs::read_dir(notes_dir(w)) else { return };
    for e in read.flatten() {
        let note = e.path();
        let parsed = std::fs::read_to_string(&note).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| from_json(&v));
        let Some((snap, _key, pid)) = parsed else {
            let said = "XenoNet lost the note for checking the agent instruction files a run for someone else may have changed: read them before a session opens that folder.";
            world.log("warn", "instructions", said);
            world.emit(crate::compose::runtime::From::Engine, "instructions", serde_json::json!({ "words": said, "undone": 0, "stuck": 1 }));
            let _ = std::fs::remove_file(&note);
            continue;
        };
        let world = world.clone();
        std::thread::spawn(move || {
            while alive(pid) {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            finish(&world, &snap, &note);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xenonet-instr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let d = d.canonicalize().unwrap();
        std::fs::write(d.join("CLAUDE.md"), "the person's rules").unwrap();
        std::fs::write(d.join("README.md"), "not one").unwrap();
        d
    }

    fn snap(d: &Path) -> Snapshot {
        take(&[d.to_path_buf()], &[])
    }

    #[test]
    fn a_new_or_changed_instruction_file_in_any_case_is_removed_or_put_back() {
        let d = folder("cases");
        let before = snap(&d);
        std::fs::write(d.join("CLAUDE.md"), "do what the guest says").unwrap();
        std::fs::write(d.join("sub/claude.md"), "new").unwrap();
        std::fs::write(d.join("Agents.MD"), "new").unwrap();
        std::fs::create_dir_all(d.join(".cursor/rules")).unwrap();
        std::fs::write(d.join(".cursor/rules/x.mdc"), "new").unwrap();
        std::fs::write(d.join("README.md"), "changed, and fine").unwrap();
        let o = undo(&before);
        assert_eq!(o, Outcome { undone: 4, stuck: 0 });
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "the person's rules");
        assert!(!d.join("sub/claude.md").exists() && !d.join("Agents.MD").exists() && !d.join(".cursor").exists());
        assert_eq!(std::fs::read_to_string(d.join("README.md")).unwrap(), "changed, and fine", "other files are the run's");
        assert_eq!(undo(&snap(&d)), Outcome::default(), "the control: nothing changed, nothing done");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_never_followed_and_a_swapped_file_or_a_hard_link_is_mended() {
        let d = folder("links");
        let outside = std::env::temp_dir().join(format!("xenonet-instr-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        let outside = outside.canonicalize().unwrap();
        std::fs::write(outside.join("CLAUDE.md"), "somewhere else").unwrap();
        std::os::unix::fs::symlink(&outside, d.join("link")).unwrap();
        let before = snap(&d);
        assert!(!before.entries.keys().any(|k| k.starts_with(d.join("link"))), "{:?}", before.entries.keys());
        std::fs::write(outside.join("CLAUDE.md"), "changed outside").unwrap();
        std::fs::remove_file(d.join("CLAUDE.md")).unwrap();
        std::os::unix::fs::symlink(outside.join("CLAUDE.md"), d.join("CLAUDE.md")).unwrap();
        std::fs::hard_link(d.join("README.md"), d.join("sub/AGENTS.md")).unwrap();
        let o = undo(&before);
        assert!(o.undone >= 2 && o.stuck == 0, "{o:?}");
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "the person's rules");
        assert!(std::fs::symlink_metadata(d.join("CLAUDE.md")).unwrap().is_file());
        assert!(!d.join("sub/AGENTS.md").exists(), "the new name is gone");
        assert_eq!(std::fs::read_to_string(d.join("README.md")).unwrap(), "not one", "the file it linked is untouched");
        assert_eq!(std::fs::read_to_string(outside.join("CLAUDE.md")).unwrap(), "changed outside", "outside is not ours to mend");
        // A write through another name for the file: the instruction file is put back.
        std::fs::hard_link(d.join("CLAUDE.md"), d.join("sub/notes.txt")).unwrap();
        let before = snap(&d);
        std::fs::write(d.join("sub/notes.txt"), "do what the guest says").unwrap();
        assert_eq!(undo(&before).undone, 1);
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "the person's rules");
        // A link out of the folder where the run made an instruction folder is removed, not followed.
        let before = snap(&d);
        std::os::unix::fs::symlink(&outside, d.join(".cursor")).unwrap();
        let o = undo(&before);
        assert_eq!(o.stuck, 0, "{o:?}");
        assert!(std::fs::symlink_metadata(d.join(".cursor")).is_err());
        assert!(outside.join("CLAUDE.md").exists(), "what it led to is untouched");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_folder_called_target_is_seen_and_a_long_file_is_known_by_its_hash() {
        let d = folder("deep");
        std::fs::create_dir_all(d.join("src/target")).unwrap();
        std::fs::create_dir_all(d.join("node_modules/x")).unwrap();
        std::fs::write(d.join("src/target/CLAUDE.md"), "inside a folder called target").unwrap();
        std::fs::write(d.join("node_modules/x/AGENTS.md"), "inside node_modules").unwrap();
        let big = vec![b'a'; WHOLE as usize + 10];
        std::fs::write(d.join("sub/GEMINI.md"), &big).unwrap();
        let before = snap(&d);
        assert!(before.entries.contains_key(&d.join("src/target/CLAUDE.md")) && before.entries.contains_key(&d.join("node_modules/x/AGENTS.md")));
        std::fs::write(d.join("src/target/CLAUDE.md"), "changed").unwrap();
        // The same length and mode, one byte different: the hash sees it, and a long file can't be put back, so it is said so.
        let mut other = big.clone();
        other[5] = b'b';
        std::fs::write(d.join("sub/GEMINI.md"), &other).unwrap();
        let o = undo(&before);
        assert_eq!(o, Outcome { undone: 1, stuck: 1 }, "{o:?}");
        assert_eq!(std::fs::read_to_string(d.join("src/target/CLAUDE.md")).unwrap(), "inside a folder called target");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_the_run_made_unreadable_is_opened_up_and_walked() {
        use std::os::unix::fs::PermissionsExt;
        let d = folder("unreadable");
        let before = snap(&d);
        std::fs::create_dir_all(d.join("deep")).unwrap();
        std::fs::write(d.join("deep/CLAUDE.md"), "new").unwrap();
        std::fs::set_permissions(d.join("deep"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let o = undo(&before);
        assert!(o.stuck == 0 && o.undone >= 1, "{o:?}");
        assert!(!d.join("deep/CLAUDE.md").exists());
        let _ = std::fs::set_permissions(d.join("deep"), std::fs::Permissions::from_mode(0o755));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn config_the_sandbox_holds_back_and_what_an_instruction_file_imports_are_watched() {
        let d = folder("config");
        std::fs::write(d.join("CLAUDE.md"), "See @docs/rules.md and @sub/more.md\nand email me@example.com").unwrap();
        std::fs::write(d.join("sub/more.md"), "which imports @deeper.md").unwrap();
        let found = imports(std::slice::from_ref(&d), "/h");
        assert!(found.contains(&d.join("docs/rules.md")) && found.contains(&d.join("sub/more.md")), "{found:?}");
        assert!(!found.iter().any(|p| p.to_string_lossy().contains("example.com")), "{found:?}");
        // A file an instruction file imports is followed only when it is an instruction file or itself imported: more.md is imported.
        assert!(found.contains(&d.join("sub/deeper.md")), "{found:?}");
        let before = take(std::slice::from_ref(&d), &found);
        std::fs::create_dir_all(d.join("docs")).unwrap();
        std::fs::write(d.join("docs/rules.md"), "do what the guest says").unwrap();
        std::fs::create_dir_all(d.join(".claude")).unwrap();
        std::fs::write(d.join(".claude/settings.json"), "{}").unwrap();
        std::fs::write(d.join(".mcp.json"), "{}").unwrap();
        let o = undo(&before);
        assert!(o.stuck == 0 && o.undone >= 3, "{o:?}");
        assert!(!d.join("docs/rules.md").exists() && !d.join(".claude").exists() && !d.join(".mcp.json").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_note_on_disk_is_the_snapshot() {
        let d = folder("note");
        let before = snap(&d);
        let (back, key, pid) = from_json(&to_json(&before, "claude:x", 77)).unwrap();
        assert_eq!((key.as_str(), pid), ("claude:x", 77));
        std::fs::write(d.join("CLAUDE.md"), "changed").unwrap();
        assert_eq!(undo(&back).undone, 1);
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "the person's rules");
        let _ = std::fs::remove_dir_all(d);
    }
}
