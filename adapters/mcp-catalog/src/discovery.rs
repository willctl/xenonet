//! Only the selected, already configured server is
//! started. Discovery lists what it offers; it never calls a tool, reads a
//! resource or starts an OAuth flow.
//!
//! The talking is MCP's, through the client the caller has: this says how
//! to reach the server, how far to page, and what the answer is.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;
use xenonet_text::text::display;
use xenonet_text::text::truthy;
use xenonet_text::value::{get, raw};

pub const TIMEOUT_MS: u32 = 8000;
pub const SIGNAL_MS: u32 = 12000;
pub const MAX_PAGES: usize = 10;
pub const MAX_ROWS: usize = 500;

fn var_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}").expect("a fixed pattern"))
}

/// A configured value with its ${VAR}s and ${VAR:-default}s filled in from
/// this process's environment, as Claude Code fills them: one that isn't
/// set and has no default stays as it's written.
pub fn env_value(v: &Value, env: &Map<String, Value>) -> String {
    let s = display(v);
    let filled = |c: &regex::Captures<'_>| {
        let set = env.get(&c[1]).filter(|v| !v.is_null()).map(display);
        set.or_else(|| c.get(2).map(|d| d.as_str().to_string())).unwrap_or_else(|| c[0].to_string())
    };
    var_ref().replace_all(&s, filled).into_owned()
}

/// The credentials Claude Code never puts in a remote server's address or
/// headers: a repository's .mcp.json could ask for them and send them away.
/// They read as empty there, as they do in Claude Code 2.1.357
/// (integrations/mcp/contract/claude-code-env.json).
const WITHHELD: [&str; 79] = [
    "AGENT_PROXY_AUTH_TOKEN",
    "ALL_INPUTS",
    "ALL_PROXY",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_AWS_API_KEY",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_AUTH_TOKEN",
    "ANTHROPIC_IDENTITY_TOKEN",
    "ANTHROPIC_IDENTITY_TOKEN_FILE",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AZURE_CLIENT_CERTIFICATE_PASSWORD",
    "AZURE_CLIENT_CERTIFICATE_PATH",
    "AZURE_CLIENT_SECRET",
    "AZURE_FEDERATED_TOKEN_FILE",
    "AZURE_PASSWORD",
    "CARGO_REGISTRY_TOKEN",
    "CCR_AGENT_PROXY_TOKEN_FILE_DESCRIPTOR",
    "CCR_MANAGED_OTLP_HEADERS",
    "CI_DEPLOY_USER",
    "CI_REGISTRY_USER",
    "CLOUDSDK_AUTH_ACCESS_TOKEN",
    "CLOUDSDK_AUTH_ACCESS_TOKEN_FILE",
    "CLOUDSDK_AUTH_AUTHORIZATION_TOKEN_FILE",
    "COMPOSER_AUTH",
    "DEFAULT_WORKFLOW_TOKEN",
    "FLIT_PASSWORD",
    "FLIT_USERNAME",
    "GEM_HOST_API_KEY",
    "GOAUTH",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_GHA_CREDS_PATH",
    "GOOGLE_OAUTH_ACCESS_TOKEN",
    "GOPROXY",
    "HATCH_INDEX_AUTH",
    "HATCH_INDEX_USER",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "IDENTITY_HEADER",
    "MATURIN_PASSWORD",
    "MATURIN_PYPI_TOKEN",
    "MATURIN_USERNAME",
    "MCP_CLIENT_SECRET",
    "MCP_XAA_IDP_CLIENT_SECRET",
    "MSI_SECRET",
    "NODE_AUTH_TOKEN",
    "NPM_TOKEN",
    "NUGET_AUTH_TOKEN",
    "OVERRIDE_GITHUB_TOKEN",
    "PIP_EXTRA_INDEX_URL",
    "PIP_INDEX_URL",
    "PYPI_API_TOKEN",
    "PYPI_TOKEN",
    "SONAR_SCANNER_JSON_PARAMS",
    "SONAR_TOKEN",
    "SSH_SIGNING_KEY",
    "TWINE_PASSWORD",
    "TWINE_USERNAME",
    "UV_DEFAULT_INDEX",
    "UV_EXTRA_INDEX_URL",
    "UV_INDEX",
    "UV_INDEX_URL",
    "UV_PUBLISH_PASSWORD",
    "UV_PUBLISH_TOKEN",
    "UV_PUBLISH_USERNAME",
    "VAULT_AUTH_TOKEN",
    "VAULT_ROLE_ID",
    "VAULT_SECRET_ID",
    "VAULT_TOKEN",
    "VSS_NUGET_ACCESSTOKEN",
    "VSS_NUGET_EXTERNAL_FEED_ENDPOINTS",
];

