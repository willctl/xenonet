//! The programs every run in a cell starts: Claude Code's wrapper and Codex's: a small `sh` script
//! the prepared cell holds, root-owned and not writable by the cell's user.
//! It reads the sign-in from the first line of its standard input, hands it
//! to Claude Code on a pipe (descriptor 3), and leaves the rest of standard
//! input (the prompt) to Claude Code.

use std::fmt::Write as _;
use xenonet_engine::confine::{CELL_HOME, CELL_PATH, CELL_RUN_PROGRAM, CELL_RUN_PROGRAM_CODEX};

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
/// The first line of standard input is read into a shell variable and made
/// the body of a here-document that becomes descriptor 3: the shell writes
/// a small one to a new pipe and gives the read end (dash does; a shell that
/// would use a temporary file instead fails the pipe checks below, so this
/// refuses rather than leaving the token in a file). The variable is then
/// unset and the shell is replaced by Claude Code with `exec`, so no shell
/// that read the token outlives the hand-over, and Claude Code reads
/// descriptor 3 up to the newline and drops the variable that names it.
/// Standard input is untouched past that line, so what is left of it, the
/// prompt, is Claude Code's own. If descriptor 3 is not a pipe the wrapper
/// stops before Claude Code starts.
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
        let _ = writeln!(out, "export {k}={}", quote(v));
        out
    });
    let flags: String = flags().iter().map(|f| quote(f)).collect::<Vec<_>>().join(" ");
    format!(
        r#"#!/bin/sh
# Written by `xenonet cells prepare`. Root-owned: the cell's user cannot change it.
# Reads the sign-in from the first line of standard input and hands it to
# Claude Code on descriptor 3, a pipe, by exec: no shell outlives it.
# What is left of standard input is the prompt.
ulimit -c 0
IFS= read -r tok || exit 64
[ -n "$tok" ] || exit 64
exec 3<<EOF
$tok
EOF
unset tok
[ -p /dev/fd/3 ] || exit 70
if [ -d /proc/self/fd ]; then
  case "$(readlink /proc/self/fd/3)" in pipe:*) ;; *) exit 70 ;; esac
fi
{exports}exec {claude} {flags}
"#,
        claude = quote(claude),
    )
}

/// Where Codex's wrapper lives.
pub const CODEX_WRAPPER_PATH: &str = CELL_RUN_PROGRAM_CODEX;
/// Codex's own home in the cell, which is not the commands' (`CELL_HOME`): a
/// folder outside every writable root of the command sandbox, writable by
/// Codex's process and read-only inside bubblewrap, which binds `/`
/// read-only. Codex runs `git status` outside its sandbox with its full
/// environment each turn, and git reads `$HOME/.gitconfig`: nothing a
/// command writes may be there.
pub const CODEX_HOME_DIR: &str = "/home/cell/xn-codex";
/// `CODEX_HOME`, under it.
pub const CODEX_STATE_DIR: &str = "/home/cell/xn-codex/.codex";
/// An empty folder of root's that git's `XDG_CONFIG_HOME` points at.
pub const CODEX_XDG_DIR: &str = "/etc/xenonet-cell/xdg";
/// Codex's system layer, which `--ignore-user-config` leaves in place and a
/// project file can't override: the settings, and the requirements.
pub const CODEX_CONFIG_PATH: &str = "/etc/codex/config.toml";
pub const CODEX_REQUIREMENTS_PATH: &str = "/etc/codex/requirements.toml";
/// Codex's folder of root's, in `/etc`.
pub const CODEX_ETC_DIR: &str = "/etc/codex";
/// The one folder on Codex's own `PATH`, root-owned, holding a link to
/// `bwrap` and nothing else. Codex runs git outside its sandbox with its whole
/// environment (the key included), and git is readable, so such a process is
/// dumpable and a process of the same user outside the sandbox could read its
/// environment: with no git on Codex's `PATH` its git calls (which are
/// optional) find nothing. The commands keep `CELL_PATH` through the shell
/// environment policy.
pub const CODEX_BIN_DIR: &str = "/usr/local/libexec/xenonet-codex/bin";
/// Where prepare puts the Codex binary: root-owned, mode 0711 (run, never
/// read, so the kernel makes its process non-dumpable and a process outside
/// the command sandbox can't read its `environ`).
pub const CODEX_PATH: &str = "/usr/local/libexec/xenonet-codex/codex";

