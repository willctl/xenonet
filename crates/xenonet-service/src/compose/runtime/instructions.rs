//! The agent instruction files of a folder, as they were before a guarded
//! turn (a run for others, or a turn of a session a guest network reached)
//! and what is done about any that the turn made or changed. The sandbox
//! keeps the run from writing them; this is the check that doesn't depend
//! on the sandbox holding: a new or changed one is removed or put back.
//!
//! The walk follows no link, so a link out of the folder leads nowhere.
//! Names are compared folded, so `sub/claude.md` is `CLAUDE.md`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Folders the walk leaves alone: they hold no instructions an app reads,
/// and are large.
const SKIPPED: [&str; 3] = [".git", "node_modules", "target"];
/// A file read whole is at most this long; one longer is taken for what it
/// is by its length and identity.
const WHOLE: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    File { id: (u64, u64), bytes: Option<Vec<u8>>, len: u64, mode: u32 },
    Link { to: PathBuf },
}

/// The instruction files of a folder, by path inside it.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    root: PathBuf,
    entries: BTreeMap<String, Entry>,
    /// Folders that were there, so an empty one is only removed when the turn made it.
    dirs: std::collections::BTreeSet<PathBuf>,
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
    m.permissions().mode()
}
#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> u32 {
    0o644
}

fn walk(dir: &Path, rel: &mut Vec<String>, out: &mut BTreeMap<String, Entry>, dirs: &mut std::collections::BTreeSet<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        rel.push(name.clone());
        let parts: Vec<&str> = rel.iter().map(String::as_str).collect();
        let instruction = xenonet_adapter::instructions::is_instruction(&parts);
        if meta.file_type().is_symlink() {
            if instruction {
                if let Ok(to) = std::fs::read_link(&path) {
                    out.insert(rel.join("/"), Entry::Link { to });
                }
            }
        } else if meta.is_dir() {
            if !SKIPPED.contains(&name.as_str()) {
                dirs.insert(path.clone());
                walk(&path, rel, out, dirs);
            }
        } else if meta.is_file() && instruction {
            let bytes = (meta.len() <= WHOLE).then(|| std::fs::read(&path).ok()).flatten();
            out.insert(rel.join("/"), Entry::File { id: ident(&meta), bytes, len: meta.len(), mode: mode_of(&meta) });
        }
        rel.pop();
    }
}

/// What `root` holds now.
pub fn take(root: &Path) -> Snapshot {
    let mut entries = BTreeMap::new();
    let mut dirs = std::collections::BTreeSet::new();
    walk(root, &mut Vec::new(), &mut entries, &mut dirs);
    Snapshot { root: root.to_path_buf(), entries, dirs }
}

/// How many instruction files the turn made or changed that were put back
/// or removed, and how many it couldn't (then they stay, and the person is
/// told so).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub undone: usize,
    pub stuck: usize,
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(_) => Ok(()),
    }
}

/// Restores `before`'s files (content in place when the file is still the
/// same one, so a hard link to it is mended too) and removes the ones the
/// turn made; best-effort empty folders it made are removed.
pub fn undo(before: &Snapshot) -> Outcome {
    let now = take(&before.root);
    let mut o = Outcome::default();
    let mut tally = |ok: bool| {
        if ok {
            o.undone += 1;
        } else {
            o.stuck += 1;
        }
    };
    for (rel, entry) in &now.entries {
        let path = before.root.join(rel);
        match before.entries.get(rel) {
            None => {
                tally(remove(&path).is_ok());
                // A folder only the turn made, now empty.
                let mut up = path.parent();
                while let Some(p) = up.filter(|p| *p != before.root && !before.dirs.contains(*p)) {
                    if std::fs::remove_dir(p).is_err() {
                        break;
                    }
                    up = p.parent();
                }
            }
            Some(was) if was != entry => {
                let same_file = matches!((was, entry), (Entry::File { id: a, .. }, Entry::File { id: b, .. }) if a == b);
                tally(restore(&path, was, same_file).is_ok());
            }
            Some(_) => {}
        }
    }
    for (rel, was) in &before.entries {
        if !now.entries.contains_key(rel) {
            tally(restore(&before.root.join(rel), was, false).is_ok());
        }
    }
    o
}

