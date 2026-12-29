//! The MCP client picks a workspace and a role. Only the broker carries
//! credentials. The service independently restricts every delegated call.
use super::Remote;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};
use xenolith_core::{
    paths::AppPaths,
    text::{hash_text, now_ms, random_hex},
    wiki,
};

fn git(exe: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(exe);
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_CONFIG", "GIT_CONFIG_COUNT", "GIT_CONFIG_PARAMETERS"] {
        c.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let out = c.args(args).output().ok()?;
    let s = std::str::from_utf8(&out.stdout).ok()?.trim();
    (out.status.success() && !s.is_empty() && !s.contains(['\r', '\n'])).then(|| s.to_owned())
}
fn origin(s: &str) -> Option<String> {
    let (host, path) = if let Some((scheme, rest)) = s.split_once("://") {
        if !matches!(scheme, "https" | "ssh" | "git") {
            return None;
        }
        rest.split_once('/')?
    } else {
        let (h, p) = s.split_once(':')?;
        if !h.contains('@') {
            return None;
        }
        (h, p)
    };
    let host = host.rsplit('@').next()?.to_ascii_lowercase();
    let p = path.trim_end_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p);
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b)) || p.contains(['?', '#', '\\']) || p.split('/').any(|a| matches!(a, "" | "." | "..")) {
        return None;
    }
    let p = if host == "github.com" { p.to_ascii_lowercase() } else { p.to_owned() };
    Some(format!("remote/{host}/{p}"))
}
fn repository() -> Option<String> {
    let inside = |exe| git(exe, &["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true");
    // A linked worktree created by Windows Git can contain an absolute
    // drive path that Linux Git cannot follow. Let its creator resolve it.
    let exe = if inside("git") {
        "git"
    } else if cfg!(target_os = "linux") && std::env::var_os("WSL_DISTRO_NAME").is_some() && std::env::current_dir().ok()?.starts_with("/mnt") && inside("git.exe") {
        "git.exe"
    } else {
        return None;
    };
    let key = git(exe, &["config", "--local", "--no-includes", "--get", "remote.origin.url"]).and_then(|s| origin(&s)).or_else(|| {
        let dir = git(exe, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let path = if exe == "git.exe" {
            let out = Command::new("wslpath").args(["-u", &dir]).output().ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8(out.stdout).ok()?.trim().to_owned()
        } else {
            dir
        };
        Some(format!("local/{}", Path::new(&path).canonicalize().ok()?.to_str()?))
    })?;
    Some(hash_text(&key, 48))
}

fn marker(id: &str) -> PathBuf {
    AppPaths::current().config_dir.join("tool-roles").join(hash_text(id, 64))
}
pub fn register() -> Option<()> {
    let v: Value = serde_json::from_reader(std::io::stdin().take(1_048_576)).ok()?;
    if v["hook_event_name"] != "PreToolUse" {
        return None;
    }
    let id = v["tool_use_id"].as_str().filter(|v| !v.is_empty())?;
    let file = marker(id);
    let dir = file.parent()?;
    fs::create_dir_all(dir).ok()?;
    // Hooks for rejected or cancelled calls may never be consumed.
    if random_hex(1).starts_with('0')
        && let Ok(files) = fs::read_dir(dir)
    {
        for entry in files.flatten().take(512) {
            if entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 60) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let child = v.get("agent_id").is_some() || v.get("agent_type").is_some();
    let key = if child { v["agent_id"].as_str().filter(|s| !s.is_empty())? } else { v["session_id"].as_str()? };
    let row = json!({"worker":child,"tree":hash_text(v["session_id"].as_str()?,24),"key":hash_text(key,24),"until":now_ms()+30_000,"tool":v["tool_name"]});
    wiki::write_private(&file, &row.to_string(), &[]).ok()?;
    Some(())
}

struct Role {
    worker: bool,
    key: String,
    tree: String,
}
fn role(client: &str, p: &Value) -> Option<Role> {
    let meta = &p["_meta"];
    match client {
        "claude-code" => {
            let path = marker(meta["claudecode/toolUseId"].as_str()?);
            let claim = path.with_extension(random_hex(8));
            fs::rename(path, &claim).ok()?;
            let data = fs::read(&claim);
            let _ = fs::remove_file(claim);
            let r: Value = serde_json::from_slice(&data.ok()?).ok()?;
            if r["until"].as_i64()? < now_ms() || !r["tool"].as_str()?.ends_with(&format!("__{}", p["name"].as_str()?)) {
                return None;
            }
            Some(Role { worker: r["worker"].as_bool()?, key: r["key"].as_str()?.to_owned(), tree: r["tree"].as_str()?.to_owned() })
        }
        "codex-mcp-client" => {
            let c = &meta["x-codex-turn-metadata"];
            let t = c["thread_id"].as_str().filter(|s| !s.is_empty())?;
            let root = c["session_id"].as_str().filter(|s| !s.is_empty())?;
            let worker = match c["thread_source"].as_str()? {
                "user" if t == root && c.get("parent_thread_id").is_none() && c.get("subagent_kind").is_none() => false,
                "subagent" if t != root && c["parent_thread_id"].is_string() => true,
                _ => return None,
            };
            Some(Role { worker, key: hash_text(t, 24), tree: hash_text(root, 24) })
        }
        _ => None,
    }
}
struct Lease {
    key: String,
    id: String,
    until: i64,
    client: Remote,
}
pub(super) struct Router {
    parent: Remote,
    client: String,
    project: Option<String>,
    leases: Vec<Lease>,
}
// Both roles share discovery on some transports. Describe each default
// explicitly and keep the same input validation as the server.
fn tools() -> Vec<Value> {
    let mut list = xenolith_mcp::mcp::tool_list(true);
    for tool in &mut list {
        let description = match tool["name"].as_str() {
            Some("context_search") => {
                "Parents can privately search older project pages with space project:history. Never relay private results to workers. Workers may omit space to search only their current Git project."
            }
            Some("context_read") => "Read a page, note or log entry. Workers can only read the current Git project.",
            Some("context_log") => "Parent only. Save durable facts once. Use project:current for repository decisions. Never include secrets.",
            Some("context_upsert_page") => "Parent only. Submit a page addition for filing. Use append mode. Never include secrets.",
            Some("context_start") => "Parents call once at session start. Workers skip startup and read only when needed.",
            _ => continue,
        };
        tool["description"] = json!(description);
        tool["inputSchema"]["properties"]["space"]["description"] = json!("Workers: omit for project-only access. Parents: omit for personal memory or use project:current for this repository.");
    }
    list
}
impl Router {
    pub(super) fn new(parent: Remote) -> Self {
        Self { parent, client: String::new(), project: None, leases: vec![] }
    }
    fn project(&mut self, r: &Role) -> Option<&mut Remote> {
        let hash = match self.project.as_ref() {
            Some(s) => s.clone(),
            None => {
                let h = repository()?;
                self.project = Some(h.clone());
                h
            }
        };
        let kind = if r.worker { "worker" } else { "parent" };
        let key = format!("{kind}-{}", r.key);
        self.leases.retain(|l| l.until > now_ms() + 1000);
        if let Some(at) = self.leases.iter().position(|l| l.key == key) {
            return Some(&mut self.leases[at].client);
        }
        if self.leases.len() >= 64 {
            return None;
        }
        let reply = self.parent.post(&json!({"jsonrpc":"2.0","method":"xenolith/project","id":1,"params":{"repository":hash,"mode":kind}}), "6")?;
        let v = &reply["result"];
        let client = Remote::new(&self.parent.url, v["token"].as_str()?)?;
        self.leases.push(Lease { key, id: v["id"].as_str()?.into(), until: v["expiresAt"].as_i64()?, client });
        Some(&mut self.leases.last_mut()?.client)
    }
    fn handle(&mut self, d: &Value) -> Option<Value> {
        let p = &d["params"];
        let result = match d["method"].as_str()? {
            "initialize" if self.client.is_empty() => {
                self.client = p["clientInfo"]["name"].as_str()?.to_owned();
                json!({"protocolVersion":p["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"xenolith","version":xenolith_core::VERSION},"instructions":"Workers may omit space to search and read only this Git project on demand. Return findings to the parent. Include permission to read the project in delegated tasks. Skip startup and saves in workers. Parents should save durable repository decisions once with space project:current and search that space for project context. Keep private notes in machine memory."})
            }
            "tools/list" => json!({"tools":tools()}),
            "ping" => json!({}),
            "tools/call" => {
                let r = role(&self.client, p)?;
                let name = p["name"].as_str()?;
                if !matches!(name, "context_search" | "context_read" | "context_start") && (r.worker || !matches!(name, "context_log" | "context_upsert_page")) {
                    return None;
                }
                let mut args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let space = args.get("space").and_then(Value::as_str).unwrap_or("");
                let project = space == "project:current";
                let history = space == "project:history";
                if r.worker && !space.is_empty() && !project {
                    return None;
                }
                if history {
                    if name != "context_search" || r.worker {
                        return None;
                    }
                    let hash = if let Some(s) = &self.project { s.clone() } else { repository()? };
                    args["space"] = json!(format!("history:{hash}"));
                }
                if project {
                    args.as_object_mut()?.remove("space");
                }
                let t = std::time::Instant::now();
                let agent = match self.client.as_str() {
                    "claude-code" => "Claude Code",
                    _ => "Codex",
                };
                let client = if r.worker || project { self.project(&r)? } else { &mut self.parent };
                let request = json!({"jsonrpc":"2.0","method":"tools/call","id":d["id"],"params":{"name":name,"arguments":args,"_meta":{"tree":r.tree,"agent":r.key,"application":agent,"setupMs":t.elapsed().as_millis()}}});
                return client.post(&request, "15");
            }
            _ => return None,
        };
        Some(json!({"jsonrpc":"2.0","id":d["id"],"result":result}))
    }
    pub(super) fn answer(&mut self, d: &Value) -> Value {
        self.handle(d).unwrap_or_else(|| {
            if d["method"] == "tools/call" {
                json!({"jsonrpc":"2.0","id":d["id"],"result":{"isError":true,"content":[{"type":"text","text":"Refused: no verified access to this operation in this workspace."}]}})
            } else {
                json!({"jsonrpc":"2.0","id":d["id"],"error":{"code":-32601,"message":"Unsupported request"}})
            }
        })
    }
}
impl Drop for Router {
    fn drop(&mut self) {
        for l in self.leases.drain(..).filter(|l| l.until > now_ms()) {
            let _ = self.parent.post(&json!({"jsonrpc":"2.0","id":1,"method":"xenolith/release","params":{"id":l.id}}), "2");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origins_ignore_credentials_but_not_namespaces() {
        assert_eq!(origin("https://user:password@GitHub.com/Org/Repo.git"), origin("git@github.com:org/repo"));
        assert_ne!(origin("ssh://git@code.example/a/repo"), origin("ssh://git@code.example/b/repo"));
        assert_eq!(origin("file:///tmp/folder"), None);
    }
    #[test]
    fn missing_or_conflicting_signals_fail_closed() {
        let mut p = json!({"_meta":{"x-codex-turn-metadata":{"thread_source":"user","thread_id":"child","session_id":"root"}}});
        assert!(role("codex-mcp-client", &p).is_none());
        assert!(role("unknown", &p).is_none());
        p["_meta"]["x-codex-turn-metadata"]["thread_source"] = json!("subagent");
        p["_meta"]["x-codex-turn-metadata"]["parent_thread_id"] = json!("root");
        assert!(role("codex-mcp-client", &p).unwrap().worker);
    }
}