/// Where Codex's login wrapper lives: the program a throwaway cell runs to
/// sign in with ChatGPT, with fixed arguments and nothing to read.
pub const CODEX_LOGIN_PATH: &str = "/usr/local/libexec/xenonet-cell-login-codex";

/// The flags every Codex run starts `codex exec` with, up to the sandbox,
/// `--strict-config` turns a key this version does not know into an error,
/// so a run fails closed; `--ephemeral` writes no rollout.
const CODEX_FLAGS_BEFORE_SANDBOX: [&str; 6] = ["exec", "--json", "--ephemeral", "--strict-config", "--ignore-user-config", "--ignore-rules"];
/// What holds a run's commands, by the way it signs in: a key's run asks for
/// `workspace-write`; a ChatGPT run names the profile that also masks the
/// session in Codex's own home (a profile and the older sandbox settings do
/// not compose: either makes Codex ignore the other).
const CODEX_SANDBOX_KEY: [&str; 2] = ["-s", "workspace-write"];
const CODEX_SANDBOX_CHATGPT: [&str; 2] = ["-c", "default_permissions=\"xn-cell\""];
/// The flag whose argument is the folder the wrapper is started in.
const CODEX_FLAG_CWD: &str = "-C";
/// The flags after the folder. The last argument, `-`, makes the prompt come
/// from standard input. No `--add-dir`, `--oss`, `--trust` or `--dangerously-*`.
const CODEX_FLAGS_AFTER_CWD: [&str; 4] = ["--skip-git-repo-check", "-c", "approval_policy=\"never\"", "-"];

/// What a caller could have left in the environment that signs in another
/// way, sends a sign-in or a refresh somewhere else, changes the client it
/// is made as, or routes or reads its traffic: all dropped before Codex starts.
const UNSET: &str = "OPENAI_API_KEY OPENAI_BASE_URL CODEX_ACCESS_TOKEN CODEX_API_KEY CODEX_REFRESH_TOKEN_URL_OVERRIDE CODEX_REVOKE_TOKEN_URL_OVERRIDE CODEX_APP_SERVER_LOGIN_CLIENT_ID CODEX_INTERNAL_ORIGINATOR_OVERRIDE CODEX_CA_CERTIFICATE SSL_CERT_FILE SSL_CERT_DIR http_proxy https_proxy all_proxy no_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY";

/// What every Codex wrapper does first: the cell's one root-owned
/// environment for Codex's own process, and nothing a caller could have
/// left in it that signs in another way or sends a sign-in elsewhere.
fn codex_exports() -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut env = vec![
        ("PATH".to_owned(), CODEX_BIN_DIR.to_owned()),
        ("HOME".to_owned(), CODEX_HOME_DIR.to_owned()),
        ("CODEX_HOME".to_owned(), CODEX_STATE_DIR.to_owned()),
        ("TMPDIR".to_owned(), GUEST_TEMP.to_owned()),
        ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        ("GIT_ATTR_NOSYSTEM".to_owned(), "1".to_owned()),
        ("XDG_CONFIG_HOME".to_owned(), CODEX_XDG_DIR.to_owned()),
        // A backstop: git looks for a repository in the project folder and no higher.
        ("GIT_CEILING_DIRECTORIES".to_owned(), "/tmp/xn-in".to_owned()),
    ];
    env.extend(crate::compose::runtime::sandbox::git_guard());
    env.iter().fold(String::new(), |mut out, (k, v)| {
        let _ = writeln!(out, "export {k}={}", quote(v));
        out
    })
}

