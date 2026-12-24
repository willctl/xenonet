//! A turn XenoNet runs of its own with Codex (the narration, or a pass over
//! the projects folder): one `codex exec` on a prompt, resolving to its
//! last message. The run has a Codex home of its own, which shares only
//! your sign-in: none of your Codex's plugins, hooks or instructions.

use async_trait::async_trait;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use xenonet_adapter::platform::OwnTurn;

const TIMEOUT: Duration = Duration::from_secs(120);

/// What XenoNet's own `codex exec` runs leave out, as Xenolith's do: the
/// tools a narration or a sort has no use for, and everything a Codex home
/// brings in (plugins, apps, hooks, XenoNet's own among them, memories and
/// skills). Each goes as `-c features.<name>=false`, which a Codex that
/// doesn't know the name passes over, where `--disable` would refuse it.
const FEATURES_OFF: [&str; 16] = [
    "plugins",
    "apps",
    "hooks",
    "memories",
    "multi_agent",
    "goals",
    "shell_tool",
    "unified_exec",
    "view_image",
    "image_generation",
    "skill_search",
    "tool_suggest",
    "browser_use",
    "computer_use",
    "in_app_browser",
    "sleep_tool",
];

/// The arguments of one `codex exec` turn: ephemeral, read-only, in its own
/// folder, its last message written to `out`, in a schema's shape when
/// there's one. It runs in a Codex home of its own (codex_run_home), which
/// has no config.toml or rules to load, so it needs no
/// --ignore-user-config or --ignore-rules, which an older Codex would
/// refuse. It reads no AGENTS.md or skills, with no shell, web search or
/// plugins; sign-in stays in auth.json, never the keychain, so a token
/// refreshed during the run lands in the file it links to.
fn codex_exec_args(dir: &str, out: &str, schema_file: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = ["exec", "--ephemeral", "--skip-git-repo-check", "-s", "read-only", "--color", "never", "-C", dir].iter().map(ToString::to_string).collect();
    let settings = [
        "web_search=\"disabled\"",
        "project_doc_max_bytes=0",
        "history.persistence=\"none\"",
        "skills.include_instructions=false",
        "skills.bundled.enabled=false",
        "cli_auth_credentials_store=\"file\"",
    ];
    for kv in settings.iter().map(ToString::to_string).chain(FEATURES_OFF.iter().map(|f| format!("features.{f}=false"))) {
        args.extend(["-c".to_string(), kv]);
    }
    args.extend(["-o".to_string(), out.to_string()]);
    if let Some(f) = schema_file {
        args.extend(["--output-schema".to_string(), f.to_string()]);
    }
    args.push("-".into());
    args
}

/// The Codex home of one of XenoNet's own `codex exec` runs, `home` in the
/// run's folder, so the run loads none of the plugins, hooks, rules, skills
/// or AGENTS.md in yours (`user_home`, your CODEX_HOME). Only your sign-in
/// is shared: your auth.json is linked there, never copied, so a token
/// Codex refreshes during the run is written to yours and yours stays
/// signed in. When it can't be linked either way (LINK_ORDER), the run
/// would be signed out, so there's no run: the error says it couldn't
/// reach your sign-in, and why.
fn codex_run_home(dir: &str, user_home: &str) -> std::io::Result<String> {
    let home = Path::new(dir).join("home");
    std::fs::create_dir_all(&home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700))?;
    }
    let auth = Path::new(user_home).join("auth.json");
    if auth.is_file() {
        link_sign_in(&auth, &home.join("auth.json"), &LINK_ORDER, &mut make_link)?;
    }
    Ok(home.to_string_lossy().into_owned())
}

/// A way to put your auth.json in a run's home that shares the one file,
/// so what Codex writes to it reaches yours. A copy wouldn't, and is never
/// made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Symbolic,
    Hard,
}

impl Link {
    fn name(self) -> &'static str {
        match self {
            Link::Symbolic => "a symbolic link",
            Link::Hard => "a hard link",
        }
    }
}

/// The links a run's home tries, in order. On Windows an account may make
/// a symbolic link only with Developer Mode or a privilege, while a hard
/// link needs only the same volume, and the temporary folder is usually on
/// the profile's: there a hard link comes first. Elsewhere a symbolic link
/// always can be made, and says where it points.
const fn link_order(windows: bool) -> [Link; 2] {
    if windows {
        [Link::Hard, Link::Symbolic]
    } else {
        [Link::Symbolic, Link::Hard]
    }
}

