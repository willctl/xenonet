//! The program every Claude Code run in a cell starts: a small `sh` script
//! the prepared cell holds, root-owned and not writable by the cell's user.
//! It reads the sign-in from the first line of its standard input, hands it
//! to Claude Code on a pipe (descriptor 3), and leaves the rest of standard
//! input (the prompt) to Claude Code.

use xenonet_engine::confine::CELL_RUN_PROGRAM;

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

/// The wrapper's text, starting the Claude Code at `claude`.
pub fn text(_claude: &str) -> String {
    todo!("the wrapper")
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
