//! Claude Code's own sandbox, driven by XenoNet: one settings file per run
//! (passed with --settings, with the user's, the project's and the local
//! settings left out), and one MCP configuration with XenoNet's server
//! alone. The sandbox wraps shell commands only, so the same file carries
//! the permission rules that hold the file and web tools.
//!
//! Keys, which Claude Code 2.1.357 knows (it passes over one it doesn't
//! without a word; tests/contract.rs holds them to its own answer):
//! sandbox.enabled,
//! sandbox.failIfUnavailable, sandbox.allowUnsandboxedCommands,
//! sandbox.autoAllowBashIfSandboxed, sandbox.credentials.envVars (deny: the
//! variable is unset for sandboxed commands; CLAUDE_CODE_SUBPROCESS_ENV_SCRUB
//! is not used, since it also strips the environment of hooks and MCP
//! servers),
//! sandbox.filesystem.{allowWrite,denyRead,allowRead},
//! sandbox.network.{allowedDomains,strictAllowlist,allowUnixSockets (macOS
//! only), allowAllUnixSockets},
//! permissions.{blockReadsOutsideWorkingDirectories,
//! blockWritesOutsideWorkingDirectories,allow,deny}.

use serde_json::{json, Map, Value};
use xenonet_adapter::apps::app;
use xenonet_adapter::delivery::{CellSettingsPlan, CellWays, Plan, SandboxFiles, SandboxWays};

pub fn ways() -> SandboxWays {
    // Claude Code's sandbox lets a command write anywhere in its temp folder,
    // `/tmp/claude-<uid>` unless CLAUDE_CODE_TMPDIR names another, which
    // every session of the user shares (2.1.327).
    SandboxWays {
        unavailable,
        files: Some(files),
        words,
        turn,
        reads_whole_disk: false,
        temp_var: Some("CLAUDE_CODE_TMPDIR"),
        cell: Some(CellWays {
            settings: cell_settings,
            toml: false,
            requirements: None,
            signed_out: crate::signed_out,
            sign_in_target: "XenoNet/Claude Code runs",
            sign_in_how: "Run `xenonet runs sign-in` (`claude setup-token` makes one), then start again.",
        }),
    }
}

/// Native Windows has no sandbox in Claude Code: it runs commands
/// unsandboxed there, so a start that asks for one isn't made. Under WSL2
/// it is Linux, which has one.
fn unavailable(_: &Plan<'_>, windows: bool) -> Option<String> {
    windows.then(|| "Claude Code has no sandbox on native Windows (it would run every command unsandboxed): run it under WSL2 for a sandboxed start".to_string())
}

fn words(p: &Plan<'_>) -> String {
    let net = if p.domains.is_empty() { "no network".to_string() } else { format!("the network only at {}", p.domains.join(", ")) };
    // Said to the run as well as the person: a hidden file reads as empty or
    // refused, and `git diff` of the whole tree stops at a tracked one.
    let secrets = if p.guarded {
        " Files that hold secrets by habit (.env and .env.*, .envrc, .npmrc, .pypirc) are hidden from it, so git can't compare or add a tracked one: name the files to diff, add and commit."
    } else {
        ""
    };
    format!("It runs in Claude Code's sandbox: its commands write only in {}, read none of the home folder but that folder, and reach {net}.{secrets}", p.folder)
}

/// A turn of a sandboxed run loads XenoNet's settings and servers and none
/// of the repo's, which on a guest is someone else's content, and whose
/// hooks and servers would run outside the sandbox: the settings file the
/// turn had is replaced by the run's, and the user's, the project's and the
/// local settings and every other MCP server are left out.
///
/// `--disable-slash-commands` leaves out the folder's skills and commands
/// too (checked on 2.1.357: no skill and no slash command loads, and the
/// settings' hooks and the MCP server still do). Its agents loaded all the
/// same on 2.1.327 and no longer do on 2.1.357; the walk of `.claude` stays,
/// for the older ones. `--safe-mode` would leave all of it out but
/// XenoNet's own hooks and server with it, and `--bare` takes no OAuth
/// sign-in.
///
/// A run that isn't the person's own never takes a permission mode from the
/// session it resumes or copies: Claude Code keeps one in the transcript
/// (a `permission-mode` entry, as of 2.1.327), and `default` asks for every
/// edit, which the delegation's rules answer. 2.1.357 lists that mode as
/// `manual`, and still takes `default` and calls it that itself.
fn turn(f: &SandboxFiles<'_>, args: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--settings" || (f.not_own && a == "--permission-mode") {
            it.next();
        } else if !(f.not_own && a.starts_with("--permission-mode=")) {
            out.push(a);
        }
    }
    out.extend(["--settings", f.settings, "--setting-sources=", "--strict-mcp-config", "--mcp-config", f.mcp, "--disable-slash-commands"].map(str::to_string));
    if f.not_own {
        out.extend(["--permission-mode", "default"].map(str::to_string));
    }
    out
}

