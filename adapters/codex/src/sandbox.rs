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

/// The settings of one run, for the way it signs in: with a key it is
/// handed (`chatgpt` off), or with a ChatGPT session kept in Codex's own
/// home (on). The commands' own environment is built from nothing
/// (`inherit = "none"`) because Codex's default hands a command everything
/// Codex has, key included; the key's variable and anything shaped like one
/// are excluded again in case a name slips in. Commands have no network,
/// write only in the folder and the cell's temp folder, and see no git
/// configuration of anyone's.
pub fn cell_settings(p: &CellSettingsPlan<'_>) -> Value {
    let mut s = if p.chatgpt {
        json!({
            "approval_policy": "never",
            "cli_auth_credentials_store": "file",
            // A login that is not ChatGPT's makes Codex sign out and stop.
            "forced_login_method": "chatgpt",
            "default_permissions": PROFILE,
            "web_search": "disabled",
        })
    } else {
        json!({
            "sandbox_mode": "workspace-write",
            "approval_policy": "never",
            "cli_auth_credentials_store": "ephemeral",
            "forced_login_method": "api",
            "web_search": "disabled",
            "sandbox_workspace_write": {
                "network_access": false,
                "writable_roots": [],
                "exclude_tmpdir_env_var": false,
                "exclude_slash_tmp": false,
            },
        })
    };
    if let Some(map) = s.as_object_mut() {
        map.insert(
            "shell_environment_policy".into(),
            json!({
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
            }),
        );
        // What reaches out or runs a program of the project's or the home's
        // outside the sandbox. The code-mode host stays on: models whose
        // tool mode is code-mode only (the ChatGPT plans' default in 0.171)
        // run every command through it, and it runs the model's script in
        // V8 and sends each command back through the same sandbox.
        map.insert("features".into(), json!({ "hooks": false, "plugins": false, "apps": false, "shell_snapshot": false, "skill_mcp_dependency_install": false, "multi_agent": false, "image_generation": false, "browser_use": false, "computer_use": false }));
    }
    s
}

/// The permission profile of a ChatGPT run.
pub const PROFILE: &str = "xn-cell";
/// Codex's own home in the cell: its state folder, where the ChatGPT
/// session is, is under it. The runner makes it and the wrapper names it.
pub const CODEX_HOME_DIR: &str = "/home/cell/xn-codex";
/// Codex's state databases and logs, under its state folder (the tmpfs).
pub const SQLITE_DIR: &str = "/home/cell/xn-codex/.codex/sqlite";
pub const LOG_DIR: &str = "/home/cell/xn-codex/.codex/log";
/// The cell's root-owned settings folder.
pub const CELL_CONFIG_DIR: &str = "/etc/xenonet-cell";

