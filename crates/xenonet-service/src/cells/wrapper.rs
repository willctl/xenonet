//! The program every Claude Code run in a cell starts: a small `sh` script
//! the prepared cell holds, root-owned and not writable by the cell's user.
//! It reads the sign-in from the first line of its standard input, hands it
//! to Claude Code on a pipe (descriptor 3), and leaves the rest of standard
//! input (the prompt) to Claude Code.

use std::fmt::Write as _;
use xenonet_engine::confine::{CELL_HOME, CELL_PATH, CELL_RUN_PROGRAM};

/// Where the settings of one run are written, as root, before it starts.
pub const SETTINGS_PATH: &str = "/etc/xenonet-cell/settings.json";
/// The one MCP configuration a run loads: no servers.
pub const MCP_PATH: &str = "/etc/xenonet-cell/mcp.json";
/// The folder both are in, root-owned.
pub const CONFIG_DIR: &str = "/etc/xenonet-cell";
/// Claude Code's temp folder in the cell.
pub const GUEST_TEMP: &str = "/tmp/xn-tmp";

/// Where the wrapper lives.
pub const PATH: &str = CELL_RUN_PROGRAM;

/// The flags every run starts Claude Code with. `acceptEdits` lets it edit
/// in the folder (the settings' deny rules hold the paths that matter); the
/// settings are the one file, outside the folder and the temp folder, and no
/// other source is read; no server and no slash command or skill of the
/// folder's is loaded.
fn flags() -> [&'static str; 13] {
    [
        "--permission-mode",
        "acceptEdits",
        "--settings",
        SETTINGS_PATH,
        "--setting-sources=",
        "--strict-mcp-config",
        "--mcp-config",
        MCP_PATH,
        "--disable-slash-commands",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
    ]
}

