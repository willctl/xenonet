// xenonet connect and disconnect against the binary, with a home folder of
// their own, made-up claude and codex commands, and no service running:
// nothing here reaches this machine's own settings.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

/// claude mcp, as far as connect asks it: user-scope servers in
/// .claude.json, in CLAUDE_CONFIG_DIR when that's set. Only the shell's own
/// commands, since PATH holds nothing else.
const CLAUDE: &str = r#"#!/bin/sh
file="${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json"
case "$2" in
  add-json) printf '{"mcpServers":{"%s":%s}}' "$3" "$4" > "$file" ;;
  remove) printf '{}' > "$file" ;;
esac
"#;

/// codex mcp, the same way: one server, in CODEX_HOME.
const CODEX: &str = r#"#!/bin/sh
file="${CODEX_HOME:-$HOME/.codex}/server.json"
case "$2" in
  add) printf '{"command":"%s","args":["%s"],"env":{"XENONET_PORT":"%s"}}' "$7" "$8" "${5#XENONET_PORT=}" > "$file" ;;
  get) read -r line < "$file" 2>/dev/null || [ -n "$line" ] && printf '%s' "$line" ;;
  remove) : > "$file" ;;
esac
"#;

/// A port nothing answers on.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Home {
    dir: PathBuf,
    port: String,
}

impl Home {
    /// A home with these commands on its PATH, and no others.
    fn new(name: &str, commands: &[(&str, &str)]) -> Home {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("xenonet-cli-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for (command, script) in commands {
            let file = dir.join("bin").join(command);
            std::fs::write(&file, script).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Home { dir, port: free_port().to_string() }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.join(path)
    }

    fn json(&self, path: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.at(path)).unwrap()).unwrap()
    }

    /// The command's exit code and what it printed.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_xenonet"))
            .args(args)
            .args(["--port", &self.port])
            .env_clear()
            .env("HOME", &self.dir)
            .env("PATH", self.dir.join("bin"))
            .env("XENONET_STATE_DIR", self.dir.join("state"))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        (out.status.code().unwrap(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn connecting_leaves_out_an_app_that_isnt_here() {
    let home = Home::new("absent", &[("claude", CLAUDE)]);
    let (code, said) = home.run(&["connect", "--here", "--yes"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Connected Claude Code to the XenoNet on port"), "{said}");
    assert!(home.json(".claude/settings.json")["hooks"]["Stop"].is_array());
    assert!(!home.at(".codex").exists() && !home.at(".grok").exists(), "nothing written for the apps that aren't here");
    let (code, said) = home.run(&["connect", "--here", "--yes"]);
    assert_eq!((code, said.contains("Already connected")), (0, true), "{said}");

    // One you name connects its hooks, and says what its command is for.
    let (code, said) = home.run(&["connect", "codex", "--here", "--yes"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("needs the codex command") && home.at(".codex/hooks.json").exists(), "{said}");
}

#[test]
fn with_no_app_here_connect_says_which_it_works_with() {
    let home = Home::new("none", &[]);
    let (code, said) = home.run(&["connect", "--here", "--yes"]);
    assert_eq!((code, said.contains("connect works with Claude Code, Codex and Grok Build")), (0, true), "{said}");
}

#[test]
fn disconnecting_names_an_app_and_leaves_the_others_alone() {
    let home = Home::new("one", &[("claude", CLAUDE), ("codex", CODEX)]);
    let (code, said) = home.run(&["connect", "--here", "--yes"]);
    assert_eq!(code, 0, "{said}");
    let claude = || (std::fs::read(home.at(".claude/settings.json")).unwrap(), std::fs::read(home.at(".claude.json")).unwrap());
    let before = claude();
    let codex = std::fs::read(home.at(".codex/hooks.json")).unwrap();

    // A misspelt name is refused, and --json only says.
    let (code, said) = home.run(&["disconnect", "codx", "--yes"]);
    assert_eq!((code, said.contains("disconnect works with claude, codex and grok, not codx")), (2, true), "{said}");
    let (code, said) = home.run(&["disconnect", "codex", "--json", "--yes"]);
    assert_eq!((code, serde_json::from_str::<Value>(&said).unwrap()["apps"][1]["changes"][0]["state"].as_str()), (0, Some("present")), "{said}");
    assert_eq!(std::fs::read(home.at(".codex/hooks.json")).unwrap(), codex);

    let (code, said) = home.run(&["disconnect", "codex", "--yes"]);
    assert_eq!((code, said.contains("Took XenoNet out of Codex.")), (0, true), "{said}");
    assert_eq!(home.json(".codex/hooks.json"), serde_json::json!({}));
    assert_eq!(claude(), before, "byte for byte");
}

#[test]
fn with_no_service_running_the_folders_you_named_are_disconnected_too() {
    let home = Home::new("named", &[("claude", CLAUDE)]);
    // As a service that's stopped now left them.
    let state = home.at("state");
    let env = xenonet_api::wire::WireEnv::new("0.0.0");
    let db = xenonet_service::compose::runtime::open_store(&state.to_string_lossy(), &env).unwrap();
    db.set_setting("apps.roots", Some(&serde_json::json!({ "claude": [home.at(".claude-work")] }))).unwrap();
    drop(db);
    std::fs::create_dir_all(home.at(".claude-work")).unwrap();
    let hook = serde_json::json!({ "type": "http", "url": format!("http://127.0.0.1:{}/api/hook/claude", home.port) });
    std::fs::write(home.at(".claude-work/settings.json"), serde_json::json!({ "theme": "dark", "hooks": { "Stop": [{ "hooks": [hook] }] } }).to_string()).unwrap();
    let (code, said) = home.run(&["disconnect", "--yes"]);
    assert_eq!((code, said.contains("Took XenoNet out of Claude Code in ~/.claude-work.")), (0, true), "{said}");
    assert_eq!(home.json(".claude-work/settings.json"), serde_json::json!({ "theme": "dark" }));
    assert!(!home.at(".claude/settings.json").exists());
    // A store that can't be read is said, and the rest is done.
    std::fs::write(state.join("xenonet.sqlite"), "not a store").unwrap();
    let (code, said) = home.run(&["disconnect", "--yes"]);
    assert_eq!((code, said.contains("The folders you named for an app (xenonet folders) can't be read")), (0, true), "{said}");
}
