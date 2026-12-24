//! Sign-ins kept in git's config, which a run for someone else would be
//! handed: git stops on a config file it can't read, so a sandboxed run may
//! read the folder's `.git/config` and the person's own, and what it reads
//! it can say in its last words. A remote cloned with a token in its address
//! keeps that token there. So a guarded turn isn't made while one is there,
//! rather than hidden from a git that then wouldn't work. Every repository
//! under the folder counts, since a run reads them all. A cell's copy leaves
//! these configs out and needs none of this.

use std::path::{Path, PathBuf};

/// How long a user name in a remote's address may be before it is read as a
/// token: a token given without a password is the user name (`https://<token>@…`),
/// and a person's or `git` is shorter.
const LONGEST_NAME: usize = 24;

/// The most entries looked at and how deep, as the look for hooks has it
/// (`xenonet_engine::delivery::hook_walk`): past either, the run is refused.
const MOST: usize = 50_000;
const DEEP: usize = 16;

/// What in a git config's text is a sign-in, in words that never hold it. A
/// line that is commented out counts: a run reads it like any other.
fn sign_in(text: &str) -> Option<&'static str> {
    for line in text.lines().map(|l| l.trim_start_matches([' ', '\t', '#', ';']).trim_end()) {
        // An address counts anywhere: a remote's, or a section's own name
        // (`[url "https://…"]`).
        let mut rest = line;
        while let Some((_, after)) = rest.split_once("://") {
            let host = after.split(['/', '"', ' ', '\\']).next().unwrap_or_default();
            if let Some((user, _)) = host.rsplit_once('@') {
                let (name, password) = user.split_once(':').unwrap_or((user, ""));
                if !password.is_empty() || name.len() > LONGEST_NAME {
                    return Some("an address with a password or a token in it");
                }
            }
            rest = after;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        // A key can follow its section's name on one line.
        let key = key.rsplit([']', ' ']).next().unwrap_or_default();
        if key == "extraheader" && ["authorization", "token", "cookie", "key", "secret"].iter().any(|w| value.contains(w)) {
            return Some("a header that signs in");
        }
        if matches!(key, "token" | "oauthtoken" | "password" | "smtppass") && !value.is_empty() || says_password(&value) {
            return Some("a password or a token");
        }
    }
    None
}

/// Whether a value (a credential helper's command) writes out a password
/// itself. One it asks for each time (`password=$TOKEN`, `password=%s`)
/// isn't in the file.
fn says_password(value: &str) -> bool {
    value.split("password=").skip(1).any(|after| after.trim_start_matches(['"', '\'', '\\']).starts_with(|c: char| !matches!(c, '$' | '`' | '%' | ' ' | ';')))
}

/// The configs of every repository under `folder`: its own, one cloned into
/// it, their submodules and worktrees. None when there is too much to look
/// through.
fn configs(folder: &Path, home: &str) -> Option<Vec<PathBuf>> {
    // (a folder, how deep, and whether it is git's own.)
    let mut todo = vec![(folder.to_path_buf(), 0usize, false)];
    let (mut out, mut seen) = (Vec::new(), 0usize);
    while let Some((dir, depth, gits)) = todo.pop() {
        if depth > DEEP {
            return None;
        }
        // A repository keeps other configs only under these two folders. A
        // submodule can be named anything, `hooks` or `objects` too, so what
        // is no repository itself is looked through whole.
        // One outside a `.git` is known by its objects too: a project can
        // have a file named HEAD.
        let repository = dir.ends_with(".git") || dir.join("HEAD").is_file() && (gits || dir.join("objects").is_dir());
        let gits = gits || repository;
        // What can't be read here can't be read by the run either.
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MOST {
                return None;
            }
            let (path, name, is_dir) = (e.path(), e.file_name().to_string_lossy().to_lowercase(), e.file_type().is_ok_and(|t| t.is_dir()));
            if gits {
                if is_dir && (!repository || matches!(name.as_str(), "modules" | "worktrees")) {
                    todo.push((path, depth + 1, true));
                } else if !is_dir && matches!(name.as_str(), "config" | "config.worktree") {
                    out.push(path);
                }
            } else if name == ".git" && !path.is_dir() {
                out.extend(elsewhere(&path, folder, home));
            } else if is_dir && name != "node_modules" || name == ".git" {
                // Links aren't followed, but for a repository's own: the
                // look for hooks refuses one that leads out of the folder.
                todo.push((path, depth + 1, false));
            }
        }
    }
    Some(out)
}