/// What no project file may widen: the sandbox (or the one profile), the
/// approvals, the search, the sign-in store, the servers, the hooks and the
/// login shell.
pub fn cell_requirements(p: &CellSettingsPlan<'_>) -> Value {
    if p.chatgpt {
        json!({
            "allowed_approval_policies": ["never"],
            "allowed_web_search_modes": ["disabled"],
            "default_permissions": PROFILE,
            "cli_auth_credentials_store": "file",
            "allowed_login_methods": ["chatgpt"],
            // Where the session is sent and refreshed from, and which
            // provider takes the requests: pinned, so no file of a project's
            // or the home's can send a token anywhere else.
            "chatgpt_base_url": "https://chatgpt.com/backend-api/",
            "model_provider": "openai",
            "model_providers": {},
            // What Codex writes besides the session lives under the folder the
            // commands can't read, which is a tmpfs.
            "sqlite_home": SQLITE_DIR,
            "log_dir": LOG_DIR,
            "allow_managed_hooks_only": true,
            "allow_login_shell": false,
            "allowed_permission_profiles": { PROFILE: true },
            "mcp_servers": {},
            // The profile is defined here, where a config file's own of the
            // same name is an error and so can't replace it. The commands
            // read neither Codex's state (where the session is) nor the
            // cell's root-owned settings, and have no network. A profile does
            // not compose with `sandbox_mode`, so neither is set.
            "permissions": {
                PROFILE: {
                    "extends": ":workspace",
                    "filesystem": { CODEX_HOME_DIR: "deny", CELL_CONFIG_DIR: "deny" },
                    "network": { "enabled": false },
                },
            },
        })
    } else {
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
}

/// Whether a run's output says the key or the ChatGPT session it was given
/// is missing, was refused or can't be refreshed: an `error` or
/// `turn.failed` event (never what the model said) that reads as OpenAI's
/// refusal, or as Codex's own words for a refresh token that is gone. Codex
/// says each refusal it tries again after, so a turn that completed since
/// was not held up by one. With no sign-in at all, Codex 0.180.0 starts no
/// turn and says so in a plain line on standard error, where 0.171.0 asked
/// OpenAI and was refused.
pub fn signed_out(log: &str) -> bool {
    const NOBODY: &str = "Error: Not logged in. Run `codex login`";
    if log.lines().any(|l| l.trim_start().starts_with(NOBODY)) {
        return true;
    }
    log.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).fold(false, |out, v| {
        if v.get("type").and_then(Value::as_str) == Some("turn.completed") {
            return false;
        }
        out || matches!(v.get("type").and_then(Value::as_str), Some("error" | "turn.failed"))
            && v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).is_some_and(|m| {
                let m = m.to_lowercase();
                ["401", "unauthorized", "incorrect api key", "invalid_api_key", "not logged in", "missing bearer", "no api key"].iter().any(|w| m.contains(w))
                    || crate::signin::refresh_failed(&m)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_adapter::delivery::toml_text;

    fn plan() -> CellSettingsPlan<'static> {
        CellSettingsPlan {
            folder: "/tmp/xn-in/atlas",
            home: "/tmp/xn-home",
            temp: "/tmp/xn-tmp",
            domains: &[],
            git_is_folder: true,
            path: "/usr/local/bin:/usr/bin:/bin",
            chatgpt: false,
        }
    }

    fn chatgpt_plan() -> CellSettingsPlan<'static> {
        CellSettingsPlan { chatgpt: true, ..plan() }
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
    fn the_chatgpt_cells_config_is_the_golden_file() {
        assert_eq!(toml_text(&cell_settings(&chatgpt_plan())), include_str!("../tests/golden/cell-config-chatgpt.toml"));
    }

    #[test]
    fn the_chatgpt_cells_requirements_are_the_golden_file() {
        assert_eq!(toml_text(&cell_requirements(&chatgpt_plan())), include_str!("../tests/golden/cell-requirements-chatgpt.toml"));
    }

    #[test]
    fn a_chatgpt_run_is_held_by_a_permission_profile_that_denies_codexs_own_home_and_the_cells_settings() {
        let s = cell_settings(&chatgpt_plan());
        let r = cell_requirements(&chatgpt_plan());
        assert_eq!(s["default_permissions"], "xn-cell");
        assert!(s.get("permissions").is_none(), "the profile is the requirements' alone: a config file's profile of the same name is an error in Codex, so none can replace it");
        assert_eq!(r["permissions"]["xn-cell"]["extends"], ":workspace");
        assert_eq!(
            r["permissions"]["xn-cell"]["filesystem"],
            json!({ "/home/cell/xn-codex": "deny", "/etc/xenonet-cell": "deny" }),
            "the commands read neither Codex's state (where the session is) nor the cell's root-owned settings"
        );
        assert_eq!(r["permissions"]["xn-cell"]["network"]["enabled"], false);
        // Where the session goes, which provider takes the requests, how one may log in, and where its state is written: pinned.
        assert_eq!(r["chatgpt_base_url"], "https://chatgpt.com/backend-api/");
        assert_eq!((&r["model_provider"], &r["model_providers"], &r["allowed_login_methods"]), (&json!("openai"), &json!({}), &json!(["chatgpt"])));
        for dir in [&r["sqlite_home"], &r["log_dir"]] {
            assert!(dir.as_str().is_some_and(|d| d.starts_with("/home/cell/xn-codex/.codex/")), "under the folder the commands can't read, which is a tmpfs: {dir}");
        }
        for off in ["skill_mcp_dependency_install", "multi_agent", "image_generation", "browser_use", "computer_use", "hooks", "plugins", "apps", "shell_snapshot"] {
            assert_eq!(s["features"][off], false, "{off}");
        }
        // Off, a code-mode-only model can run no command at all.
        assert!(s["features"].get("code_mode_host").is_none(), "{s}");
        // Permission profiles do not compose with the older sandbox settings: either one makes Codex ignore the profile.
        assert!(s.get("sandbox_mode").is_none() && s.get("sandbox_workspace_write").is_none(), "{s}");
        // The session is a file in Codex's own home, and the login must be the matching one.
        assert_eq!((&s["cli_auth_credentials_store"], &s["forced_login_method"]), (&json!("file"), &json!("chatgpt")));
        assert_eq!(s["approval_policy"], "never");
        assert_eq!(s["shell_environment_policy"]["inherit"], "none");
        assert_eq!((&r["allowed_permission_profiles"], &r["default_permissions"]), (&json!({ "xn-cell": true }), &json!("xn-cell")), "no profile but this one");
        assert!(r.get("allowed_sandbox_modes").is_none(), "{r}");
        assert_eq!(r["cli_auth_credentials_store"], "file");
        assert_eq!((&r["allow_managed_hooks_only"], &r["allow_login_shell"], &r["mcp_servers"]), (&json!(true), &json!(false), &json!({})));
        // The key's way keeps its sandbox mode and says its login is the key.
        let key = cell_settings(&plan());
        assert_eq!((&key["forced_login_method"], &key["cli_auth_credentials_store"]), (&json!("api"), &json!("ephemeral")));
        assert!(key.get("default_permissions").is_none() && key.get("permissions").is_none(), "{key}");
    }

    #[test]
    fn the_two_modes_settings_are_not_one_another() {
        assert_ne!(toml_text(&cell_settings(&plan())), toml_text(&cell_settings(&chatgpt_plan())));
        assert_ne!(toml_text(&cell_requirements(&plan())), toml_text(&cell_requirements(&chatgpt_plan())));
    }

    #[test]
    fn what_a_command_may_do_is_held_by_value_not_only_by_name() {
        let s = cell_settings(&plan());
        assert_eq!(s["cli_auth_credentials_store"], "ephemeral", "the key is never written to auth.json");
        assert_eq!(s["forced_login_method"], "api", "a login that is not the key's makes Codex sign out and stop");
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
        assert!(s["features"].as_object().is_some_and(|f| f.len() >= 9 && f.values().all(|v| v == &json!(false))), "{}", s["features"]);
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
        // A ChatGPT session that can't be refreshed is signed out too, in Codex's own words, from an error event only.
        for why in ["expired", "was already used", "was revoked"] {
            let log =
                format!("{{\"type\":\"error\",\"message\":\"Your access token could not be refreshed because your refresh token {why}. Please log out and sign in again.\"}}");
            assert!(signed_out(&log), "{why}");
        }
        let said = "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"It says: could not be refreshed. Please log out and sign in again.\"}}";
        assert!(!signed_out(said));
        // As a real Codex said it (the probe's): refused once, tried again and
        // done, which is no refusal; and refused to the end, which is one.
        let contract: Value = serde_json::from_str(include_str!("../../../integrations/openai/contract/sign-in.json")).expect("the contract");
        let log = |lines: &Value| {
            let line = |l: &Value| match l.as_str().expect("text").split_once(": ") {
                Some((kind, message)) => json!({ "type": kind, "message": message }).to_string(),
                None => json!({ "type": l }).to_string(),
            };
            lines.as_array().expect("lines").iter().map(line).collect::<Vec<_>>().join("\n")
        };
        let recovers = log(&contract["apiKey"]["recovers"]);
        assert!(recovers.contains("401") && !signed_out(&recovers), "{recovers}");
        assert!(signed_out(recovers.lines().next().expect("the refusal")), "a run that ends while it is refused");
        assert!(signed_out(&log(&contract["refreshRefused"]["refresh_token_reused"])));
        // With no sign-in: a line of its own on standard error, after what else Codex says there.
        let nobody = contract["notSignedIn"]["stderr"][0].as_str().expect("words");
        assert!(contract["notSignedIn"]["events"].as_array().is_some_and(Vec::is_empty) && signed_out(&format!("Reading prompt from stdin...\n{nobody}\n")), "{nobody}");
        assert!(!signed_out(&json!({ "type": "item.completed", "item": { "type": "agent_message", "text": nobody } }).to_string()), "the model's words");
        assert!(!signed_out(&format!("a command printed: {nobody}")), "a line that quotes it");
    }

    #[test]
    fn the_settings_do_not_depend_on_the_folder_or_the_domains() {
        let a = cell_settings(&plan());
        let more = vec!["github.com".to_string()];
        let b = cell_settings(&CellSettingsPlan { folder: "/tmp/xn-in/other", domains: &more, git_is_folder: false, ..plan() });
        assert_eq!(a, b, "Codex's commands have no domain list: network is off, whoever asked");
    }
}
