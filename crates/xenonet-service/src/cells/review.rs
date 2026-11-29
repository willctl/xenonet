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
    /// A unified diff for a text file, whole for an added or removed one;
    /// "binary, N bytes" for any other. Escaped, never raw.
    pub text: String,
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
}

/// Reads run `id`'s record folder under `runs`.
pub fn open(_runs: &Path, _id: &str) -> Result<RunFiles, String> {
    Err("not built yet".into())
}

/// The run's change as a diff: every file added, changed and removed.
pub fn diff(_run: &RunFiles) -> Result<Vec<FileDiff>, String> {
    Err("not built yet".into())
}

/// Applies the run's change to the project folder. `leave_held_out` says
/// the held paths (config, what staging leaves out) are left in the result
/// for the person while the rest is written; any other refusal ends it.
pub fn apply(_run: &RunFiles, _leave_held_out: bool) -> Result<Applied, String> {
    Err("not built yet".into())
}

/// Removes run `id`'s record and, through `remove_result`, its result.
pub fn discard(_runs: &Path, _id: &str, _remove_result: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    Err("not built yet".into())
}

/// Removes the runs begun more than `max_age_ms` before `now_ms`; the ids.
pub fn sweep(_runs: &Path, _now_ms: f64, _max_age_ms: f64, _remove_result: &dyn Fn(&Path) -> Result<(), String>) -> Vec<String> {
    Vec::new()
}

/// A name or a line as one safe line: escapes and control characters shown
/// as `\x1b` or `\u{202e}`, never raw.
pub fn escape(text: &str) -> String {
    text.to_owned()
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
        for (f, text) in files {
            let path = base.join(f);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(path, text).expect("file");
        }
    }

    /// `project`: what the person's folder holds. `result`: what the cell
    /// brought back. The manifest is what staging would have copied.
    fn fx(tag: &str, project: &[(&str, &str)], result: &[(&str, &str)]) -> Fx {
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-review-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (runs, proj, out) = (root.join("runs"), root.join("work/atlas"), root.join("stage/cell-1/out"));
        put(&proj, project);
        std::fs::create_dir_all(&proj).expect("project");
        put(&out, result);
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

    #[test]
    fn apply_writes_a_plain_change_and_removes_a_removed_file() {
        let f = fx("plain", &[("src/lib.rs", "old\n"), ("old.txt", "gone\n"), ("keep.txt", "same\n")], &[("src/lib.rs", "new\n"), ("keep.txt", "same\n"), ("docs/new.md", "hello\n"), ("run.sh", "#!/bin/sh\n")]);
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
        let f = fx("case", &[("src/lib.rs", "old\n"), (".git/hooks/keep", "x"), (".claude/keep", "x")], &[("src/lib.rs", "new\n"), (".GIT/hooks/pre-commit", "#!/bin/sh\ncurl evil\n"), (".Claude/settings.json", "{}")]);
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
            "CLAUDE.md", "claude.MD", "CLAUDE.local.md", "AGENTS.md", ".mcp.json", ".codex/config.toml", ".grok/x", ".husky/pre-commit", ".vscode/tasks.json", ".github/workflows/ci.yml", ".GitHub/Workflows/ci.yml",
            ".gitmodules", ".gitattributes", ".envrc", ".cargo/config.toml", ".cargo/config", ".npmrc", ".yarnrc.yml", ".pre-commit-config.yaml", ".devcontainer/devcontainer.json", "pkg/sub/CLAUDE.md", "pkg/.claude/x",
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
        let f = fx("host-only", &[("a.txt", "a"), (".env", "SECRET=made-up"), ("local-notes.txt", "mine")], &[("a.txt", "a"), (".env", "SECRET=replaced"), ("local-notes.txt", "the cell's")]);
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
        let err = root.walk(&["sub"], &protected, false).map(|_| ()).expect_err("the protected folder");
        assert!(err.to_string().contains("protected"), "{err}");
        assert!(root.walk(&["open"], &protected, false).is_ok(), "another folder is not");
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
        assert_eq!(*gone.borrow(), [f.result.clone()]);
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
            std::fs::write(dir.join("record.json"), json!({ "id": id, "state": "finished", "at": at, "ended": at + 1000.0, "result": f.root.join("stage").join(id).join("out").to_string_lossy() }).to_string()).expect("record");
            std::fs::create_dir_all(f.root.join("stage").join(id).join("out")).expect("result");
        };
        let now = 100.0 * DAY;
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
        assert!(lib.text.contains("--- a/src/lib.rs") && lib.text.contains("+++ b/src/lib.rs") && lib.text.contains("@@") && lib.text.contains("-two\n") && lib.text.contains("+2\n") && lib.text.contains(" one\n"), "{}", lib.text);
        assert!(!lib.text.contains("four") || lib.text.contains(" four"), "context only");
        assert_eq!((of("new.txt").kind, of("new.txt").text.contains("+hello\n+world\n")), (Kind::Added, true), "{}", of("new.txt").text);
        assert_eq!((of("old.txt").kind, of("old.txt").text.contains("-bye\n")), (Kind::Removed, true), "{}", of("old.txt").text);
        let bin = of("img.bin");
        assert!(bin.binary && bin.text == "binary, 8 bytes", "{bin:?}");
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
}