/// The paths a command of a run may not write: inside its folder, any
/// `.claude` (commands, agents, skills, settings, plugins), the servers
/// file, git's hooks and config, which Claude Code's sandbox protects some
/// of by itself, and this names whatever its list; and the temp folder
/// every Claude Code session of the user shares (`/tmp/claude-<uid>`),
/// which the sandbox lets a command write. The run is told of a temp
/// folder of its own (CLAUDE_CODE_TMPDIR); if a Claude Code ignored it, its
/// commands would have no temp folder rather than the shared one.
///
/// Every pattern is a full path: Claude Code's sandbox on macOS ignores one
/// that isn't (`**/.claude` let a command make `deep/.claude`, 2.1.327), and
/// a folder's path covers all under it. `<folder>/**/x` matches at the top
/// of the folder too. No folder or file named `.git` can be made under it
/// (`<folder>/*/**/.git`), since a nested repository's config and hooks
/// run when git runs there. The folder's own `.git` stays writable, when it
/// is a folder, but for what git runs or follows: hooks, config,
/// submodules' repositories, alternates and the files that point git
/// elsewhere. When it is a file (a linked worktree's) or there is none, it
/// can't be written, and nor can a `HEAD` at the top, which would make git
/// take the folder itself for a repository. Codex's and Grok Build's own
/// project settings are denied too, since a session of theirs started there
/// later would load them outside any sandbox.
fn deny_write(folder: &str) -> Vec<String> {
    let git_is_folder = std::fs::symlink_metadata(format!("{}/.git", folder.trim_end_matches('/'))).is_ok_and(|m| m.is_dir());
    deny_write_for(folder, git_is_folder)
}

/// `deny_write` where whether `.git` is a folder is told, not looked for:
/// a run in a cell has its folder on another machine, and what is known of
/// it is the staged copy.
fn deny_write_for(folder: &str, git_is_folder: bool) -> Vec<String> {
    let f = folder.trim_end_matches('/');
    let mut v: Vec<String> = [
        ".claude",
        "**/.claude",
        "**/.mcp.json",
        "**/.claude.json",
        "**/.codex",
        "**/.grok",
        "HEAD",
        ".git/hooks",
        ".git/config",
        ".git/modules",
        ".git/commondir",
        ".git/config.worktree",
        ".git/worktrees",
        ".git/objects/info/alternates",
        ".git/objects/info/http-alternates",
        "*/**/.git",
    ]
    .iter()
    .map(|p| format!("{f}/{p}"))
    .collect();
    if !git_is_folder {
        v.push(format!("{f}/.git"));
    }
    v.extend(SHARED_TEMP.map(str::to_string));
    v
}

/// The temp folder every Claude Code session of the user shares
/// (`/tmp/claude-<uid>`, by its real path too on macOS).
const SHARED_TEMP: [&str; 2] = ["/tmp/claude-*", "/private/tmp/claude-*"];

/// The temp folders XenoNet gives sandboxed runs, each its own: a run reads
/// its own and no other run's.
const RUN_TEMPS: [&str; 2] = ["/tmp/xenonet-run-*", "/private/tmp/xenonet-run-*"];

fn deny_read(home: &str) -> Vec<String> {
    std::iter::once(home).chain(SHARED_TEMP).chain(RUN_TEMPS).map(str::to_string).collect()
}

fn allow_read(p: &Plan<'_>) -> Vec<String> {
    std::iter::once(p.folder).chain(p.temp).chain(p.reads.iter().map(String::as_str)).map(str::to_string).collect()
}