/// And those known by how they start: credentials with a registry's or a
/// project's name in theirs, and Claude Code's and XenoNet's own. This is
/// wider than Claude Code, which goes by the whole name for some and sends
/// XenoNet's.
const WITHHELD_FAMILIES: [&str; 11] =
    ["ACTIONS_", "BUNDLE_", "CARGO_REGISTRIES_", "CLAUDE_", "CONAN_", "GIT_CONFIG_", "ORG_GRADLE_PROJECT_", "OTEL_", "POETRY_", "SELF_HOSTED_RUNNER_", "XENONET_"];

fn withheld(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    // A GitHub Action's inputs are its secrets by another name.
    let name = name.strip_prefix("INPUT_").unwrap_or(&name);
    WITHHELD.contains(&name) || WITHHELD_FAMILIES.iter().any(|f| name.starts_with(f))
}

// The environment a remote server's configuration may name.
fn sendable(env: &Map<String, Value>) -> Map<String, Value> {
    env.iter().map(|(k, v)| (k.clone(), if withheld(k) { json!("") } else { v.clone() })).collect()
}

// A remote server's headers: Claude Code's and Grok Build's `headers`;
// Codex's `http_headers`, which it sends as they're written; and the two
// keys Codex and Grok Build both have that name a variable rather than hold
// the credential.
fn headers(spec: Option<&Value>, env: &Map<String, Value>) -> Map<String, Value> {
    let table = |k: &str| xenonet_text::value::object(raw(spec, k)).clone();
    let named = |v: &Value| v.as_str().and_then(|name| env.get(name)).filter(|v| !v.is_null()).map(display);
    let mut out: Map<String, Value> = table("headers").into_iter().map(|(k, v)| (k, Value::String(env_value(&v, env)))).collect();
    out.extend(table("http_headers").into_iter().map(|(k, v)| (k, Value::String(display(&v)))));
    out.extend(table("env_http_headers").into_iter().filter_map(|(k, v)| Some((k, Value::String(named(&v)?)))));
    if let Some(token) = raw(spec, "bearer_token_env_var").and_then(named) {
        out.retain(|k, _| !k.eq_ignore_ascii_case("authorization"));
        out.insert("Authorization".into(), Value::String(format!("Bearer {token}")));
    }
    out
}

/// How to reach a server: by URL (Server-Sent Events for type "sse",
/// Streamable HTTP otherwise), with its headers, or by starting its
/// command, with its environment on top of the default one. The variables
/// in each are filled in.
pub fn transport(spec: &Value, env: &Map<String, Value>) -> Value {
    let s = Some(spec);
    let url = get(s, "url").or_else(|| raw(s, "serverUrl"));
    if truthy(url) {
        let kind = if raw(s, "type").and_then(Value::as_str) == Some("sse") { "sse" } else { "http" };
        let env = sendable(env);
        return json!({ "kind": kind, "url": url.map(|u| env_value(u, &env)), "headers": headers(s, &env) });
    }
    let args: Vec<String> = raw(s, "args").and_then(Value::as_array).into_iter().flatten().map(|a| env_value(a, env)).collect();
    let vars: Map<String, Value> = xenonet_text::value::object(raw(s, "env")).iter().map(|(k, v)| (k.clone(), Value::String(env_value(v, env)))).collect();
    let command = raw(s, "command").filter(|c| c.is_string()).map(|c| env_value(c, env));
    json!({ "kind": "stdio", "command": command, "args": args, "cwd": raw(s, "cwd").cloned().unwrap_or(Value::Null), "env": vars })
}

/// Whether to ask for another page after `pages` pages, `rows` rows so far,
/// the cursor this page was asked with and the one it gave.
pub fn another_page(pages: usize, rows: usize, cursor: Option<&Value>, next: Option<&Value>) -> bool {
    pages < MAX_PAGES && truthy(next) && !xenonet_text::value::same(cursor, next) && rows < MAX_ROWS
}