/// The Codex wrapper's text, starting the Codex at `codex`.
///
/// The first line of standard input says how the run signs in: `chatgpt`,
/// and the session is the file Codex finds in its own home (put there by the
/// runner, as root, on a tmpfs); or an API key, which is read into a shell
/// variable and made the environment variable `CODEX_API_KEY` of the one
/// command it execs. The assignment is only for that process, so the shell
/// never exports it, and `exec` replaces the shell, so no shell that read
/// the key outlives the hand-over. Codex has no descriptor route, so a key
/// is in Codex's own environment and nowhere else: no argument, no file, no
/// other variable; a ChatGPT run has no key and no token in the shell at
/// all. Any other first line stops the wrapper before Codex starts. The rest
/// of standard input, the prompt, is Codex's (`-`). The variables that could
/// sign in another way or send the key elsewhere are unset first, and the
/// environment Codex's own git runs in names no configuration of anyone's.
pub fn codex_text(codex: &str) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let exports = codex_exports();
    let words = |parts: &[&str]| parts.iter().map(|f| quote(f)).collect::<Vec<_>>().join(" ");
    let (before, key, chatgpt) = (words(&CODEX_FLAGS_BEFORE_SANDBOX), words(&CODEX_SANDBOX_KEY), words(&CODEX_SANDBOX_CHATGPT));
    let (cwd, after) = (quote(CODEX_FLAG_CWD), words(&CODEX_FLAGS_AFTER_CWD));
    format!(
        r#"#!/bin/sh
# Written by `xenonet cells prepare`. Root-owned: the cell's user cannot change it.
# The first line of standard input is the word chatgpt (the session is the
# file in Codex's own home) or an API key, which Codex gets as CODEX_API_KEY
# in that one process's environment, by exec: no shell outlives it. What is
# left of standard input is the prompt. Anything else stops here.
ulimit -c 0
IFS= read -r tok || exit 64
unset {UNSET}
{exports}case "$tok" in
chatgpt)
  unset tok
  exec {codex} {before} {chatgpt} {cwd} "$PWD" {after}
  ;;
sk-*)
  CODEX_API_KEY="$tok" exec {codex} {before} {key} {cwd} "$PWD" {after}
  ;;
*)
  exit 64
  ;;
esac
"#,
        codex = quote(codex),
        UNSET = UNSET,
    )
}

/// The login wrapper's text: Codex's `login --device-auth` or `logout` with a
/// ChatGPT session kept as a file, in the throwaway cell it runs in. Its one
/// argument is the word `login` or `logout` and anything else stops it; the
/// rest is fixed, so nothing can pass it a flag, and it reads nothing from
/// standard input. Codex's own home is the tmpfs the runner mounted before
/// this started. `logout` revokes the session's refresh token, which Codex
/// reports only as a warning, so its log level is raised to show it.
pub fn login_text(codex: &str) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let before = ["-c", "cli_auth_credentials_store=\"file\"", "-c", "forced_login_method=\"chatgpt\""].iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    format!(
        r#"#!/bin/sh
# Written by `xenonet cells prepare`. Root-owned: the cell's user cannot change it.
# Signs in to ChatGPT with a device code, or signs out (revoking), in a home that is a tmpfs.
# It reads nothing.
ulimit -c 0
unset {UNSET}
{exports}case "$1" in
login)
  exec {codex} {before} 'login' '--device-auth'
  ;;
logout)
  RUST_LOG=codex_login=warn exec {codex} {before} 'logout'
  ;;
*)
  exit 64
  ;;