/// The settings file of one run in a cell: Claude Code's own sandbox as the
/// inner wall, the cell as the outer. Not `files()`: no hooks of XenoNet's
/// (nothing in a cell reaches XenoNet) and no servers, and every path is the
/// cell's own. Nothing in a cell can answer a question, so what the sandbox
/// holds runs without asking (`autoAllowBashIfSandboxed`) and the run is
/// started in `acceptEdits`; whatever else would ask is denied and listed in
/// the run's outcome. The same paths as a vendor run are held from writing,
/// by the sandbox for commands and by `Edit` and `Write` rules for the file
/// tools, which the sandbox does not cover.
pub fn cell_settings(p: &CellSettingsPlan<'_>) -> Value {
    // The run's home holds Claude Code's own config, which it loads outside
    // the sandbox. A command sees the home as an empty tmpfs (denyRead puts
    // one over it), and Claude Code 2.1.332 leaves that tmpfs writable
    // whatever denyWrite says (`/**` too), so a command's write there is lost
    // with the command: the live test checks the real home stays untouched.
    // The rule holds the file tools, whose Edit and Write rules are below.
    let mut deny_write = deny_write_for(p.folder, p.git_is_folder);
    deny_write.push(p.home.to_string());
    let mut allow: Vec<Value> = p.domains.iter().map(|d| json!(format!("WebFetch(domain:{d})"))).collect();
    allow.sort_by_key(Value::to_string);
    let mut deny: Vec<Value> = vec![json!("WebSearch")];
    if p.domains.is_empty() {
        deny.push(json!("WebFetch"));
    }
    // A rule names an absolute path with a second slash.
    // The file tools' rules name a folder's contents with `/**`, which the
    // bare name does not: both are given for a folder (or what may be one).
    let folder_like = |path: &str| {
        path.rsplit('/')
            .next()
            .is_some_and(|last| matches!(last, ".claude" | ".codex" | ".grok" | ".git" | "hooks" | "modules" | "worktrees") || last.starts_with("claude-") || path == p.home)
    };
    for tool in ["Edit", "Write"] {
        for path in &deny_write {
            deny.push(json!(format!("{tool}(/{path})")));
            if folder_like(path) {
                deny.push(json!(format!("{tool}(/{path}/**)")));
            }
        }
    }
    json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": true,
            // Claude Code puts its own messaging token in the environment of
            // the commands it runs (seen live: the command's shell holds it),
            // beside the sign-in, so both are unset for a command.
            "credentials": { "envVars": [{ "name": crate::SIGN_IN_VARIABLE, "mode": "deny" }, { "name": "CLAUDE_CODE_MESSAGING_TOKEN", "mode": "deny" }] },
            "filesystem": { "allowWrite": [p.folder], "denyWrite": deny_write, "denyRead": [p.home], "allowRead": [p.folder, p.temp] },
            "network": { "allowedDomains": p.domains, "strictAllowlist": true, "allowUnixSockets": [], "allowAllUnixSockets": false },
        },
        "permissions": { "blockReadsOutsideWorkingDirectories": true, "blockWritesOutsideWorkingDirectories": true, "allow": allow, "deny": deny },
        "hooks": {},
    })
}