/// The configs of the repository a `.git` file names (a linked worktree's),
/// when a run can read them: under the home folder it can't.
fn elsewhere(file: &Path, folder: &Path, home: &str) -> Vec<PathBuf> {
    let Some(text) = std::fs::read_to_string(file).ok() else { return Vec::new() };
    let Some(named) = text.trim().strip_prefix("gitdir:") else { return Vec::new() };
    let own = file.with_file_name("").join(named.trim());
    let common = std::fs::read_to_string(own.join("commondir")).map_or_else(|_| own.clone(), |c| own.join(c.trim()));
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| PathBuf::from(home));
    [common.join("config"), own.join("config.worktree")].iter().filter_map(|f| std::fs::canonicalize(f).ok()).filter(|f| !f.starts_with(&home) || f.starts_with(folder)).collect()
}

/// Why a run for someone else isn't made in `folder`: the first git config
/// it could read that holds a sign-in. `yours` are the person's own config
/// files, which the run is let read; paths under `home` are said from `~`.
pub fn refusal(folder: &Path, yours: &[String], home: &str) -> Option<String> {
    let Some(mut files) = configs(folder, home) else {
        return Some(format!(
            "this folder has too much to check for sign-ins in its git configs (more than {MOST} entries, or folders more than {DEEP} deep), and a run for someone else could read one and pass it on, so none is made there: use a smaller folder"
        ));
    };
    files.extend(yours.iter().map(PathBuf::from));
    files.into_iter().find_map(|f| {
        // Bytes that aren't text are read as what of them is.
        let what = sign_in(&String::from_utf8_lossy(&std::fs::read(&f).ok()?))?;
        Some(format!(
            "{} holds {what}, which a run for someone else could read and pass on, so none is made there: take it out (`git remote set-url` with a plain address, and a credential helper to keep the sign-in), then ask again",
            xenonet_os::paths::tilde(&f.to_string_lossy(), home)
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path as every platform would write it with `/`.
    fn slashed(text: &str) -> String {
        text.replace('\\', "/")
    }

    #[test]
    fn a_sign_in_in_a_git_config_is_seen_and_a_plain_config_is_not() {
        for text in [
            "[remote \"origin\"]\n\turl = https://nova:made-up@git.example/atlas.git",
            "[remote \"origin\"]\n\turl = https://x-access-token:made-up@git.example/atlas.git",
            "[remote \"origin\"]\n\turl = https://made-up-token-of-more-than-24-letters@git.example/atlas.git",
            "[url \"https://nova:made-up@git.example/\"]\n\tinsteadOf = https://git.example/",
            "[http \"https://git.example/\"]\n\textraheader = AUTHORIZATION: basic made-up",
            "[github]\n\ttoken = made-up",
            "[github] token = made-up",
            "[credential]\n\thelper = !f() { echo password=made-up; }; f",
            // A run reads a line that is commented out as well as any other.
            "# url = https://nova:made-up@git.example/atlas.git",
            "[http]\n\textraheader = X-Api-Key: made-up",
        ] {
            let why = sign_in(text).unwrap_or_else(|| panic!("seen: {text}"));
            assert!(!why.contains("made-up"), "and never said: {why}");
        }
        for text in [
            "[remote \"origin\"]\n\turl = https://git.example/atlas.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*",
            "[remote \"origin\"]\n\turl = ssh://git@git.example:22/atlas.git",
            "[remote \"origin\"]\n\turl = git@git.example:nova/atlas.git",
            "[remote \"origin\"]\n\turl = https://nova@git.example/atlas.git",
            "[remote \"origin\"]\n\turl = https://git.example/@scope:x/atlas.git",
            "[user]\n\tname = Nova\n\temail = nova@example.test\n[credential]\n\thelper = osxkeychain",
            "[http]\n\textraheader = X-Trace: on",
            // The helper asks for it each time: what is written holds none.
            "[credential]\n\thelper = \"!f() { echo username=nova; echo \\\"password=$GIT_TOKEN\\\"; }; f\"",
            "[credential]\n\thelper = !printf 'password=%s' \"$(pass git)\"; :",
        ] {
            assert_eq!(sign_in(text), None, "{text}");
        }
    }

    #[test]
    fn a_run_for_others_is_refused_for_the_folders_a_submodules_and_the_persons_own_config() {
        let d = std::env::temp_dir().join(format!("xenonet-gitsecrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (sub, mine) = (d.join(".git/modules/lib/modules/deep"), d.join("mine"));
        std::fs::create_dir_all(&sub).unwrap();
        let (plain, bad) = ("[core]\n\tbare = false\n", "[remote \"origin\"]\n\turl = https://nova:made-up@git.example/x.git\n");
        for f in [d.join(".git/config"), sub.join("config"), mine.clone()] {
            std::fs::write(f, plain).unwrap();
        }
        let yours = [mine.to_string_lossy().into_owned()];
        assert_eq!(refusal(&d, &yours, "/home/nova"), None);
        for f in [d.join(".git/config"), sub.join("config"), mine] {
            std::fs::write(&f, bad).unwrap();
            let why = refusal(&d, &yours, "/home/nova").expect("refused");
            assert!(slashed(&why).contains(&slashed(&f.to_string_lossy())) && !why.contains("made-up"), "{why}");
            std::fs::write(&f, plain).unwrap();
        }
        assert_eq!(refusal(&d.join("no-such-folder"), &[], "/home/nova"), None, "a folder with no git has nothing to say");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_sign_in_is_found_in_every_repository_under_the_folder() {
        let base = std::env::temp_dir().join(format!("xenonet-gitsecrets-under-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        let d = base.join("atlas");
        let bad = "[remote \"origin\"]\n\turl = https://nova:made-up@git.example/x.git\n";
        for (name, head) in [
            // A clone kept in the project.
            ("vendor/lib/.git/config", "vendor/lib/.git/HEAD"),
            // Submodules named as a git folder's own folders are, and one deep down.
            (".git/modules/hooks/config", ".git/modules/hooks/HEAD"),
            (".git/modules/logs/config", ".git/modules/logs/HEAD"),
            (".git/modules/third_party/a/b/c/modules/deps/d/e/f/config", ".git/modules/third_party/a/b/c/HEAD"),
            (".git/worktrees/side/config.worktree", ".git/worktrees/side/HEAD"),
            // A repository with no working folder, and the folder itself as one.
            ("mirror.git/config", "mirror.git/HEAD"),
            ("config", "HEAD"),
        ] {
            let _ = std::fs::remove_dir_all(&d);
            let (config, head) = (d.join(name), d.join(head));
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();
            std::fs::create_dir_all(head.with_file_name("objects")).unwrap();
            std::fs::write(&head, "ref: refs/heads/main\n").unwrap();
            std::fs::write(&config, bad).unwrap();
            let why = refusal(&d, &[], "/home/nova").unwrap_or_else(|| panic!("{name} is seen"));
            assert!(slashed(&why).contains(name), "{name}: {why}");
        }
        // A linked worktree's config is its main repository's: a run reads it
        // unless it is in the home folder, which no run reads.
        let _ = std::fs::remove_dir_all(&d);
        let main = base.join("main/.git");
        std::fs::create_dir_all(main.join("worktrees/atlas")).unwrap();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(main.join("worktrees/atlas/commondir"), "../..\n").unwrap();
        std::fs::write(main.join("config"), bad).unwrap();
        std::fs::write(d.join(".git"), format!("gitdir: {}\n", main.join("worktrees/atlas").display())).unwrap();
        // Windows takes no `..` in the long form of a path a test folder has,
        // and has no sandboxed run to read it.
        if cfg!(unix) {
            assert!(refusal(&d, &[], "/home/nova").is_some_and(|why| why.contains("main/.git/config")), "outside the home folder it can be read");
        }
        assert_eq!(refusal(&d, &[], &base.to_string_lossy()), None, "in it, it can't");
        // Files that only look like a repository's are nothing to it.
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("app")).unwrap();
        std::fs::write(d.join("app/config"), bad).unwrap();
        assert_eq!(refusal(&d, &[], "/home/nova"), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_with_too_much_to_look_through_is_refused_and_not_passed() {
        let d = std::env::temp_dir().join(format!("xenonet-gitsecrets-deep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let deep = (0..DEEP + 2).fold(d.join(".git/modules"), |p, n| p.join(format!("m{n}")));
        std::fs::create_dir_all(&deep).unwrap();
        let why = refusal(&d, &[], "/home/nova").expect("refused");
        assert!(why.contains("too much"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