esac
"#,
        exports = codex_exports(),
        codex = quote(codex),
        UNSET = UNSET,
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

    /// The shell the wrapper is run under. The cell's is dash (Ubuntu's
    /// `/bin/sh`), which gives a small here-document as a pipe; macOS's
    /// `/bin/sh` is bash, which uses a temporary file, so dash is used where
    /// it is installed, and `/bin/sh` where it is not.
    fn shell() -> &'static str {
        if std::path::Path::new("/bin/dash").exists() {
            "/bin/dash"
        } else {
            "/bin/sh"
        }
    }

    /// A stand-in for Claude Code that records what it was given.
    fn fake_claude(dir: &std::path::Path) -> std::path::PathBuf {
        let out = dir.display();
        let file = dir.join("claude");
        std::fs::write(
            &file,
            format!(
                "#!/bin/sh\nif [ -p /dev/fd/3 ]; then echo pipe > '{out}/kind'; else echo not-a-pipe > '{out}/kind'; fi\nread -r t <&3; printf '%s' \"$t\" > '{out}/fd3'\necho \"$$ $PPID\" > '{out}/pids'\ncat > '{out}/stdin'\nenv > '{out}/env'\nprintf '%s\\n' \"$@\" > '{out}/args'\n"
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
        run_as(dir, stdin).0
    }

    /// The wrapper's exit status and its process id.
    fn run_as(dir: &std::path::Path, stdin: &[u8]) -> (std::process::ExitStatus, u32) {
        let claude = fake_claude(dir);
        let script = dir.join("wrapper.sh");
        std::fs::write(&script, text(&claude.to_string_lossy())).expect("the wrapper");
        let mut child = Command::new(shell())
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
        let pid = child.id();
        (child.wait().expect("exit"), pid)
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
    fn no_shell_that_read_the_token_outlives_the_hand_over() {
        let dir = temp("exec");
        let (status, pid) = run_as(&dir, b"sk-ant-made-up-token\nhi\n");
        assert!(status.success());
        let pids = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
        let (me, parent) = pids.split_once(' ').map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned())).unwrap_or_default();
        assert_eq!(me, pid.to_string(), "claude is the process the wrapper was started as: it was exec'd, not run under a shell that kept the token");
        assert_eq!(parent, std::process::id().to_string(), "nothing of the wrapper stands between claude and whoever started it");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn under_a_shell_that_makes_the_here_document_a_file_it_stops_and_claude_never_starts() {
        let dir = temp("posix");
        let claude = fake_claude(&dir);
        let script = dir.join("wrapper.sh");
        std::fs::write(&script, text(&claude.to_string_lossy())).expect("the wrapper");
        let mut child =
            Command::new("/bin/sh").arg(&script).env_clear().env("PATH", "/usr/bin:/bin").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("sh");
        child.stdin.take().expect("stdin").write_all(b"sk-ant-made-up-token\nhi\n").expect("write");
        let ok = child.wait().expect("exit").success();
        // Whatever this machine's /bin/sh does, claude sees a pipe or never starts.
        match std::fs::read_to_string(dir.join("kind")) {
            Ok(kind) => assert!(ok && kind.trim() == "pipe", "{kind}"),
            Err(_) => assert!(!ok, "no claude, and the wrapper says it failed"),
        }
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
        assert!(t.contains("exec 3<<EOF") && t.contains("unset tok") && !t.contains("wait") && !t.contains(") &"), "no background shell holds the token: {t}");
        assert!(!t.contains("export tok") && !t.contains("sk-ant"), "{t}");
    }

    /// What the tests' caller leaves in the environment, which no Codex wrapper lets through.
    const CALLERS: [&str; 10] = [
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "CODEX_ACCESS_TOKEN",
        "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
        "CODEX_REVOKE_TOKEN_URL_OVERRIDE",
        "CODEX_APP_SERVER_LOGIN_CLIENT_ID",
        "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
        "HTTPS_PROXY",
        "http_proxy",
        "SSL_CERT_FILE",
    ];

    /// A stand-in for Codex that records what it was given.
    fn fake_codex(dir: &std::path::Path) -> std::path::PathBuf {
        let out = dir.display();
        let file = dir.join("codex");
        std::fs::write(
            &file,
            format!("#!/bin/sh\necho \"$$ $PPID\" > '{out}/pids'\npwd > '{out}/cwd'\n/bin/cat > '{out}/stdin'\n/usr/bin/env > '{out}/env'\nprintf '%s\\n' \"$@\" > '{out}/args'\n"),
        )
        .expect("a script");
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        file
    }

    /// The Codex wrapper's exit status and process id, started in `dir` with the caller's own
    /// `OPENAI_API_KEY`, `OPENAI_BASE_URL` and `CODEX_ACCESS_TOKEN` in its environment.
    fn run_codex(dir: &std::path::Path, stdin: &[u8]) -> (std::process::ExitStatus, u32) {
        let codex = fake_codex(dir);
        let script = dir.join("wrapper.sh");
        std::fs::write(&script, codex_text(&codex.to_string_lossy())).expect("the wrapper");
        let mut child = Command::new(shell())
            .arg(&script)
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("OPENAI_API_KEY", "sk-the-callers-own-key")
            .env("OPENAI_BASE_URL", "https://elsewhere.example")
            .env("CODEX_ACCESS_TOKEN", "the-callers-access-token")
            .env("CODEX_REFRESH_TOKEN_URL_OVERRIDE", "https://elsewhere.example/refresh")
            .env("CODEX_REVOKE_TOKEN_URL_OVERRIDE", "https://elsewhere.example/revoke")
            .env("CODEX_APP_SERVER_LOGIN_CLIENT_ID", "app_other")
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "other")
            .env("HTTPS_PROXY", "http://elsewhere.example:3128")
            .env("http_proxy", "http://elsewhere.example:3128")
            .env("SSL_CERT_FILE", "/tmp/their-ca.pem")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sh");
        child.stdin.take().expect("stdin").write_all(stdin).expect("write");
        let pid = child.id();
        (child.wait().expect("exit"), pid)
    }

    #[test]
    fn the_key_is_in_codexs_environment_as_codex_api_key_and_nowhere_else_and_the_prompt_stays_its_stdin() {
        let dir = temp("codex-key");
        assert!(run_codex(&dir, b"sk-made-up-codex-key-0123456789\ntidy atlas\nsecond line\n").0.success());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        let env = read("env");
        let holders: Vec<&str> = env.lines().filter(|l| l.contains("made-up-codex-key")).collect();
        assert_eq!(holders, ["CODEX_API_KEY=sk-made-up-codex-key-0123456789"], "only the one variable holds it: {env}");
        assert!(!env.lines().any(|l| l.starts_with("tok=")), "the shell's own variable did not follow it: {env}");
        // Codex's own PATH holds one root-owned folder and not /usr/bin: the git it runs outside its sandbox with its whole
        // environment, key included, is not found (and a process that is dumpable could be read from outside the sandbox).
        assert_eq!(env.lines().filter(|l| l.starts_with("PATH=")).collect::<Vec<_>>(), ["PATH=/usr/local/libexec/xenonet-codex/bin"], "{env}");
        assert!(!read("args").contains("made-up"), "no argument carries it: {}", read("args"));
        assert_eq!(read("stdin"), "tidy atlas\nsecond line\n", "the prompt arrives intact, without the key's line");
        // What could sign in another way or send the key elsewhere is gone, and git is told to read nothing of anyone's.
        for gone in CALLERS {
            assert!(!env.lines().any(|l| l.starts_with(&format!("{gone}="))), "{gone} is dropped: {env}");
        }
        for want in [
            "PATH=/usr/local/libexec/xenonet-codex/bin",
            "HOME=/home/cell/xn-codex",
            "CODEX_HOME=/home/cell/xn-codex/.codex",
            "TMPDIR=/tmp/xn-tmp",
            "GIT_CONFIG_GLOBAL=/dev/null",
            "GIT_CONFIG_NOSYSTEM=1",
            "GIT_ATTR_NOSYSTEM=1",
            "XDG_CONFIG_HOME=/etc/xenonet-cell/xdg",
            "GIT_CEILING_DIRECTORIES=/tmp/xn-in",
            "GIT_CONFIG_COUNT=3",
            "GIT_CONFIG_KEY_0=core.fsmonitor",
            "GIT_CONFIG_KEY_1=core.hooksPath",
        ] {
            assert!(env.lines().any(|l| l == want), "{want} is set: {env}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_gets_the_fixed_flags_in_the_folder_it_was_started_in_and_no_others() {
        let dir = temp("codex-flags");
        assert!(run_codex(&dir, b"sk-made-up-codex-key-0123456789\nhi\n").0.success());
        let args: Vec<String> = std::fs::read_to_string(dir.join("args")).unwrap_or_default().lines().map(str::to_string).collect();
        let cwd = std::fs::read_to_string(dir.join("cwd")).unwrap_or_default().trim().to_owned();
        let want = [
            "exec",
            "--json",
            "--ephemeral",
            "--strict-config",
            "--ignore-user-config",
            "--ignore-rules",
            "-s",
            "workspace-write",
            "-C",
            cwd.as_str(),
            "--skip-git-repo-check",
            "-c",
            "approval_policy=\"never\"",
            "-",
        ];
        assert_eq!(args, want);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chatgpt_run_has_no_key_in_the_shell_or_codex_and_no_sandbox_flag_but_the_profile() {
        let dir = temp("codex-chatgpt");
        assert!(run_codex(&dir, b"chatgpt\ntidy atlas\nsecond line\n").0.success());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        let (env, args) = (read("env"), read("args"));
        assert!(!env.lines().any(|l| l.starts_with("CODEX_API_KEY=") || l.starts_with("tok=")), "no key and no leftover of the shell's: {env}");
        // What the caller had that could sign in another way is dropped here as well.
        for gone in CALLERS {
            assert!(!env.lines().any(|l| l.starts_with(&format!("{gone}="))), "{gone} is dropped: {env}");
        }
        assert!(!env.contains("chatgpt\n") && !env.lines().any(|l| l.contains("=chatgpt")), "the word is not carried into Codex's environment: {env}");
        let cwd = read("cwd").trim().to_owned();
        let want = [
            "exec",
            "--json",
            "--ephemeral",
            "--strict-config",
            "--ignore-user-config",
            "--ignore-rules",
            "-c",
            "default_permissions=\"xn-cell\"",
            "-C",
            cwd.as_str(),
            "--skip-git-repo-check",
            "-c",
            "approval_policy=\"never\"",
            "-",
        ];
        assert_eq!(args.lines().collect::<Vec<_>>(), want, "the profile and not `-s`: a sandbox mode makes Codex ignore the profile");
        assert_eq!(read("stdin"), "tidy atlas\nsecond line\n", "the prompt arrives intact, without the word's line");
        for want in
            ["PATH=/usr/local/libexec/xenonet-codex/bin", "HOME=/home/cell/xn-codex", "CODEX_HOME=/home/cell/xn-codex/.codex", "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_COUNT=3"]
        {
            assert!(env.lines().any(|l| l == want), "{want} is set: {env}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn anything_but_chatgpt_or_a_key_on_the_first_line_exits_64_and_codex_never_starts() {
        for (tag, first) in [
            ("a", &b"tok\nhi\n"[..]),
            ("b", b"Chatgpt\nhi\n"),
            ("c", b"chatgpt \nhi\n"),
            ("d", b"CHATGPT\nhi\n"),
            ("e", b"api\nhi\n"),
            ("f", b"chatgpt-and-more\nhi\n"),
            ("g", b" sk-made-up-codex-key-0123456789\nhi\n"),
            ("h", b"\nchatgpt\n"),
            ("i", b"hi, tidy atlas\n"),
        ] {
            let dir = temp(&format!("codex-first-{tag}"));
            let (status, _) = run_codex(&dir, first);
            assert_eq!(status.code(), Some(64), "{:?}", String::from_utf8_lossy(first));
            assert!(!dir.join("env").exists(), "codex never started: {:?}", String::from_utf8_lossy(first));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_chatgpt_run_is_one_process_exec_d_like_the_keys() {
        let dir = temp("codex-chatgpt-exec");
        let (status, pid) = run_codex(&dir, b"chatgpt\nhi\n");
        assert!(status.success());
        let pids = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
        let (me, parent) = pids.split_once(' ').map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned())).unwrap_or_default();
        assert_eq!((me, parent), (pid.to_string(), std::process::id().to_string()), "codex is the process the wrapper was started as");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The login wrapper's exit status and process id, run with a stand-in for Codex and the
    /// caller's own `OPENAI_API_KEY`, `OPENAI_BASE_URL` and `CODEX_ACCESS_TOKEN`; it is given a stdin that is not read.
    fn run_login(dir: &std::path::Path, word: &str, stdin: &[u8]) -> (std::process::ExitStatus, u32) {
        let codex = fake_codex(dir);
        let script = dir.join("login.sh");
        std::fs::write(&script, login_text(&codex.to_string_lossy())).expect("the wrapper");
        let mut child = Command::new(shell())
            .arg(&script)
            .arg(word)
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("OPENAI_API_KEY", "sk-the-callers-own-key")
            .env("OPENAI_BASE_URL", "https://elsewhere.example")
            .env("CODEX_ACCESS_TOKEN", "the-callers-access-token")
            .env("CODEX_REFRESH_TOKEN_URL_OVERRIDE", "https://elsewhere.example/refresh")
            .env("CODEX_REVOKE_TOKEN_URL_OVERRIDE", "https://elsewhere.example/revoke")
            .env("CODEX_APP_SERVER_LOGIN_CLIENT_ID", "app_other")
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "other")
            .env("HTTPS_PROXY", "http://elsewhere.example:3128")
            .env("http_proxy", "http://elsewhere.example:3128")
            .env("SSL_CERT_FILE", "/tmp/their-ca.pem")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sh");
        let _ = child.stdin.take().expect("stdin").write_all(stdin);
        let pid = child.id();
        (child.wait().expect("exit"), pid)
    }

    #[test]
    fn the_login_wrapper_runs_codex_login_with_fixed_arguments_in_codexs_own_home_and_reads_nothing() {
        let dir = temp("codex-login");
        let (status, pid) = run_login(&dir, "login", b"sk-made-up-codex-key-0123456789\nchatgpt\n");
        assert!(status.success());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        let args = read("args");
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            ["-c", "cli_auth_credentials_store=\"file\"", "-c", "forced_login_method=\"chatgpt\"", "login", "--device-auth"],
            "the arguments are the wrapper's, fixed, and nothing the caller passed is added"
        );
        assert_eq!(read("stdin"), "sk-made-up-codex-key-0123456789\nchatgpt\n", "nothing was read from standard input by the shell: it is all Codex's to read");
        let env = read("env");
        for gone in CALLERS {
            assert!(!env.lines().any(|l| l.starts_with(&format!("{gone}="))), "{gone} is dropped: {env}");
        }
        assert_eq!(env.lines().filter(|l| l.starts_with("PATH=")).collect::<Vec<_>>(), ["PATH=/usr/local/libexec/xenonet-codex/bin"]);
        for want in ["HOME=/home/cell/xn-codex", "CODEX_HOME=/home/cell/xn-codex/.codex", "GIT_CONFIG_GLOBAL=/dev/null", "XDG_CONFIG_HOME=/etc/xenonet-cell/xdg"] {
            assert!(env.lines().any(|l| l == want), "{want} is set: {env}");
        }
        let pids = read("pids");
        let (me, parent) = pids.split_once(' ').map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned())).unwrap_or_default();
        assert_eq!((me, parent), (pid.to_string(), std::process::id().to_string()), "codex is the process the wrapper was started as");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn logout_revokes_with_codexs_warnings_shown_and_any_other_word_never_starts_codex() {
        let dir = temp("codex-logout");
        assert!(run_login(&dir, "logout", b"").0.success());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        assert_eq!(read("args").lines().collect::<Vec<_>>(), ["-c", "cli_auth_credentials_store=\"file\"", "-c", "forced_login_method=\"chatgpt\"", "logout"]);
        assert!(read("env").lines().any(|l| l == "RUST_LOG=codex_login=warn"), "a failed revoke is only a warning, so it is made visible: {}", read("env"));
        let _ = std::fs::remove_dir_all(dir);
        for (tag, word) in [("none", ""), ("other", "status"), ("flag", "--help"), ("both", "login logout")] {
            let dir = temp(&format!("codex-login-{tag}"));
            assert_eq!(run_login(&dir, word, b"").0.code(), Some(64), "{word:?}");
            assert!(!dir.join("env").exists(), "codex never started for {word:?}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn the_login_text_is_not_the_run_wrapper_and_holds_no_key_no_prompt_and_no_read() {
        let t = login_text("/usr/local/libexec/xenonet-codex/codex");
        assert!(t.starts_with("#!/bin/sh\n") && t.contains("ulimit -c 0"), "{t}");
        assert!(t.contains("exec '/usr/local/libexec/xenonet-codex/codex' '-c'") && t.contains("'login' '--device-auth'") && t.contains("'logout'"), "{t}");
        assert!(!t.contains("read ") && !t.contains("CODEX_API_KEY=\"") && !t.contains("$tok") && !t.contains("<<"), "{t}");
        assert_ne!(t, codex_text("/usr/local/libexec/xenonet-codex/codex"));
        assert_ne!(CODEX_LOGIN_PATH, CODEX_WRAPPER_PATH);
        assert!(CODEX_LOGIN_PATH.starts_with("/usr/local/libexec/"), "root-owned, in a folder of root's");
    }

    #[test]
    fn no_shell_that_read_the_key_outlives_the_hand_over_to_codex() {
        let dir = temp("codex-exec");
        let (status, pid) = run_codex(&dir, b"sk-made-up-codex-key-0123456789\nhi\n");
        assert!(status.success());
        let pids = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
        let (me, parent) = pids.split_once(' ').map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned())).unwrap_or_default();
        assert_eq!(me, pid.to_string(), "codex is the process the wrapper was started as: it was exec'd, not run under a shell that kept the key");
        assert_eq!(parent, std::process::id().to_string());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_no_key_line_codex_never_starts() {
        let dir = temp("codex-empty");
        assert!(!run_codex(&dir, b"").0.success());
        assert!(!run_codex(&dir, b"\nprompt only\n").0.success(), "an empty first line is no key");
        assert!(!dir.join("env").exists(), "codex never started");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_codex_text_has_no_descriptor_no_here_document_and_exports_no_key() {
        let t = codex_text("/usr/local/libexec/xenonet-codex/codex");
        assert!(t.starts_with("#!/bin/sh\n") && t.contains("ulimit -c 0"), "{t}");
        assert!(t.contains("exec '/usr/local/libexec/xenonet-codex/codex'"), "{t}");
        assert!(t.contains("CODEX_API_KEY=\"$tok\" exec "), "the assignment is for the exec'd process alone: {t}");
        assert!(!t.contains("<<") && !t.contains("exec 3") && !t.contains("/dev/fd") && !t.contains("export tok") && !t.contains("export CODEX_API_KEY"), "{t}");
        assert!(t.contains("chatgpt)") && t.contains("sk-*)") && t.contains("exit 64"), "the first line is the word chatgpt or a key, and nothing else: {t}");
        assert!(t.matches("sk-").count() == 1, "the prefix is named once, in the case that tells a key from the word: {t}");
        assert!(!t.contains("--trust") && !t.contains("--add-dir") && !t.contains("--dangerously") && !t.contains("--oss"), "{t}");
        // It is not Claude Code's wrapper, and does not name Claude Code's sign-in.
        assert!(!t.contains("CLAUDE") && t != text("/usr/local/libexec/xenonet-codex/codex"));
    }
}
