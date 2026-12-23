//! Finding a program and how to start it.

use crate::{slashes, Place};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The folders programs like these are installed in, which a service's PATH often leaves out, with
/// the program's `own` ones after the first.
fn usual_dirs(home: &Path, own: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        let under = |var: &str, rest: &str| std::env::var_os(var).map(|d| PathBuf::from(d).join(rest));
        dirs.extend(under("APPDATA", "npm"));
        dirs.extend(own);
        dirs.extend(under("LOCALAPPDATA", "Microsoft\\WinGet\\Links"));
        dirs.extend(under("ProgramFiles", "nodejs"));
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".bun").join("bin"));
        return dirs;
    }
    dirs.push(home.join(".local/bin"));
    dirs.extend(own);
    dirs.extend(
        [".npm-global/bin", ".bun/bin", ".volta/bin", ".local/share/mise/shims", ".asdf/shims", ".local/share/pnpm", "Library/pnpm", ".cargo/bin", ".nix-profile/bin"]
            .iter()
            .map(|d| home.join(d)),
    );
    // A Node version manager keeps npm's programs per version: the newest first.
    for versions in [".nvm/versions/node", ".local/share/fnm/node-versions", ".fnm/node-versions"] {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> =
            std::fs::read_dir(home.join(versions)).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
        for (_, d) in found {
            dirs.push(d.join("bin"));
            dirs.push(d.join("installation").join("bin"));
        }
    }
    if let Some(user) = home.file_name() {
        dirs.push(Path::new("/etc/profiles/per-user").join(user).join("bin"));
    }
    dirs.extend(["/opt/homebrew/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/local/bin", "/usr/bin", "/run/current-system/sw/bin", "/snap/bin"].map(PathBuf::from));
    dirs
}

/// A program by its command's name: on `path` (a PATH variable's value), else in the usual places
/// and its `own`.
pub fn find_program(name: &str, home: &Path, path: Option<OsString>, own: Vec<PathBuf>) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    let on_path: Vec<PathBuf> = path.map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    on_path.into_iter().chain(usual_dirs(home, own)).filter(|d| d.is_absolute()).flat_map(|d| exts.iter().map(move |e| d.join(format!("{name}{e}")))).find(|p| runnable(p))
}

fn runnable(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    m.is_file()
}

/// `node`, for a program that is a JavaScript entry point (npm's on Linux and macOS): the caller's,
/// a node next to the program's link (npm puts both in one bin folder), PATH, then the usual places.
fn find_node(link: &Path, place: &Place) -> PathBuf {
    let exe = if cfg!(windows) { "node.exe" } else { "node" };
    let beside = || link.parent().map(|d| d.join(exe)).filter(|p| p.is_file());
    place.node.clone().or_else(beside).or_else(|| find_program("node", &place.home, std::env::var_os("PATH"), vec![])).unwrap_or_else(|| PathBuf::from(exe))
}

/// Whether a script's first line hands it to node.
fn node_shebang(line: &str) -> bool {
    line.starts_with("#!") && line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == "node")
}

/// How to start a program: (program, leading args). A JavaScript entry point runs with node.
pub fn start_with(link: &Path, place: &Place) -> (PathBuf, Vec<String>) {
    let target = std::fs::canonicalize(link).unwrap_or_else(|_| link.to_path_buf());
    let t = target.to_string_lossy();
    let shown = slashes(t.strip_prefix(r"\\?\").unwrap_or(&t));
    let js = target.extension().is_some_and(|e| ["js", "cjs", "mjs"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    if js {
        return (find_node(link, place), vec![shown]);
    }
    if !cfg!(windows) {
        let mut head = [0u8; 128];
        let n = std::fs::File::open(&target).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
        if node_shebang(String::from_utf8_lossy(&head[..n]).lines().next().unwrap_or_default()) {
            return (find_node(link, place), vec![shown]);
        }
    }
    (link.to_path_buf(), vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_for_node_is_told_by_its_first_line() {
        assert!(node_shebang("#!/usr/bin/env node") && node_shebang("#!/usr/bin/env -S node --no-warnings"));
        assert!(!node_shebang("#!/bin/sh") && !node_shebang("#!/opt/nodes/run") && !node_shebang("node"));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_where_it_moved_to() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("xenonet-harness-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let bin = home.join(".nvm/versions/node/v24.1.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A name no computer has, so the machine's own PATH and /usr/bin can't answer.
        let name = "xenonet-test-agent";
        std::fs::write(bin.join(name), "#!/bin/sh\n").unwrap();
        assert_eq!(find_program(name, &home, None, vec![]), None, "not executable");
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_program(name, &home, None, vec![]), Some(bin.join(name)));
        assert_eq!(find_program(name, &home, Some("relative/bin".into()), vec![]), Some(bin.join(name)), "a relative PATH entry is skipped");
        std::fs::remove_file(bin.join(name)).unwrap();
        std::fs::write(home.join(name), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(home.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_program(name, &home, None, vec![home.clone()]), Some(home.join(name)), "a folder of its own");
        let _ = std::fs::remove_dir_all(&home);
    }
}