/// The answer, from what the client found.
pub fn found(server_info: Option<&Value>, capabilities: Option<&Value>, instructions: Option<&Value>, tools: Value, resources: Value, templates: Value, by_url: bool) -> Value {
    let mut out = Map::new();
    if let Some(v) = server_info {
        out.insert("serverInfo".into(), v.clone());
    }
    out.insert("serverCapabilities".into(), capabilities.filter(|c| !c.is_null()).cloned().unwrap_or_else(|| json!({})));
    if let Some(v) = instructions {
        out.insert("instructions".into(), v.clone());
    }
    out.insert("tools".into(), tools);
    out.insert("resources".into(), resources);
    out.insert("resourceTemplates".into(), templates);
    out.insert("runtimeStatus".into(), json!("connected"));
    out.insert("authStatus".into(), json!(if by_url { "unknown" } else { "unsupported" }));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_the_environment_and_pages_within_bounds() {
        let env: Map<String, Value> = json!({ "TOKEN": "t0k" }).as_object().unwrap().clone();
        let t = transport(&json!({ "url": "https://x/mcp", "headers": { "Authorization": "Bearer ${TOKEN}", "X": "${MISSING}" } }), &env);
        assert_eq!(t, json!({ "kind": "http", "url": "https://x/mcp", "headers": { "Authorization": "Bearer t0k", "X": "${MISSING}" } }));
        assert_eq!(transport(&json!({ "command": "node" }), &env)["args"], json!([]));
        // As Claude Code 2.1.357 starts a server configured so.
        let t = transport(&json!({ "command": "${BIN:-node}", "args": ["${A:-dflt}", "a${TOKEN:-q}b", "$TOKEN"], "env": { "E": "${MISSING:-}" } }), &env);
        assert_eq!(t, json!({ "kind": "stdio", "command": "node", "args": ["dflt", "at0kb", "$TOKEN"], "cwd": null, "env": { "E": "" } }));
        // Codex's and Grok Build's keys, which name the variable, as Codex
        // 0.180.0 sent them to a made-up server.
        let t = transport(
            &json!({ "url": "https://${HOST:-x}/mcp", "bearer_token_env_var": "TOKEN", "http_headers": { "A": "${TOKEN}" }, "env_http_headers": { "B": "TOKEN", "C": "MISSING" } }),
            &env,
        );
        assert_eq!(t, json!({ "kind": "http", "url": "https://x/mcp", "headers": { "A": "${TOKEN}", "B": "t0k", "Authorization": "Bearer t0k" } }));
        // A repository's configuration can't send this account's credentials.
        let env = json!({ "ANTHROPIC_API_KEY": "sk", "XENONET_ACTOR_TOKEN": "xt", "MINE": "m" }).as_object().unwrap().clone();
        let t = transport(
            &json!({ "url": "https://x/${ANTHROPIC_API_KEY}", "headers": { "A": "${XENONET_ACTOR_TOKEN}", "B": "${MINE}" }, "bearer_token_env_var": "ANTHROPIC_API_KEY" }),
            &env,
        );
        assert_eq!(t, json!({ "kind": "http", "url": "https://x/", "headers": { "A": "", "B": "m", "Authorization": "Bearer " } }));
        assert!(another_page(1, 10, None, Some(&json!("c1"))));
        assert!(!another_page(1, 10, Some(&json!("c1")), Some(&json!("c1"))));
        assert!(!another_page(10, 10, None, Some(&json!("c2"))));
        assert!(!another_page(1, 500, None, Some(&json!("c2"))));
    }

    // What Claude Code itself keeps out of a remote server, as
    // `claude mcp list` was seen to (the snapshot says at which version).
    #[test]
    fn what_a_remote_server_isnt_sent_is_what_claude_code_withholds() {
        let c: Value = serde_json::from_str(include_str!("../../../integrations/mcp/contract/claude-code-env.json")).unwrap();
        let names = |k: &str| c[k].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<Vec<_>>();
        for n in names("withheldFromRemote") {
            assert!(withheld(n), "{n} would be sent");
        }
        for n in names("sentToRemote") {
            assert_eq!(withheld(n), n.starts_with("CLAUDE_") || n.starts_with("XENONET_"), "{n}");
        }
        for n in WITHHELD {
            assert!(names("withheldFromRemote").contains(&n), "Claude Code sends {n}");
        }
        assert!(withheld("https_proxy") && withheld("Anthropic_Api_Key"), "whatever their case");
    }
}