/// This system's order.
const LINK_ORDER: [Link; 2] = link_order(cfg!(windows));

fn make_link(how: Link, from: &Path, to: &Path) -> std::io::Result<()> {
    match how {
        Link::Hard => std::fs::hard_link(from, to),
        #[cfg(unix)]
        Link::Symbolic => std::os::unix::fs::symlink(from, to),
        #[cfg(windows)]
        Link::Symbolic => std::os::windows::fs::symlink_file(from, to),
        #[cfg(not(any(unix, windows)))]
        Link::Symbolic => Err(std::io::Error::other("this system makes no symbolic links")),
    }
}

/// Links your sign-in (`auth`) to `to` each way in `order`, through `link`,
/// until one works. When none does, the error says plainly that the run
/// couldn't reach your sign-in, what to change, and why each link failed.
fn link_sign_in(auth: &Path, to: &Path, order: &[Link], link: &mut dyn FnMut(Link, &Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut why = Vec::new();
    for &how in order {
        match link(how, auth, to) {
            Ok(()) => return Ok(()),
            Err(e) => why.push(format!("{}: {e}", how.name())),
        }
    }
    Err(std::io::Error::other(format!(
        "XenoNet's codex exec couldn't reach your Codex sign-in, so it didn't run. It shares your auth.json through a link in its own folder and never copies it, and no link could be made ({}). A hard link needs your Codex home and the temporary folder on the same drive; a symbolic link on Windows needs Developer Mode.",
        why.join("; ")
    )))
}

/// Codex's own turn: with a schema, Codex answers in that shape
/// (--output-schema).
pub struct Exec;

#[async_trait]
impl OwnTurn for Exec {
    async fn ask(&self, program: &str, prompt: &str, schema: Option<Value>, home: &str) -> Result<String, String> {
        ask_codex(program, prompt, schema, home).await
    }
}

/// What would have a run billed to a key, or sent to a gateway, that the
/// service's environment happens to have, and not to your sign-in.
pub(crate) const KEYS: [&str; 5] = ["OPENAI_API_KEY", "CODEX_API_KEY", "OPENAI_BASE_URL", "OPENAI_ORG_ID", "OPENAI_ORGANIZATION"];

/// The run in its own home, on the sign-in linked there. With no sign-in
/// in it, a key is the only way in there is, and stays.
fn in_home(cmd: &mut std::process::Command, home: &str) {
    cmd.env("CODEX_HOME", home);
    if Path::new(home).join("auth.json").exists() {
        for k in KEYS {
            cmd.env_remove(k);
        }
    }
}

async fn ask_codex(bin: &str, prompt: &str, schema: Option<Value>, codex_home: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("xenonet-codex-{}-{}", std::process::id(), xenonet_text::time::now_ms() as u64));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join("last.txt");
    let ready = (|| -> Result<(Option<String>, String), String> {
        let schema_file = match schema {
            Some(s) => {
                let f = dir.join("schema.json");
                std::fs::write(&f, xenonet_text::json::stringify(&s, 0)).map_err(|e| e.to_string())?;
                Some(f.to_string_lossy().into_owned())
            }
            None => None,
        };
        let home = codex_run_home(&dir.to_string_lossy(), codex_home).map_err(|e| e.to_string())?;
        Ok((schema_file, home))
    })();
    let (schema_file, home) = match ready {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let args = codex_exec_args(&dir.to_string_lossy(), &out.to_string_lossy(), schema_file.as_deref());
    let ran = async {
        let mut cmd = Command::new(bin);
        xenonet_os::process::Background::no_window(cmd.as_std_mut());
        in_home(cmd.as_std_mut(), &home);
        let mut child = cmd
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| e.to_string())?;
        // A codex that quits before reading all of a long prompt breaks the
        // pipe; its exit says what happened.
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes()).await;
        }
        let done = tokio::time::timeout(TIMEOUT, child.wait_with_output()).await.map_err(|_| "codex exec timed out".to_string())?.map_err(|e| e.to_string())?;
        let stderr = String::from_utf8_lossy(&done.stderr).into_owned();
        Ok::<_, String>((done.status.code(), stderr))
    }
    .await;
    let msg = std::fs::read_to_string(&out).map(|t| xenonet_text::text::trim(&t).to_string()).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    let (code, stderr) = ran?;
    if msg.is_empty() {
        let tail: String = stderr.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(format!("codex exec exited {}: {tail}", code.map_or_else(|| "null".into(), |c| c.to_string())));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_sign_in_pays_and_no_key_from_the_environment() {
        let dir = std::env::temp_dir().join(format!("xenonet-own-turn-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let taken_out = || {
            let mut cmd = std::process::Command::new("codex");
            in_home(&mut cmd, &dir.to_string_lossy());
            cmd.get_envs().filter(|(_, v)| v.is_none()).count()
        };
        assert_eq!(taken_out(), 0, "signed in with a key alone: it stays");
        std::fs::write(dir.join("auth.json"), "{}").unwrap();
        assert_eq!(taken_out(), KEYS.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_run_has_a_codex_home_of_its_own_with_your_sign_in() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("xenonet-narrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let yours = dir.join("yours");
        std::fs::create_dir_all(&yours).unwrap();
        std::fs::write(yours.join("auth.json"), "{\"signed\":\"in\"}").unwrap();
        std::fs::write(yours.join("AGENTS.md"), "Always answer in French.").unwrap();
        // A stand-in for codex: it notes the home it ran in and what's
        // there, then answers where -o says.
        let seen = dir.join("seen");
        let fake = dir.join("codex");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$CODEX_HOME\" > '{seen}'\nls -A \"$CODEX_HOME\" >> '{seen}'\ncat \"$CODEX_HOME/auth.json\" >> '{seen}'\nwhile [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=\"$2\"; shift; done\ncat > /dev/null\nprintf '  All quiet.\\n' > \"$out\"\n",
            seen = seen.display()
        );
        std::fs::write(&fake, script).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let said = ask_codex(&fake.to_string_lossy(), "Sort these", None, &yours.to_string_lossy()).await;
        assert_eq!(said.as_deref(), Ok("All quiet."));
        let seen = std::fs::read_to_string(&seen).unwrap();
        let mut lines = seen.lines();
        let home = lines.next().unwrap();
        assert!(home.starts_with(&std::env::temp_dir().join("xenonet-codex-").to_string_lossy().into_owned()) && home.ends_with("home"), "{home}");
        assert_eq!(lines.collect::<Vec<_>>(), ["auth.json", "{\"signed\":\"in\"}"], "your sign-in, and none of your instructions");
        assert!(!Path::new(home).exists(), "the run's folder is gone afterwards");
        assert_eq!(std::fs::read_to_string(yours.join("auth.json")).unwrap(), "{\"signed\":\"in\"}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_codex_run_is_isolated() {
        let args = codex_exec_args("/t/run", "/t/run/last.txt", Some("/t/run/schema.json"));
        let after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str());
        assert_eq!(
            (after("-C"), after("-o"), after("--output-schema"), args.last().map(String::as_str)),
            (Some("/t/run"), Some("/t/run/last.txt"), Some("/t/run/schema.json"), Some("-"))
        );
        assert!(args.iter().any(|a| a == "--ephemeral"));
        let set: Vec<&str> = args.windows(2).filter(|w| w[0] == "-c").map(|w| w[1].as_str()).collect();
        for kv in [
            "features.plugins=false",
            "features.hooks=false",
            "features.shell_tool=false",
            "features.unified_exec=false",
            "web_search=\"disabled\"",
            "cli_auth_credentials_store=\"file\"",
        ] {
            assert!(set.contains(&kv), "{kv}");
        }
        for flag in ["--disable", "--ignore-user-config", "--ignore-rules", "--strict-config"] {
            assert!(!args.iter().any(|a| a == flag), "{flag}: a Codex that doesn't know it, or a feature, fails the run");
        }
        assert!(!codex_exec_args("/t", "/t/o", None).iter().any(|a| a == "--output-schema"));
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_runs_home_links_your_sign_in_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("xenonet-run-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let yours = dir.join("yours");
        std::fs::create_dir_all(&yours).unwrap();
        std::fs::write(yours.join("auth.json"), "{}").unwrap();
        std::fs::write(yours.join("hooks.json"), "{}").unwrap();
        std::fs::write(yours.join("AGENTS.md"), "Always answer in French.").unwrap();
        let run = dir.join("run");
        std::fs::create_dir_all(&run).unwrap();
        let home = codex_run_home(&run.to_string_lossy(), &yours.to_string_lossy()).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&home).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["auth.json"]);
        let auth = Path::new(&home).join("auth.json");
        assert!(std::fs::symlink_metadata(&auth).unwrap().file_type().is_symlink(), "linked, never copied");
        assert_eq!(std::fs::canonicalize(&auth).unwrap(), std::fs::canonicalize(yours.join("auth.json")).unwrap());
        // Someone signed out of Codex: the run's home has no sign-in.
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let bare = codex_run_home(&other.to_string_lossy(), &dir.join("nobody").to_string_lossy()).unwrap();
        assert_eq!(std::fs::read_dir(&bare).unwrap().count(), 0);
        std::fs::remove_dir_all(&run).unwrap();
        assert!(yours.join("auth.json").is_file(), "taking the run's folder away leaves yours");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // On every system, Windows's hard link included: what Codex writes to
    // the run's auth.json is written to yours.
    #[test]
    fn a_codex_runs_sign_in_is_yours_not_a_copy() {
        let dir = std::env::temp_dir().join(format!("xenonet-run-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let yours = dir.join("yours");
        std::fs::create_dir_all(&yours).unwrap();
        std::fs::write(yours.join("auth.json"), "{\"tokens\":\"old\"}").unwrap();
        let run = dir.join("run");
        std::fs::create_dir_all(&run).unwrap();
        let home = codex_run_home(&run.to_string_lossy(), &yours.to_string_lossy()).unwrap();
        std::fs::write(Path::new(&home).join("auth.json"), "{\"tokens\":\"refreshed\"}").unwrap();
        assert_eq!(std::fs::read_to_string(yours.join("auth.json")).unwrap(), "{\"tokens\":\"refreshed\"}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_hard_link_comes_first_on_windows_and_the_other_link_after() {
        assert_eq!(link_order(true), [Link::Hard, Link::Symbolic]);
        assert_eq!(link_order(false), [Link::Symbolic, Link::Hard]);
        assert_eq!(LINK_ORDER, link_order(cfg!(windows)));
        let (auth, to) = (Path::new("yours/auth.json"), Path::new("run/home/auth.json"));
        for windows in [true, false] {
            let order = link_order(windows);
            // The first link fails, as a symbolic one does without Developer
            // Mode, or a hard one across volumes: the other is tried.
            let mut tried = Vec::new();
            let mut first_fails = |how: Link, from: &Path, at: &Path| {
                assert_eq!((from, at), (auth, to));
                tried.push(how);
                if tried.len() == 1 {
                    Err(std::io::Error::other("refused"))
                } else {
                    Ok(())
                }
            };
            assert!(link_sign_in(auth, to, &order, &mut first_fails).is_ok());
            assert_eq!(tried, order);
            // The first works: nothing else is tried.
            let mut tried = Vec::new();
            assert!(link_sign_in(auth, to, &order, &mut |how, _, _| {
                tried.push(how);
                Ok(())
            })
            .is_ok());
            assert_eq!(tried, [order[0]]);
        }
    }

    #[test]
    fn when_no_link_can_be_made_the_run_says_it_couldnt_reach_your_sign_in() {
        let dir = std::env::temp_dir().join(format!("xenonet-run-unlinked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let auth = dir.join("auth.json");
        std::fs::write(&auth, "{}").unwrap();
        let to = dir.join("run-auth.json");
        let mut tried = Vec::new();
        let err = link_sign_in(&auth, &to, &link_order(true), &mut |how, _, _| {
            tried.push(how);
            Err(std::io::Error::other(match how {
                Link::Hard => "not the same device",
                Link::Symbolic => "a required privilege is not held",
            }))
        })
        .unwrap_err()
        .to_string();
        assert_eq!(tried, [Link::Hard, Link::Symbolic]);
        assert!(err.starts_with("XenoNet's codex exec couldn't reach your Codex sign-in, so it didn't run."), "{err}");
        assert!(err.contains("(a hard link: not the same device; a symbolic link: a required privilege is not held)"), "{err}");
        assert!(err.contains("never copies it") && err.contains("Developer Mode"), "{err}");
        assert!(!err.contains(&dir.to_string_lossy().into_owned()), "no folder of yours in the error");
        assert!(!to.exists(), "never copied");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
