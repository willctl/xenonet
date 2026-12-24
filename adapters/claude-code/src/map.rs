//! What the map reads of Claude Code besides its transcripts' lines: the
//! account it's signed in to (~/.claude.json's oauthAccount), and where a
//! session's transcript files are.

use serde_json::{json, Value};
use std::path::Path;
use xenonet_adapter::platform::{SessionFiles, Signin};
use xenonet_adapter::reader::VendorCheck;
use xenonet_os::paths;
use xenonet_sources::lines::{opt_prop, Js};
use xenonet_text::text::{display, trim};

/// `typeof v === "string" && v.trim() ? v.trim() : null`
fn str_of(v: Js<'_>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !trim(s).is_empty() => Some(trim(s).to_string()),
        _ => None,
    }
}

fn nn(v: Js<'_>) -> Js<'_> {
    v.filter(|x| !x.is_null())
}

fn tpl(v: Js<'_>) -> String {
    v.map_or_else(|| "undefined".into(), display)
}

fn opt_str(v: Option<String>) -> Value {
    v.map_or(Value::Null, Value::String)
}

fn plan_of(t: Js<'_>) -> Value {
    match t.and_then(Value::as_str) {
        Some("claude_max") => "Max".into(),
        Some("claude_pro") => "Pro".into(),
        Some("claude_team") => "Team".into(),
        Some("claude_enterprise") => "Enterprise".into(),
        _ => Value::Null,
    }
}

/// The account Claude Code is signed in to, from ~/.claude.json's
/// oauthAccount. Never the name fields.
pub fn claude_account(data: Js<'_>) -> Value {
    let a = opt_prop(data, "oauthAccount");
    let get = |k: &str| opt_prop(a, k);
    if str_of(get("accountUuid")).is_none() || str_of(get("organizationUuid")).is_none() {
        return Value::Null;
    }
    let ty = nn(get("organizationType")).map_or_else(String::new, display).to_ascii_lowercase();
    let team = ty.contains("team") || ty.contains("enterprise");
    json!({
        "id": format!("claude:{}:{}", tpl(get("accountUuid")), tpl(get("organizationUuid"))),
        "kind": "claude",
        "handle": opt_str(str_of(get("emailAddress"))),
        // A personal organization is named after the email, so only a team's name says anything.
        "detail": { "plan": plan_of(get("organizationType")), "org": if team { opt_str(str_of(get("organizationName"))) } else { Value::Null } },
    })
}

// ~/.claude.json, checked leniently against its schema.
fn read_account(data: &Value, vendor: &dyn VendorCheck) -> Value {
    claude_account(vendor.check("anthropic/claude-code/config", data.clone(), None, None).as_ref())
}

/// Where Claude Code keeps its sign-in: the file the map's
/// claudeConfigFile names. Its transcripts name the account each session
/// ran as.
pub fn signin() -> Signin {
    Signin { setting: "claudeConfigFile", file: None, read: read_account, aliases: &[], provider: None, owners: true }
}

fn dir_names(dir: &str) -> Option<Vec<(String, bool)>> {
    let ents = paths::read_dir_sorted(Path::new(dir)).ok()?;
    Some(ents.into_iter().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect())
}

// The subagent a transcript's name is of (`agent-<id>.jsonl`).
fn agent_of(name: &str) -> Option<&str> {
    name.strip_prefix("agent-")?.strip_suffix(".jsonl")
}

/// A session's transcript in its project's folder, and its subagents' in
/// `<session>/subagents`, a workflow's in folders below it.
pub struct Files;

impl SessionFiles for Files {
    fn files(&mut self, dirs: &[String], raw: &str, _now: f64) -> Vec<(String, Option<String>)> {
        // Under each root's projects folder, the first that has it.
        for root in dirs {
            for (name, is_dir) in dir_names(root).unwrap_or_default() {
                if !is_dir {
                    continue;
                }
                let main = paths::join_all(&[root, &name, &format!("{raw}.jsonl")]);
                if !Path::new(&main).exists() {
                    continue;
                }
                let sub_dir = paths::join_all(&[root, &name, raw, "subagents"]);
                let mut out = vec![(main, None)];
                // As deep as the live tailer's walk goes.
                for file in paths::list_files(&sub_dir, &mut |f| agent_of(f).is_some(), 3) {
                    let agent = Path::new(&file).file_name().and_then(|f| agent_of(&f.to_string_lossy()).map(str::to_string));
                    out.push((file, agent));
                }
                return out;
            }
        }
        Vec::new()
    }

    fn label(&self, file: &str) -> Option<String> {
        crate::reader::description_of(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_its_sign_in() {
        let a = claude_account(Some(
            &json!({ "oauthAccount": { "accountUuid": "a", "organizationUuid": "o", "emailAddress": " n@x ", "organizationType": "claude_team", "organizationName": "Atlas" } }),
        ));
        assert_eq!(a, json!({ "id": "claude:a:o", "kind": "claude", "handle": "n@x", "detail": { "plan": "Team", "org": "Atlas" } }));
        assert_eq!(claude_account(Some(&json!({}))), Value::Null);
    }

    #[test]
    fn finds_a_session_in_any_root() {
        let base = std::env::temp_dir().join(format!("xenonet-claude-files-{}", std::process::id()));
        let (a, b) = (base.join("a/projects"), base.join("b/projects"));
        std::fs::create_dir_all(a.join("-w-atlas")).unwrap();
        std::fs::create_dir_all(b.join("-w-ledger/s2/subagents/workflows/wf_1")).unwrap();
        std::fs::write(b.join("-w-ledger/s2.jsonl"), "").unwrap();
        std::fs::write(b.join("-w-ledger/s2/subagents/agent-x.jsonl"), "").unwrap();
        let run = b.join("-w-ledger/s2/subagents/workflows/wf_1");
        std::fs::write(run.join("agent-y.jsonl"), "").unwrap();
        std::fs::write(run.join("agent-y.meta.json"), r#"{"agentType":"workflow-subagent","description":"scout:engine"}"#).unwrap();
        std::fs::write(run.join("journal.jsonl"), "").unwrap();
        let dirs = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()];
        let found = Files.files(&dirs, "s2", 0.0);
        assert_eq!(found.len(), 3, "{found:?}");
        // The code joins with the platform's separator, so compare against the same form.
        let second = paths::join(&dirs[1], "");
        assert!(found[0].0.starts_with(&second) && found[1].1.as_deref() == Some("x") && found[2].1.as_deref() == Some("y"));
        assert_eq!((Files.label(&found[1].0), Files.label(&found[2].0)), (None, Some("scout:engine".into())));
        assert_eq!(Files.files(&dirs, "nope", 0.0), Vec::<(String, Option<String>)>::new());
        let _ = std::fs::remove_dir_all(base);
    }
}