/// The wrapper's text, starting the Claude Code at `claude`.
///
/// The token never leaves a shell variable until it is written to a pipe:
/// the first line of standard input is read, a background pipeline writes it
/// to a new pipe whose read end becomes descriptor 3 of Claude Code (which
/// reads it up to the newline and drops the variable that names the
/// descriptor), and the wrapper forgets it. Standard input is put back as
/// it was, so what is left of it, the prompt, is Claude Code's own. If
/// descriptor 3 is not a pipe the wrapper stops before Claude Code starts.
pub fn text(claude: &str) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut env = vec![
        ("PATH".to_owned(), CELL_PATH.to_owned()),
        ("CLAUDE_CONFIG_DIR".to_owned(), format!("{CELL_HOME}/.claude")),
        ("CLAUDE_CODE_TMPDIR".to_owned(), GUEST_TEMP.to_owned()),
        ("DISABLE_AUTOUPDATER".to_owned(), "1".to_owned()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(), "1".to_owned()),
        ("CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR".to_owned(), "3".to_owned()),
    ];
    env.extend(crate::compose::runtime::sandbox::git_guard());
    let exports = env.iter().fold(String::new(), |mut out, (k, v)| {
        let _ = writeln!(out, "  export {k}={}", quote(v));
        out
    });
    let flags: String = flags().iter().map(|f| quote(f)).collect::<Vec<_>>().join(" ");
    format!(
        r#"#!/bin/sh
# Written by `xenonet cells prepare`. Root-owned: the cell's user cannot change it.
# Reads the sign-in from the first line of standard input and hands it to
# Claude Code on descriptor 3, a pipe. What is left of standard input is the prompt.
ulimit -c 0
IFS= read -r tok || exit 64
[ -n "$tok" ] || exit 64
exec 4<&0
printf '%s\n' "$tok" | (
  unset tok
  exec 3<&0 0<&4 4<&-
  [ -p /dev/fd/3 ] || exit 70
  if [ -d /proc/self/fd ]; then
    case "$(readlink /proc/self/fd/3)" in pipe:*) ;; *) exit 70 ;; esac
  fi
{exports}  exec {claude} {flags}
) &
child=$!
unset tok
wait "$child"
exit $?
"#,
        claude = quote(claude),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn temp(tag: &str) -> std::path::PathBuf {
        let d = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-wrapper-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("a folder");
        d
    }

    /// A stand-in for Claude Code that records what it was given.
    fn fake_claude(dir: &std::path::Path) -> std::path::PathBuf {
        let out = dir.display();
        let file = dir.join("claude");
        std::fs::write(
            &file,
            format!(
                "#!/bin/sh\nif [ -p /dev/fd/3 ]; then echo pipe > '{out}/kind'; else echo not-a-pipe > '{out}/kind'; fi\nread -r t <&3; printf '%s' \"$t\" > '{out}/fd3'\ncat > '{out}/stdin'\nenv > '{out}/env'\nprintf '%s\\n' \"$@\" > '{out}/args'\n"
            ),
        )
        .expect("a script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        file
    }

    fn run(dir: &std::path::Path, stdin: &[u8]) -> std::process::ExitStatus {
        let claude = fake_claude(dir);
        let script = dir.join("wrapper.sh");
        std::fs::write(&script, text(&claude.to_string_lossy())).expect("the wrapper");
        let mut child = Command::new("/bin/sh")
            .arg(&script)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sh");
        child.stdin.take().expect("stdin").write_all(stdin).expect("write");
        child.wait().expect("exit")
    }

    #[test]
    fn the_token_reaches_claude_on_a_pipe_at_descriptor_3_and_the_prompt_stays_its_stdin() {
        let dir = temp("fd3");
        assert!(run(&dir, b"sk-ant-made-up-token\ntidy atlas\nsecond line\n").success());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        assert_eq!(read("kind").trim(), "pipe", "descriptor 3 is a real pipe, never a file");
        assert_eq!(read("fd3"), "sk-ant-made-up-token");
        assert_eq!(read("stdin"), "tidy atlas\nsecond line\n");
        let env = read("env");
        assert!(!env.contains("made-up"), "the token is in no variable: {env}");
        assert!(env.contains("CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR=3"), "{env}");
        for want in [
            "CLAUDE_CONFIG_DIR=/tmp/xn-home/.claude",
            "CLAUDE_CODE_TMPDIR=/tmp/xn-tmp",
            "DISABLE_AUTOUPDATER=1",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
            "GIT_CONFIG_COUNT=3",
            "GIT_CONFIG_KEY_0=core.fsmonitor",
            "GIT_CONFIG_KEY_1=core.hooksPath",
            "GIT_CONFIG_KEY_2=safe.bareRepository",
        ] {
            assert!(env.lines().any(|l| l == want), "{want} is set: {env}");
        }
        assert!(!env.lines().any(|l| l.starts_with("tok=") || l.starts_with("CLAUDE_CODE_OAUTH_TOKEN=")), "{env}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn claude_gets_the_fixed_flags_and_no_others() {
        let dir = temp("flags");
        assert!(run(&dir, b"tok\nhi\n").success());
        let args: Vec<String> = std::fs::read_to_string(dir.join("args")).unwrap_or_default().lines().map(str::to_string).collect();
        let want = [
            "--permission-mode",
            "acceptEdits",
            "--settings",
            SETTINGS_PATH,
            "--setting-sources=",
            "--strict-mcp-config",
            "--mcp-config",
            MCP_PATH,
            "--disable-slash-commands",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
        ];
        assert_eq!(args, want);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_no_token_line_nothing_runs() {
        let dir = temp("empty");
        assert!(!run(&dir, b"").success());
        assert!(!run(&dir, b"\nprompt only\n").success(), "an empty first line is no token");
        assert!(!dir.join("kind").exists(), "claude never started");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_text_never_names_a_token_and_opens_with_no_core_dumps() {
        let t = text("/home/cell/.local/bin/claude");
        assert!(t.starts_with("#!/bin/sh\n"), "{t}");
        assert!(t.contains("ulimit -c 0"), "a crash leaves no core with the token in it");
        assert!(t.contains("exec '/home/cell/.local/bin/claude'"), "{t}");
        assert!(!t.contains("export tok") && !t.contains("sk-ant"), "{t}");
    }
}