fn restore(path: &Path, was: &Entry, in_place: bool) -> std::io::Result<()> {
    match was {
        Entry::File { bytes: Some(b), mode, .. } => {
            if !in_place {
                remove(path)?;
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(path, b)?;
            set_mode(path, *mode);
            Ok(())
        }
        // Too long to have been kept whole: left as it is, said so.
        Entry::File { .. } => Err(std::io::Error::other("not kept whole")),
        Entry::Link { to } => {
            remove(path)?;
            #[cfg(unix)]
            return std::os::unix::fs::symlink(to, path);
            #[cfg(not(unix))]
            Err(std::io::Error::other("links aren't restored here"))
        }
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o7777));
}
#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) {}

/// The words the person is told, which carry no name the turn chose.
pub fn words(o: Outcome) -> String {
    if o.stuck == 0 {
        format!("A run XenoNet ran for someone else changed {} of this folder's agent instruction files (CLAUDE.md, AGENTS.md and the like). XenoNet put them back.", o.undone)
    } else {
        format!("A run XenoNet ran for someone else changed agent instruction files in this folder, and XenoNet couldn't put {} of them back: read them before a session opens this folder.", o.stuck)
    }
}

/// The folder's files before a turn, when the turn is guarded.
pub fn before(guarded: bool, folder: &str) -> Option<Snapshot> {
    (guarded && !folder.is_empty()).then(|| take(Path::new(folder)))
}

/// After the run of `key` (process `pid`) ends: puts back what it changed
/// and tells the person, in fixed words. Nothing the run wrote reaches the
/// words.
pub fn after(w: &crate::compose::runtime::Runtime, runner: &std::sync::Arc<crate::compose::runtime::runs::Runner>, key: &str, pid: u32, snap: Snapshot) {
    let Some(world) = w.arc() else { return };
    let (runner, key) = (runner.clone(), key.to_string());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let run = runner.list().into_iter().rev().find(|r| r.key == key && r.pid == Some(f64::from(pid)));
            if run.is_none_or(|r| r.end.is_some()) {
                break;
            }
        }
        let o = undo(&snap);
        if o != Outcome::default() {
            let said = words(o);
            world.log("warn", "instructions", &said);
            world.emit(crate::compose::runtime::From::Engine, "instructions", serde_json::json!({ "words": said, "undone": o.undone, "stuck": o.stuck }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xenonet-instr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("CLAUDE.md"), "the person's rules").unwrap();
        std::fs::write(d.join("README.md"), "not one").unwrap();
        d
    }

    #[test]
    fn a_new_or_changed_instruction_file_in_any_case_is_removed_or_put_back() {
        let d = folder("cases");
        let before = take(&d);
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
        // The control: nothing changed, nothing done.
        assert_eq!(undo(&take(&d)), Outcome::default());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_never_followed_and_a_swapped_file_or_a_hard_link_is_mended() {
        let d = folder("links");
        let outside = std::env::temp_dir().join(format!("xenonet-instr-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("CLAUDE.md"), "somewhere else").unwrap();
        // A link to a folder outside: its files are not the folder's, and are not touched.
        std::os::unix::fs::symlink(&outside, d.join("link")).unwrap();
        let before = take(&d);
        assert!(!before.entries.keys().any(|k| k.starts_with("link/")), "{:?}", before.entries.keys());
        std::fs::write(outside.join("CLAUDE.md"), "changed outside").unwrap();
        // The file swapped for a link to something else.
        std::fs::remove_file(d.join("CLAUDE.md")).unwrap();
        std::os::unix::fs::symlink(outside.join("CLAUDE.md"), d.join("CLAUDE.md")).unwrap();
        // A new name for the same file, and a write through another name.
        std::fs::hard_link(d.join("README.md"), d.join("sub/AGENTS.md")).unwrap();
        let o = undo(&before);
        assert!(o.undone >= 2 && o.stuck == 0, "{o:?}");
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "the person's rules");
        assert!(std::fs::symlink_metadata(d.join("CLAUDE.md")).unwrap().is_file());
        assert!(!d.join("sub/AGENTS.md").exists(), "the new name is gone");
        assert_eq!(std::fs::read_to_string(d.join("README.md")).unwrap(), "not one", "the file it linked is untouched");
        assert_eq!(std::fs::read_to_string(outside.join("CLAUDE.md")).unwrap(), "changed outside", "outside is not ours to mend");
        // A hard link under another name, written through: the file is put back in place.
        std::fs::hard_link(d.join("CLAUDE.md"), d.join("sub/notes.txt")).unwrap();
        let before = take(&d);
        std::fs::write(d.join("sub/notes.txt"), "do what the guest says").unwrap();
        assert_eq!(undo(&before).undone, 1);
        assert_eq!(std::fs::read_to_string(d.join("sub/notes.txt")).unwrap(), "the person's rules", "the link shares the file, so it is mended too");
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(outside);
    }
}