/// The settings file and the MCP configuration of one run.
fn files(p: &Plan<'_>, listen: Option<&Value>, server: &str) -> (Value, Value) {
    let mut allow: Vec<Value> = p.domains.iter().map(|d| json!(format!("WebFetch(domain:{d})"))).collect();
    allow.sort_by_key(Value::to_string);
    // The web tools aren't sandboxed: with no domain given they are denied
    // outright, and with some, a fetch of any other asks, which no delegation
    // answers.
    let mut deny: Vec<Value> = vec![json!("WebSearch")];
    if p.domains.is_empty() {
        deny.push(json!("WebFetch"));
    }
    let mut deny_write = deny_write(p.folder);
    let (mut deny_read, mut allow_read) = (deny_read(p.home), allow_read(p));
    if p.guarded {
        // A run for others can pass on what it reads, and its folder is
        // where a project keeps its tokens: those files are held back as a
        // cell's copy leaves them out. The narrower denial wins over the
        // folder's allowRead (sandbox-runtime 0.0.84), and the file tools,
        // which the sandbox doesn't cover, get a rule each.
        for path in xenonet_adapter::secrets::deny_paths(p.folder) {
            deny.push(json!(format!("Read(/{path})")));
            deny_read.push(path);
        }
        // The templates a project tracks hold no values, and git diff would
        // stop at a hidden one: a command may read them.
        allow_read.extend(xenonet_adapter::secrets::template_paths(p.folder));
        // The file tools aren't the sandbox's: they get rules of their own.
        // What the sandbox holds back from commands is held from the file tools too (git's hooks,
        // config, modules and worktrees, which a new folder there would otherwise get through).
        for path in &deny_write {
            let folder_like = path.rsplit('/').next().is_some_and(|last| matches!(last, ".claude" | ".codex" | ".grok" | ".git" | "hooks" | "modules" | "worktrees"));
            for tool in ["Edit", "Write"] {
                deny.push(json!(format!("{tool}(/{path})")));
                if folder_like {
                    deny.push(json!(format!("{tool}(/{path}/**)")));
                }
            }
        }
        let github = std::fs::symlink_metadata(format!("{}/.github", p.folder.trim_end_matches('/'))).is_ok();
        for path in xenonet_adapter::instructions::deny_paths(p.folder, github) {
            for tool in ["Edit", "Write"] {
                deny.push(json!(format!("{tool}(/{path})")));
                if xenonet_adapter::instructions::deny_is_folder(&path) {
                    deny.push(json!(format!("{tool}(/{path}/**)")));
                }
            }
            deny_write.push(path);
        }
        // What an instruction file imports can't be written either.
        for path in p.imports {
            for tool in ["Edit", "Write"] {
                deny.push(json!(format!("{tool}(/{path})")));
            }
            deny_write.push(path.clone());
        }
    }
    let mut settings = json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            // A sandboxed command still asks, as any other does: the person,
            // or the delegation's rules, decide each one.
            "autoAllowBashIfSandboxed": false,
            // The sign-in is in the run's environment for Claude Code
            // itself; a command it runs doesn't get it.
            "credentials": { "envVars": [{ "name": crate::SIGN_IN_VARIABLE, "mode": "deny" }] },
            // What Claude Code loads later, outside the sandbox (its own
            // folder, the servers file, git's hooks and config), can't be
            // written by a command of this run: denyWrite wins over the
            // folder's allowWrite for what it names (2.1.327).
            // Nor can one read the home folder, the temp folder other
            // sessions share or other runs' own: only the run's folder and
            // its own temp folder.
            "filesystem": { "allowWrite": [p.folder], "denyWrite": deny_write, "denyRead": deny_read, "allowRead": allow_read },
            // No Unix socket (the SSH agent's, Docker's): on macOS none is
            // allowed by path, and on Linux the seccomp filter that blocks
            // them is not switched off.
            "network": { "allowedDomains": p.domains, "strictAllowlist": true, "allowUnixSockets": [], "allowAllUnixSockets": false },
        },
        "permissions": { "blockReadsOutsideWorkingDirectories": true, "blockWritesOutsideWorkingDirectories": true, "allow": allow, "deny": deny },
        "hooks": Value::Object(Map::new()),
    });
    // XenoNet's hooks, which the settings left out would have brought, and
    // the one that has the session listen after each turn.
    let session_start = json!({ "type": "command", "command": format!("XENONET_PORT={} {} hook claude", p.port, xenonet_adapter::connect::quote(p.bin)), "timeout": 10 });
    let ours = app("claude").map(|a| crate::connect::hook_entries(a, &format!("http://127.0.0.1:{}/api/hook/claude", p.port), &session_start));
    for source in [ours.as_ref(), listen.and_then(|l| l.get("hooks"))].into_iter().flatten() {
        for (event, groups) in source.as_object().into_iter().flatten() {
            // An event's groups: a list, or the one group connect's set has.
            let add: Vec<Value> = groups.as_array().cloned().unwrap_or_else(|| vec![groups.clone()]);
            if let Some(list) = settings["hooks"].as_object_mut().map(|h| h.entry(event.clone()).or_insert_with(|| json!([]))).and_then(Value::as_array_mut) {
                list.extend(add);
            }
        }
    }
    if let Some(env) = listen.and_then(|l| l.get("env")) {
        settings["env"] = env.clone();
    }
    let mcp = json!({ "mcpServers": { server: { "type": "stdio", "command": p.bin, "args": ["mcp"], "env": { "XENONET_PORT": p.port } } } });
    (settings, mcp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(domains: &[String]) -> Plan<'_> {
        Plan {
            folder: "/home/me/atlas",
            home: "/home/me",
            domains,
            port: "47840",
            bin: "/usr/bin/xenonet",
            temp: Some("/tmp/xenonet-run-r1"),
            reads: &[],
            guarded: false,
            imports: &[],
        }
    }

    #[test]
    fn the_settings_hold_the_run_to_its_folder_and_its_domains() {
        let domains = vec!["github.com".to_string()];
        let (s, mcp) =
            files(&plan(&domains), Some(&json!({ "env": { "CAP": "100" }, "hooks": { "Stop": [{ "hooks": [{ "type": "http", "url": "http://x/listen" }] }] } })), "xenonet");
        assert_eq!((&s["sandbox"]["enabled"], &s["sandbox"]["failIfUnavailable"], &s["sandbox"]["allowUnsandboxedCommands"]), (&json!(true), &json!(true), &json!(false)));
        assert_eq!(s["sandbox"]["filesystem"]["allowWrite"], json!(["/home/me/atlas"]));
        assert_eq!(
            s["sandbox"]["filesystem"]["denyRead"],
            json!(["/home/me", "/tmp/claude-*", "/private/tmp/claude-*", "/tmp/xenonet-run-*", "/private/tmp/xenonet-run-*"]),
            "nor the temp folder every session shares, nor other runs' own"
        );
        assert_eq!(s["sandbox"]["filesystem"]["allowRead"], json!(["/home/me/atlas", "/tmp/xenonet-run-r1"]), "but its folder and its own temp folder");
        assert_eq!(s["sandbox"]["network"]["allowedDomains"], json!(["github.com"]));
        assert_eq!((&s["sandbox"]["network"]["allowUnixSockets"], &s["sandbox"]["network"]["allowAllUnixSockets"]), (&json!([]), &json!(false)), "no Unix socket: {s}");
        assert_eq!(s["permissions"]["allow"], json!(["WebFetch(domain:github.com)"]));
        assert_eq!(s["permissions"]["deny"], json!(["WebSearch"]));
        assert!(s["hooks"]["Stop"].as_array().unwrap().len() >= 2, "its own hook for Stop and the listening one");
        assert_eq!(s["env"], json!({ "CAP": "100" }), "and what the listening one needs");
        assert!(s["hooks"]["PreToolUse"].is_array(), "the hooks that put the run on the map: {s}");
        assert_eq!(mcp["mcpServers"]["xenonet"]["env"], json!({ "XENONET_PORT": "47840" }));
        let (none, _) = files(&plan(&[]), None, "xenonet");
        assert_eq!(none.get("env"), None);
        assert_eq!(none["permissions"]["deny"], json!(["WebSearch", "WebFetch"]));
        assert_eq!(none["sandbox"]["network"]["allowedDomains"], json!([]));
    }

    #[test]
    fn a_command_in_the_sandbox_cannot_read_the_sign_in_and_bash_is_not_allowed_unasked() {
        let (s, _) = files(&plan(&[]), None, "xenonet");
        // The variable the app's runs sign in with, as its adapter names it.
        let app = app("claude").expect("claude is an app");
        let variable = xenonet_adapter::Platform::delivery(&crate::Adapter(app)).and_then(|w| w.sign_in).map(|s| s.variable).expect("claude's runs sign in");
        assert_eq!(variable, "CLAUDE_CODE_OAUTH_TOKEN");
        assert_eq!(s["sandbox"]["credentials"]["envVars"], json!([{ "name": variable, "mode": "deny" }]), "{s}");
        // Without this, a sandboxed Bash runs without a question.
        assert_eq!(s["sandbox"]["autoAllowBashIfSandboxed"], json!(false), "{s}");
    }

    #[test]
    fn a_turn_swaps_the_listening_settings_for_the_runs_and_leaves_the_repos_out() {
        let p = plan(&[]);
        let f = SandboxFiles { plan: p, settings: "/s/a.json", mcp: "/s/m.json", server: "xenonet", not_own: false };
        let args = turn(&f, ["-p", "--resume", "x", "--settings", "/s/listen.json", "--permission-prompt-tool", "t"].map(str::to_string).to_vec());
        assert_eq!(
            args,
            [
                "-p",
                "--resume",
                "x",
                "--permission-prompt-tool",
                "t",
                "--settings",
                "/s/a.json",
                "--setting-sources=",
                "--strict-mcp-config",
                "--mcp-config",
                "/s/m.json",
                "--disable-slash-commands"
            ],
            "skills and commands of the folder aren't loaded, and a person's own run keeps the mode it has"
        );
    }

    #[test]
    fn a_turn_of_a_run_that_is_not_the_persons_own_never_takes_a_permission_mode_from_the_session() {
        let f = SandboxFiles { plan: plan(&[]), settings: "/s/a.json", mcp: "/s/m.json", server: "xenonet", not_own: true };
        for given in [
            vec!["-p", "--resume", "x"],
            vec!["-p", "--resume", "x", "--permission-mode", "acceptEdits"],
            vec!["-p", "--fork-session", "--permission-mode=bypassPermissions", "--resume", "x"],
        ] {
            let args = turn(&f, given.iter().map(ToString::to_string).collect());
            let at: Vec<usize> = args.iter().enumerate().filter(|(_, a)| a.starts_with("--permission-mode")).map(|(i, _)| i).collect();
            assert_eq!(at.len(), 1, "one mode, the default: {args:?}");
            assert_eq!(args[at[0]], "--permission-mode");
            assert_eq!(args[at[0] + 1], "default", "{args:?}");
            assert!(!args.iter().any(|a| a == "acceptEdits" || a.contains("bypassPermissions")), "{args:?}");
        }
    }

    #[test]
    fn a_command_in_the_sandbox_cannot_write_what_claude_code_loads_later() {
        let (s, _) = files(&plan(&[]), None, "xenonet");
        let deny: Vec<&str> = s["sandbox"]["filesystem"]["denyWrite"].as_array().expect("denyWrite is set").iter().filter_map(Value::as_str).collect();
        for want in [
            "/home/me/atlas/.claude",
            "/home/me/atlas/**/.claude",
            "/home/me/atlas/**/.mcp.json",
            "/home/me/atlas/**/.claude.json",
            "/home/me/atlas/.git/hooks",
            "/home/me/atlas/.git/config",
            "/home/me/atlas/.git/modules",
            "/home/me/atlas/.git/commondir",
            "/home/me/atlas/.git/config.worktree",
            "/home/me/atlas/.git/worktrees",
            "/home/me/atlas/*/**/.git",
            "/home/me/atlas/HEAD",
            "/home/me/atlas/**/.codex",
            "/home/me/atlas/**/.grok",
            "/home/me/atlas/.git/objects/info/alternates",
            "/tmp/claude-*",
            "/private/tmp/claude-*",
        ] {
            assert!(deny.contains(&want), "{want} is denied: {deny:?}");
        }
        // Claude Code's sandbox on macOS ignores a pattern that isn't a full
        // path (seen on 2.1.327: `**/.claude` let `deep/.claude` be made).
        assert!(deny.iter().all(|d| d.starts_with('/')), "every pattern is a full path: {deny:?}");
        // The folder stays writable: denyWrite wins over allowWrite for what it names only.
        assert_eq!(s["sandbox"]["filesystem"]["allowWrite"], json!(["/home/me/atlas"]));
    }

    #[test]
    fn a_guarded_run_s_file_tools_cannot_write_git_s_hooks_config_modules_and_worktrees_either() {
        let guarded = Plan { guarded: true, ..plan(&[]) };
        let (s, _) = files(&guarded, None, "xenonet");
        let rules: Vec<&str> = s["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for name in ["hooks", "config", "modules", "worktrees", "commondir", "config.worktree"] {
            for tool in ["Edit", "Write"] {
                assert!(rules.contains(&format!("{tool}(//home/me/atlas/.git/{name})").as_str()), "{tool} of .git/{name} is denied: {rules:?}");
            }
        }
        for name in ["hooks", "modules", "worktrees"] {
            assert!(rules.contains(&format!("Write(//home/me/atlas/.git/{name}/**)").as_str()), "what is under .git/{name} too: {rules:?}");
        }
        let (plain, _) = files(&plan(&[]), None, "xenonet");
        assert!(!plain["permissions"]["deny"].to_string().contains(".git/modules"), "a person's own run is not held");
    }

    #[test]
    fn a_run_for_others_or_a_marked_sessions_turn_cannot_write_agent_instruction_files_and_a_persons_own_can() {
        let imported = ["/home/me/atlas/docs/rules.md".to_string()];
        let guarded = Plan { guarded: true, imports: &imported, ..plan(&[]) };
        let (s, _) = files(&guarded, None, "xenonet");
        let deny: Vec<&str> = s["sandbox"]["filesystem"]["denyWrite"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let rules: Vec<&str> = s["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(deny.contains(&"/home/me/atlas/docs/rules.md") && rules.contains(&"Edit(//home/me/atlas/docs/rules.md)"), "an imported file is held back: {deny:?}");
        for name in [
            "CLAUDE.md",
            "CLAUDE.local.md",
            "AGENTS.md",
            "AGENTS.override.md",
            "GEMINI.md",
            ".cursorrules",
            ".windsurfrules",
            ".clinerules",
            ".cursor",
            ".agents",
            ".gemini",
            ".windsurf",
            ".zed",
        ] {
            let path = format!("/home/me/atlas/**/{name}");
            assert!(deny.contains(&path.as_str()), "{path} is denied to commands: {deny:?}");
            for tool in ["Edit", "Write"] {
                assert!(rules.contains(&format!("{tool}(//home/me/atlas/**/{name})").as_str()), "{tool} of {name} is denied: {rules:?}");
            }
        }
        assert!(deny.contains(&"/home/me/atlas/.github/copilot-instructions.md") && deny.contains(&"/home/me/atlas/.github/prompts"));
        assert!(deny.contains(&"/home/me/atlas/.github"), ".github is denied itself when it doesn't exist: {deny:?}");
        assert!(rules.contains(&"Edit(//home/me/atlas/**/.cursor/**)"), "{rules:?}");
        assert!(deny.iter().all(|d| d.starts_with('/')), "every pattern is a full path: {deny:?}");
        // The person's own run keeps writing them.
        let (own, _) = files(&plan(&[]), None, "xenonet");
        let text = own.to_string();
        assert!(!text.contains("CLAUDE.md") && !text.contains("AGENTS.md") && !text.contains("copilot-instructions"), "{text}");
    }

    #[test]
    fn a_run_for_others_cannot_read_the_projects_secrets_and_a_persons_own_can() {
        let guarded = Plan { guarded: true, ..plan(&[]) };
        let (s, _) = files(&guarded, None, "xenonet");
        let deny: Vec<&str> = s["sandbox"]["filesystem"]["denyRead"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let rules: Vec<&str> = s["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for name in [".env", ".env.*", ".envrc", ".npmrc", ".pypirc"] {
            assert!(deny.contains(&format!("/home/me/atlas/**/{name}").as_str()), "{name} is denied to commands: {deny:?}");
            assert!(rules.contains(&format!("Read(//home/me/atlas/**/{name})").as_str()), "and to the file tools: {rules:?}");
        }
        let allow: Vec<&str> = s["sandbox"]["filesystem"]["allowRead"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(allow.contains(&"/home/me/atlas/**/.env.example"), "a template is not a secret: {allow:?}");
        assert!(deny.contains(&"/home/me"), "the home folder still is: {deny:?}");
        assert!(words(&guarded).contains("hidden from it"), "and the run is told: {}", words(&guarded));
        let (own, _) = files(&plan(&[]), None, "xenonet");
        assert!(!own.to_string().contains(".env") && !words(&plan(&[])).contains("hidden"), "a person's own run reads them: {own}");
    }

    #[test]
    fn a_git_file_or_none_cannot_be_written_and_a_git_folder_stays_writable() {
        let d = std::env::temp_dir().join(format!("xenonet-cc-gitfile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (wt, repo, none) = (d.join("wt"), d.join("repo"), d.join("none"));
        for f in [&wt, &repo, &none] {
            std::fs::create_dir_all(f).unwrap();
        }
        std::fs::write(wt.join(".git"), "gitdir: /elsewhere/.git/worktrees/wt\n").unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let denies = |f: &std::path::Path| {
            let f = f.to_string_lossy().into_owned();
            deny_write(&f).contains(&format!("{f}/.git"))
        };
        assert!(denies(&wt), "a linked worktree's .git file");
        assert!(denies(&none), "a folder with no .git yet");
        assert!(!denies(&repo), "a .git folder stays writable, so a run can commit");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn native_windows_has_no_sandbox_to_ask_for() {
        assert!(unavailable(&plan(&[]), true).is_some_and(|w| w.contains("WSL2")));
        assert!(unavailable(&plan(&[]), false).is_none());
    }

    fn cell_plan(domains: &[String], git_is_folder: bool) -> CellSettingsPlan<'_> {
        CellSettingsPlan { folder: "/tmp/xn-in/atlas", home: "/tmp/xn-home", temp: "/tmp/xn-tmp", domains, git_is_folder, path: "/usr/local/bin:/usr/bin:/bin", chatgpt: false }
    }

    #[test]
    fn a_cells_settings_have_the_sandbox_on_with_guest_paths_no_hooks_and_no_servers() {
        let s = cell_settings(&cell_plan(&[], true));
        assert_eq!((&s["sandbox"]["enabled"], &s["sandbox"]["failIfUnavailable"], &s["sandbox"]["allowUnsandboxedCommands"]), (&json!(true), &json!(true), &json!(false)), "{s}");
        assert_eq!(s["sandbox"]["autoAllowBashIfSandboxed"], json!(true), "nothing in a cell can answer a question, so what the sandbox holds runs: {s}");
        assert_eq!(s["sandbox"]["filesystem"]["allowWrite"], json!(["/tmp/xn-in/atlas"]));
        assert_eq!(s["sandbox"]["filesystem"]["allowRead"], json!(["/tmp/xn-in/atlas", "/tmp/xn-tmp"]));
        assert_eq!(s["sandbox"]["filesystem"]["denyRead"], json!(["/tmp/xn-home"]), "the run's home, which holds Claude Code's own files, is not for its commands");
        assert_eq!(s["hooks"], json!({}), "a hook of XenoNet's would have nothing to reach in a cell: {s}");
        assert!(s.get("mcpServers").is_none() && s.get("enableAllProjectMcpServers").is_none(), "{s}");
        assert_eq!(
            s["sandbox"]["credentials"]["envVars"],
            json!([{ "name": "CLAUDE_CODE_OAUTH_TOKEN", "mode": "deny" }, { "name": "CLAUDE_CODE_MESSAGING_TOKEN", "mode": "deny" }]),
            "{s}"
        );
        assert_eq!(s["sandbox"]["network"]["allowedDomains"], json!([]));
        assert_eq!(
            s["permissions"]["deny"].as_array().map(|d| d.iter().filter(|x| *x == "WebSearch" || *x == "WebFetch").count()),
            Some(2),
            "the web tools are denied outright with no domain: {s}"
        );
        let text = s.to_string();
        assert!(!text.contains("/Users/") && !text.contains("/home/nova"), "guest paths only: {text}");
    }

    #[test]
    fn a_cells_settings_deny_the_vendor_runs_paths_from_the_guest_folder_and_the_same_for_edit_and_write() {
        let s = cell_settings(&cell_plan(&[], true));
        let deny: Vec<String> = s["sandbox"]["filesystem"]["denyWrite"].as_array().expect("denyWrite").iter().filter_map(|d| d.as_str().map(str::to_string)).collect();
        let mut want = deny_write_for("/tmp/xn-in/atlas", true);
        want.push("/tmp/xn-home".to_string());
        assert_eq!(deny, want, "the folder's paths, and the run's home, where Claude Code keeps its own config");
        assert!(deny.iter().all(|d| d.starts_with('/')), "every pattern is a full path: {deny:?}");
        for want in ["/tmp/xn-in/atlas/.claude", "/tmp/xn-in/atlas/**/.mcp.json", "/tmp/xn-in/atlas/.git/hooks", "/tmp/xn-in/atlas/.git/config", "/tmp/xn-in/atlas/*/**/.git"] {
            assert!(deny.iter().any(|d| d == want), "{want}: {deny:?}");
        }
        let rules: Vec<&str> = s["permissions"]["deny"].as_array().expect("deny").iter().filter_map(Value::as_str).collect();
        for path in &deny {
            for tool in ["Edit", "Write"] {
                let rule = format!("{tool}(/{path})");
                assert!(rules.contains(&rule.as_str()), "{rule} is a rule, so the file tools hold what the sandbox holds for commands: {rules:?}");
            }
        }
        // A folder's rule names what is under it too, beside the folder itself.
        for folder in [
            "/tmp/xn-in/atlas/.claude",
            "/tmp/xn-in/atlas/**/.claude",
            "/tmp/xn-in/atlas/**/.codex",
            "/tmp/xn-in/atlas/**/.grok",
            "/tmp/xn-in/atlas/.git/hooks",
            "/tmp/xn-in/atlas/.git/modules",
            "/tmp/xn-in/atlas/.git/worktrees",
            "/tmp/xn-in/atlas/*/**/.git",
            "/tmp/xn-home",
        ] {
            for tool in ["Edit", "Write"] {
                for rule in [format!("{tool}(/{folder})"), format!("{tool}(/{folder}/**)")] {
                    assert!(rules.contains(&rule.as_str()), "{rule}: {rules:?}");
                }
            }
        }
        for file in ["/tmp/xn-in/atlas/.git/config", "/tmp/xn-in/atlas/**/.mcp.json"] {
            assert!(!rules.contains(&format!("Edit(/{file}/**)").as_str()), "a file has no under: {file}");
        }
    }

    #[test]
    fn a_cells_git_folder_is_told_by_the_staged_copy_never_looked_for_on_the_host() {
        // Nothing of this name is on this machine: the answer is the argument's.
        let folder = "/tmp/xn-in/no-such-folder-on-the-host";
        assert!(!deny_write_for(folder, true).contains(&format!("{folder}/.git")), "a git folder stays writable, so a run can commit");
        assert!(deny_write_for(folder, false).contains(&format!("{folder}/.git")), "a file or none can't be written");
        let with = cell_settings(&CellSettingsPlan { git_is_folder: true, ..cell_plan(&[], true) });
        let without = cell_settings(&CellSettingsPlan { git_is_folder: false, ..cell_plan(&[], true) });
        assert_ne!(with["sandbox"]["filesystem"]["denyWrite"], without["sandbox"]["filesystem"]["denyWrite"]);
    }

    #[test]
    fn a_cells_network_is_the_runs_domains_and_none_by_default() {
        let domains = vec!["github.com".to_string()];
        let s = cell_settings(&cell_plan(&domains, true));
        assert_eq!(s["sandbox"]["network"]["allowedDomains"], json!(["github.com"]));
        assert_eq!(s["permissions"]["allow"], json!(["WebFetch(domain:github.com)"]));
        assert!(s["permissions"]["deny"].as_array().is_some_and(|d| d.contains(&json!("WebSearch")) && !d.contains(&json!("WebFetch"))), "{s}");
    }
}
