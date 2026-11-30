//! Codex in a cell (docs/design/confinement.md, "Codex in a cell"): the
//! files that hold one run of `codex exec` to the cell's rules. Codex's
//! `workspace-write` sandbox is the inner wall (bubblewrap and seccomp, on
//! commands only; Codex's own requests to OpenAI are not commands), the
//! cell the outer one.
//!
//! Two files, both TOML, both written root-owned outside the folder: the
//! settings (`/etc/codex/config.toml`, Codex's system layer) and the
//! requirements (`/etc/codex/requirements.toml`), which no project file can
//! widen. `--strict-config` rejects a key this version doesn't know, but not
//! a wrong value, so the tests hold the values.

use serde_json::{json, Value};
use xenonet_adapter::delivery::CellSettingsPlan;

/// The settings of one run. The commands' own environment is built from
/// nothing (`inherit = "none"`) because Codex's default hands a command
/// everything Codex has, key included; the key's variable and anything
/// shaped like one are excluded again in case a name slips in. Commands
/// have no network, write only in the folder and the cell's temp folder,
/// and see no git configuration of anyone's.
pub fn cell_settings(p: &CellSettingsPlan<'_>) -> Value {
    json!({
        "sandbox_mode": "workspace-write",
        "approval_policy": "never",
        "cli_auth_credentials_store": "ephemeral",
        "web_search": "disabled",
        "sandbox_workspace_write": {
            "network_access": false,
            "writable_roots": [],
            "exclude_tmpdir_env_var": false,
            "exclude_slash_tmp": false,
        },
        "shell_environment_policy": {
            "inherit": "none",
            "ignore_default_excludes": false,
            "exclude": ["CODEX_*", "OPENAI_*", "*KEY*", "*SECRET*", "*TOKEN*"],
            "set": {
                "PATH": p.path,
                "HOME": p.home,
                "TMPDIR": p.temp,
                "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_ATTR_NOSYSTEM": "1",
            },
        },
        // What reaches out or runs a program of the project's or the home's
        // outside the sandbox.
        "features": { "hooks": false, "plugins": false, "apps": false, "shell_snapshot": false },
    })
}

/// What no project file may widen: the sandbox, the approvals, the search,
/// the sign-in store, the servers, the hooks and the login shell.
pub fn cell_requirements(_: &CellSettingsPlan<'_>) -> Value {
    json!({
        // Codex refuses a requirement that leaves out `read-only` ("must include
        // 'read-only' to allow any PermissionProfile", seen on 0.171.0): the run's
        // own flags and config ask for workspace-write, and nothing is wider.
        "allowed_sandbox_modes": ["read-only", "workspace-write"],
        "allowed_approval_policies": ["never"],
        "allowed_web_search_modes": ["disabled"],
        "cli_auth_credentials_store": "ephemeral",
        "allow_managed_hooks_only": true,
        "allow_login_shell": false,
        "mcp_servers": {},
    })
}

/// Whether a run's output says the key it was given is missing or was
/// refused: an `error` or `turn.failed` event (never what the model said)
/// that reads as OpenAI's refusal.
pub fn signed_out(log: &str) -> bool {
    log.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).any(|v| {
        matches!(v.get("type").and_then(Value::as_str), Some("error" | "turn.failed"))
            && v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).is_some_and(|m| {
                let m = m.to_lowercase();
                ["401", "unauthorized", "incorrect api key", "invalid_api_key", "not logged in", "missing bearer", "no api key"].iter().any(|w| m.contains(w))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_adapter::delivery::toml_text;

    fn plan() -> CellSettingsPlan<'static> {
        CellSettingsPlan { folder: "/tmp/xn-in/atlas", home: "/tmp/xn-home", temp: "/tmp/xn-tmp", domains: &[], git_is_folder: true, path: "/usr/local/bin:/usr/bin:/bin" }
    }

    #[test]
    fn the_cells_config_is_the_golden_file() {
        assert_eq!(toml_text(&cell_settings(&plan())), include_str!("../tests/golden/cell-config.toml"));
    }

    #[test]
    fn the_cells_requirements_are_the_golden_file() {
        assert_eq!(toml_text(&cell_requirements(&plan())), include_str!("../tests/golden/cell-requirements.toml"));
    }

    #[test]
    fn what_a_command_may_do_is_held_by_value_not_only_by_name() {
        let s = cell_settings(&plan());
        assert_eq!(s["cli_auth_credentials_store"], "ephemeral", "the key is never written to auth.json");
        assert_eq!(s["approval_policy"], "never");
        assert_eq!(s["sandbox_workspace_write"]["network_access"], false);
        assert_eq!(s["sandbox_workspace_write"]["writable_roots"], json!([]));
        assert_eq!(s["shell_environment_policy"]["inherit"], "none", "a command gets nothing Codex has");
        assert_eq!(s["shell_environment_policy"]["ignore_default_excludes"], false, "the key filter stays on");
        let excluded: Vec<&str> = s["shell_environment_policy"]["exclude"].as_array().expect("a list").iter().filter_map(Value::as_str).collect();
        for pattern in ["CODEX_*", "OPENAI_*", "*KEY*", "*SECRET*", "*TOKEN*"] {
            assert!(excluded.contains(&pattern), "{pattern}: {excluded:?}");
        }
        assert!(s.get("mcp_servers").is_none(), "no server is configured");
        assert_eq!(s["features"], json!({ "hooks": false, "plugins": false, "apps": false, "shell_snapshot": false }));
        // The commands' home is the run's own, and Codex's own home is not named here at all.
        assert_eq!(s["shell_environment_policy"]["set"]["HOME"], "/tmp/xn-home");
        assert!(!toml_text(&s).contains("CODEX_HOME"));
        let r = cell_requirements(&plan());
        assert_eq!(r["allowed_sandbox_modes"], json!(["read-only", "workspace-write"]), "never danger-full-access, and Codex insists on read-only being allowed");
        assert_eq!(r["allowed_approval_policies"], json!(["never"]));
        assert_eq!(r["allowed_web_search_modes"], json!(["disabled"]));
        assert_eq!(r["cli_auth_credentials_store"], "ephemeral");
        assert_eq!((&r["allow_managed_hooks_only"], &r["allow_login_shell"]), (&json!(true), &json!(false)));
        assert_eq!(r["mcp_servers"], json!({}), "an empty allow-list: no server at all");
    }

    #[test]
    fn a_refused_key_is_read_from_the_error_events_and_not_from_what_the_model_said() {
        let refused = "{\"type\":\"thread.started\",\"thread_id\":\"0190d3e0-0000-7000-8000-00000000c0de\"}\n{\"type\":\"error\",\"message\":\"unexpected status 401 Unauthorized: Incorrect API key provided\"}\n";
        assert!(signed_out(refused));
        assert!(signed_out("{\"type\":\"turn.failed\",\"error\":{\"message\":\"Not logged in\"}}"));
        let said = "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"The server returned 401 Unauthorized.\"}}\n{\"type\":\"turn.completed\"}";
        assert!(!signed_out(said), "a model's words about a 401 are not a refusal");
        assert!(!signed_out("{\"type\":\"error\",\"message\":\"rate limit\"}") && !signed_out(""));
    }

    #[test]
    fn the_settings_do_not_depend_on_the_folder_or_the_domains() {
        let a = cell_settings(&plan());
        let more = vec!["github.com".to_string()];
        let b = cell_settings(&CellSettingsPlan { folder: "/tmp/xn-in/other", domains: &more, git_is_folder: false, ..plan() });
        assert_eq!(a, b, "Codex's commands have no domain list: network is off, whoever asked");
    }
}
