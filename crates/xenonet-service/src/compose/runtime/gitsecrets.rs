//! Sign-ins kept in git's config, which a run for someone else would be
//! handed: git stops on a config file it can't read, so a sandboxed run may
//! read the folder's `.git/config` and the person's own, and what it reads
//! it can say in its last words. A remote cloned with a token in its address
//! keeps that token there. So a guarded turn isn't made while one is there,
//! rather than hidden from a git that then wouldn't work. A cell's copy
//! leaves `.git/config` out and needs none of this.

use std::path::{Path, PathBuf};

/// How long a user name in a remote's address may be before it is read as a
/// token: a token given without a password is the user name (`https://<token>@…`),
/// and a person's or `git` is shorter.
const LONGEST_NAME: usize = 24;

/// The most config files of submodules looked at, and how deep.
const MOST: usize = 2000;
const DEEP: usize = 8;

/// What in a git config's text is a sign-in, in words that never hold it.
fn sign_in(text: &str) -> Option<&'static str> {
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with(['#', ';'])) {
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
        if key == "extraheader" && ["authorization", "token", "cookie"].iter().any(|w| value.contains(w)) {
            return Some("a header that signs in");
        }
        if matches!(key, "token" | "oauthtoken" | "password" | "smtppass") && !value.is_empty() || value.contains("password=") {
            return Some("a password or a token");
        }
    }
    None
}

/// The configs under `.git/modules`, one for each submodule.
fn submodules(modules: &Path) -> Vec<PathBuf> {
    let (mut todo, mut out) = (vec![(modules.to_path_buf(), 0)], Vec::new());
    while let Some((dir, depth)) = todo.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            if out.len() >= MOST {
                return out;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < DEEP && !["objects", "refs", "logs", "hooks"].iter().any(|n| name == *n) => todo.push((e.path(), depth + 1)),
                Ok(t) if !t.is_dir() && (name == "config" || name == "config.worktree") => out.push(e.path()),
                _ => {}
            }
        }
    }
    out
}

/// Why a run for someone else isn't made in `folder`: the first git config
/// it could read that holds a sign-in. `yours` are the person's own config
/// files, which the run is let read; paths under `home` are said from `~`.
pub fn refusal(folder: &Path, yours: &[String], home: &str) -> Option<String> {
    let git = folder.join(".git");
    let mut files = vec![git.join("config"), git.join("config.worktree")];
    files.extend(submodules(&git.join("modules")));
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
            "# url = https://nova:old@git.example/atlas.git",
            "[http]\n\textraheader = X-Trace: on",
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
            assert!(why.contains(&*f.to_string_lossy()) && !why.contains("made-up"), "{why}");
            std::fs::write(&f, plain).unwrap();
        }
        assert_eq!(refusal(&d.join("no-such-folder"), &[], "/home/nova"), None, "a folder with no git has nothing to say");
        let _ = std::fs::remove_dir_all(&d);
    }
}
