//! What an MCP server on the map is (the McpInfo core, over `info` and
//! `discovery`), without its configuration or credentials.
//! Collecting a catalog is `info`'s state machine; this answers what
//! it asks: Codex's word on the server, and the
//! server's own, by starting the one already configured and listing what it
//! offers (never calling a tool, reading a resource or signing in). The
//! demo's catalogs are made up.
//!
//! The listing is a small MCP client of its own, over a program's standard
//! input and output or Streamable HTTP.
//! Codex is asked through the app-server the map's Codex reader runs
//! (State::codex_request); while that's pending, as Codex not answering.

use crate::{discovery, info};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use xenonet_api::cores::{McpInfo, State, R};
use xenonet_os::fx;
use xenonet_os::sync::Locked;
use xenonet_text::time::now_ms;

/// A settings file the catalog reads, as JSON: {} for one that isn't
/// there or doesn't read. The composition gives the one that reads each
/// app's format (Grok Build's config.toml as the MCP servers it names).
pub type ReadSettings = fn(Option<&str>) -> Value;

pub struct Catalog {
    state: Arc<dyn State>,
    read: ReadSettings,
    settings: Value,
    version: String,
    cache: Mutex<HashMap<String, Value>>,
    pending: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

// What collecting reads of the settings, and of each session.
fn settings_of(c: &Value) -> Value {
    json!({ "claudeConfigFile": c.get("claudeConfigFile"), "claudeDesktopDir": c.get("claudeDesktopDir"), "homeDir": c.get("homeDir"), "grokHome": c.get("grokHome") })
}

fn session_of(s: &Value) -> Value {
    json!({ "id": s.get("id"), "app": s.get("app"), "title": s.get("title"), "status": s.get("status"), "cwd": s.get("cwd"), "mcp": s.get("mcp") })
}

impl Catalog {
    pub fn new(config: &Value, version: &str, state: Arc<dyn State>, read: ReadSettings) -> Self {
        Catalog { state, read, settings: settings_of(config), version: version.into(), cache: Mutex::new(HashMap::new()), pending: Mutex::new(HashMap::new()) }
    }

    async fn collect(&self, server: &str, sessions: &[Value]) -> Value {
        let mut read = |f: Option<&str>| (self.read)(f);
        let sessions: Vec<Value> = sessions.iter().map(session_of).collect();
        let (mut c, mut next) = info::begin(server, &sessions, &self.settings, now_ms(), &mut read);
        loop {
            let answer = match next {
                info::Next::Done(r) => return r,
                info::Next::Request { method, params } => match self.state.codex_request(method, params).await {
                    Ok(v) => info::Answer::Ok(v),
                    Err(e) => info::Answer::Failed { name: None, code: Some(json!(e.code.unwrap_or_else(|| "unavailable".into()))) },
                },
                info::Next::Discover(spec) => match discover(&spec, &self.version).await {
                    Ok(found) => info::Answer::Ok(found),
                    Err((name, code)) => info::Answer::Failed { name, code },
                },
            };
            (c, next) = info::step(c, answer, &self.settings, &mut read);
        }
    }
}

#[async_trait]
impl McpInfo for Catalog {
    async fn get(&self, server: &str, sessions: &Value, refresh: bool) -> R<Value> {
        let hit = || self.cache.locked().get(server).cloned().filter(|h| info::fresh(h["checkedAt"].as_f64().unwrap_or(0.0), now_ms()));
        if !refresh {
            if let Some(h) = hit() {
                return Ok(h);
            }
        }
        // One collection a server at a time: an ask meanwhile gets its result.
        let lock = self.pending.locked().entry(server.to_string()).or_default().clone();
        let was_busy = lock.try_lock().is_err();
        let _one = lock.lock().await;
        if was_busy {
            if let Some(h) = self.cache.locked().get(server).cloned() {
                return Ok(h);
            }
        }
        let r = self.collect(server, sessions.as_array().map_or(&[][..], Vec::as_slice)).await;
        self.cache.locked().insert(server.to_string(), r.clone());
        Ok(r)
    }

    fn demo(&self, server: &str) -> R<Value> {
        Ok(info::demo_mcp_info(server, now_ms()))
    }
}

/// Why a listing failed: the error's name and code, as the catalog reads it.
type Why = (Option<String>, Option<Value>);

fn why(name: &str, code: Option<Value>) -> Why {
    (Some(name.into()), code)
}

/// The newest revision with a handshake, which is asked for first: every
/// server that still answers `initialize` answers this or an older one.
const HANDSHAKE: &str = "2025-11-25";
/// The first revision with none: each request says who asks, in its _meta.
const MODERN: &str = "2026-07-28";
/// JSON-RPC's codes a server that dropped the handshake refuses it with
/// (method not found, and the revision's own unsupported version).
const NO_HANDSHAKE: [i64; 2] = [-32601, -32022];

/// One MCP connection: a request and its answer.
#[async_trait]
trait Channel: Send {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, Why>;
    async fn notify(&mut self, method: &str);
    /// The revision agreed on, which HTTP names in a header from then on.
    fn agreed(&mut self, _version: &str) {}
    async fn close(&mut self);
}

struct Stdio {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    out: BufReader<tokio::process::ChildStdout>,
    buf: Vec<u8>,
    id: u64,
}

#[async_trait]
impl Channel for Stdio {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, Why> {
        self.id += 1;
        let id = self.id;
        let line = format!("{}\n", xenonet_text::json::stringify(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), 0));
        self.stdin.write_all(line.as_bytes()).await.map_err(|_| why("Error", None))?;
        let wait = async {
            loop {
                let Some(l) = xenonet_os::lines::next_line(&mut self.out, &mut self.buf).await else { return Err(why("Error", Some(json!("ECONNRESET")))) };
                let Ok(msg) = xenonet_text::json::parse(&l) else { continue };
                // The server asking something of its own (roots, sampling):
                // this client offers nothing.
                if msg.get("method").is_some() {
                    if let Some(rid) = msg.get("id") {
                        let no = json!({ "jsonrpc": "2.0", "id": rid, "error": { "code": -32601, "message": "Method not found" } });
                        let _ = self.stdin.write_all(format!("{}\n", xenonet_text::json::stringify(&no, 0)).as_bytes()).await;
                    }
                    continue;
                }
                if msg.get("id").and_then(Value::as_u64) != Some(id) {
                    continue;
                }
                return answer_of(&msg);
            }
        };
        tokio::time::timeout(Duration::from_millis(u64::from(discovery::TIMEOUT_MS)), wait).await.unwrap_or_else(|_| Err(why("McpError", Some(json!(-32001)))))
    }

    async fn notify(&mut self, method: &str) {
        let line = format!("{}\n", xenonet_text::json::stringify(&json!({ "jsonrpc": "2.0", "method": method }), 0));
        let _ = self.stdin.write_all(line.as_bytes()).await;
    }

    async fn close(&mut self) {
        let _ = self.stdin.shutdown().await;
        let _ = self.child.kill().await;
    }
}

fn answer_of(msg: &Value) -> Result<Value, Why> {
    match msg.get("error") {
        Some(e) => Err(why("McpError", e.get("code").cloned())),
        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
    }
}

struct Http {
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
    version: Option<String>,
    id: u64,
}

/// Server-Sent Events as they come: each one's data, once a blank line
/// ends it. A line ends with LF, CRLF or CR (servers differ).
#[derive(Default)]
struct Events {
    buf: Vec<u8>,
    data: Vec<String>,
}

impl Events {
    fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(end) = self.buf.iter().position(|b| matches!(b, b'\n' | b'\r')) {
            // A CR at the end may be half of a CRLF still coming.
            if self.buf[end] == b'\r' && end + 1 == self.buf.len() {
                break;
            }
            let after = end + if self.buf[end..].starts_with(b"\r\n") { 2 } else { 1 };
            let line = String::from_utf8_lossy(&self.buf[..end]).into_owned();
            self.buf.drain(..after);
            if let Some(d) = line.strip_prefix("data:") {
                self.data.push(d.strip_prefix(' ').unwrap_or(d).to_string());
            } else if line.is_empty() && !self.data.is_empty() {
                out.push(std::mem::take(&mut self.data).join("\n"));
            }
        }
        out
    }
}

/// The answer to `id` in a message, or in a batch of them.
fn answer_in(text: &str, id: u64) -> Option<Result<Value, Why>> {
    let messages = match xenonet_text::json::parse(text).ok()? {
        Value::Array(a) => a,
        v => vec![v],
    };
    // An error that couldn't name the request has a null id, or none.
    let ours = |m: &&Value| m.get("id").and_then(Value::as_u64) == Some(id) || (m.get("error").is_some() && m.get("id").is_none_or(Value::is_null));
    messages.iter().find(ours).map(answer_of)
}

impl Http {
    fn headers(&self) -> Vec<(String, String)> {
        let mut headers = self.headers.clone();
        if let Some(s) = &self.session {
            headers.push(("mcp-session-id".into(), s.clone()));
        }
        if let Some(v) = &self.version {
            headers.push(("mcp-protocol-version".into(), v.clone()));
        }
        headers
    }

    async fn post(&mut self, body: Value, id: Option<u64>) -> Result<Value, Why> {
        let lost = |_| why("TypeError", None);
        let mut req = xenonet_os::net::client()
            .post(&self.url)
            .timeout(Duration::from_millis(u64::from(discovery::TIMEOUT_MS)))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        for (k, v) in self.headers() {
            req = req.header(k, v);
        }
        if self.version.as_deref() == Some(MODERN) {
            req = req.header("mcp-method", body["method"].as_str().unwrap_or(""));
        }
        let mut res = req.body(xenonet_text::json::stringify(&body, 0)).send().await.map_err(lost)?;
        let status = res.status();
        let header = |k: &str| res.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        if !status.is_success() {
            // A refusal can carry the JSON-RPC error that says why.
            let failed = || why("StreamableHTTPError", Some(json!(status.as_u16())));
            if status != 400 && status != 404 {
                return Err(failed());
            }
            let text = res.text().await.unwrap_or_default();
            return match id.and_then(|id| answer_in(&text, id)) {
                Some(Err(said)) => Err(said),
                _ => Err(failed()),
            };
        }
        if let Some(s) = header("mcp-session-id") {
            self.session = Some(s);
        }
        let Some(id) = id else { return Ok(Value::Null) };
        if header("content-type").is_some_and(|t| t.contains("text/event-stream")) {
            // Read only as far as the answer: a server may hold the stream
            // open after it.
            let mut events = Events::default();
            while let Some(chunk) = res.chunk().await.map_err(lost)? {
                if let Some(answer) = events.feed(&chunk).iter().find_map(|e| answer_in(e, id)) {
                    return answer;
                }
            }
            return Err(why("Error", None));
        }
        answer_in(&res.text().await.map_err(lost)?, id).unwrap_or_else(|| Err(why("Error", None)))
    }
}

#[async_trait]
impl Channel for Http {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, Why> {
        self.id += 1;
        let id = self.id;
        self.post(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), Some(id)).await
    }

    async fn notify(&mut self, method: &str) {
        let _ = self.post(json!({ "jsonrpc": "2.0", "method": method }), None).await;
    }

    fn agreed(&mut self, version: &str) {
        self.version = Some(version.to_string());
    }

    // A server with sessions keeps one until it's told, or for as long as
    // it likes: a refresh every half minute would leave it many.
    async fn close(&mut self) {
        if self.session.is_some() {
            let _ = xenonet_os::net::fetch("DELETE", &self.url, &self.headers(), None, Duration::from_secs(2)).await;
        }
    }
}

// getDefaultEnvironment(): what the MCP SDK passes a program it starts.
fn default_env() -> Vec<(String, String)> {
    let names: &[&str] = if cfg!(windows) {
        &["APPDATA", "HOMEDRIVE", "HOMEPATH", "LOCALAPPDATA", "PATH", "PROCESSOR_ARCHITECTURE", "SYSTEMDRIVE", "SYSTEMROOT", "TEMP", "USERNAME", "USERPROFILE", "PROGRAMFILES"]
    } else {
        &["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"]
    };
    names.iter().filter_map(|n| std::env::var(n).ok().filter(|v| !v.starts_with("()")).map(|v| (n.to_string(), v))).collect()
}

/// The program a configured command runs. Windows starts only a .exe by its
/// bare name, and npx, which many servers are started with, is a .cmd
/// there: that's found on PATH first, as a shell would.
fn program(command: &str, path: &str, pathext: Option<&str>, windows: bool, exists: &mut dyn FnMut(&str) -> bool) -> String {
    if !windows || command.contains(['/', '\\']) {
        return command.to_string();
    }
    xenonet_os::paths::on_path(command, path, pathext, true, exists).unwrap_or_else(|| command.to_string())
}

fn open(how: &Value) -> Result<Box<dyn Channel>, Why> {
    match how["kind"].as_str() {
        Some("stdio") => {
            let command = how["command"].as_str().filter(|c| !c.is_empty()).ok_or_else(|| why("Error", None))?;
            let args: Vec<String> = how["args"].as_array().map(|a| a.iter().map(xenonet_text::text::display).collect()).unwrap_or_default();
            let var = |k: &str| std::env::var(k).ok();
            let command = program(command, &var("PATH").unwrap_or_default(), var("PATHEXT").as_deref(), cfg!(windows), &mut |f| std::path::Path::new(f).exists());
            let mut cmd = tokio::process::Command::new(command);
            xenonet_os::process::Background::no_window(cmd.as_std_mut());
            cmd.args(&args)
                .env_clear()
                .envs(default_env())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            if let Some(env) = how["env"].as_object() {
                cmd.envs(fx::env_pairs(env));
            }
            if let Some(cwd) = how["cwd"].as_str().filter(|c| !c.is_empty()) {
                cmd.current_dir(cwd);
            }
            let mut child = cmd.spawn().map_err(|e| why("Error", xenonet_os::fs::code_of(&e).map(|c| json!(c))))?;
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return Err(why("Error", None)) };
            Ok(Box::new(Stdio { child, stdin, out: BufReader::new(stdout), buf: Vec::new(), id: 0 }))
        }
        Some("http") => {
            let headers = how["headers"].as_object().map(|h| h.iter().map(|(k, v)| (k.clone(), xenonet_text::text::display(v))).collect()).unwrap_or_default();
            Ok(Box::new(Http { url: how["url"].as_str().unwrap_or("").to_string(), headers, session: None, version: None, id: 0 }))
        }
        // Server-Sent Events' older transport needs a stream held open
        // beside the requests, which this client doesn't keep.
        _ => Err(why("Error", None)),
    }
}

async fn pages(ch: &mut dyn Channel, meta: Option<&Value>, method: &str, key: &str) -> Result<Vec<Value>, Why> {
    let mut rows = Vec::new();
    let mut cursor: Option<Value> = None;
    for n in 1.. {
        let mut params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        if let Some(m) = meta {
            params["_meta"] = m.clone();
        }
        let page = ch.request(method, params).await?;
        rows.extend(page.get(key).and_then(Value::as_array).cloned().unwrap_or_default());
        let next = page.get("nextCursor").filter(|c| !c.is_null()).cloned();
        if !discovery::another_page(n, rows.len(), cursor.as_ref(), next.as_ref()) {
            break;
        }
        cursor = next;
    }
    Ok(rows)
}

/// discoverMcp(spec): what the server says it offers.
pub async fn discover(spec: &Value, version: &str) -> Result<Value, Why> {
    let how = discovery::transport(spec, &fx::env_map());
    let by_url = how["kind"] != "stdio";
    let mut ch = open(&how)?;
    let talk = async {
        let client = json!({ "name": "xenonet-inspector", "version": version });
        // The handshake first, which a server of either kind may answer,
        // and an old one is known to: a probe before it stops some.
        let asked = ch.request("initialize", json!({ "protocolVersion": HANDSHAKE, "capabilities": {}, "clientInfo": client })).await;
        let (init, meta) = match asked {
            Ok(init) => {
                ch.agreed(init.get("protocolVersion").and_then(Value::as_str).unwrap_or(HANDSHAKE));
                ch.notify("notifications/initialized").await;
                (init, None)
            }
            Err((_, Some(code))) if code.as_i64().is_some_and(|c| NO_HANDSHAKE.contains(&c)) => {
                let meta = json!({
                    "io.modelcontextprotocol/protocolVersion": MODERN,
                    "io.modelcontextprotocol/clientCapabilities": {},
                    "io.modelcontextprotocol/clientInfo": client,
                });
                ch.agreed(MODERN);
                (ch.request("server/discover", json!({ "_meta": meta })).await?, Some(meta))
            }
            Err(e) => return Err(e),
        };
        let (meta, server) = (meta.as_ref(), init.get("serverInfo").or_else(|| init.get("_meta")?.get("io.modelcontextprotocol/serverInfo")));
        let caps = init.get("capabilities").cloned().unwrap_or_else(|| json!({}));
        let has = |k: &str| xenonet_text::text::truthy(caps.get(k));
        let tools = if has("tools") { pages(ch.as_mut(), meta, "tools/list", "tools").await? } else { Vec::new() };
        // A server that offers resources and can't list them still has its
        // tools shown.
        let (resources, templates) = if has("resources") {
            let r = pages(ch.as_mut(), meta, "resources/list", "resources").await.unwrap_or_default();
            let t = pages(ch.as_mut(), meta, "resources/templates/list", "resourceTemplates").await.unwrap_or_default();
            (r, t)
        } else {
            (Vec::new(), Vec::new())
        };
        Ok::<Value, Why>(discovery::found(server, Some(&caps), init.get("instructions"), Value::Array(tools), Value::Array(resources), Value::Array(templates), by_url))
    };
    let out = tokio::time::timeout(Duration::from_millis(u64::from(discovery::SIGNAL_MS)), talk).await.unwrap_or_else(|_| Err(why("AbortError", None)));
    ch.close().await;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_json(f: Option<&str>) -> Value {
        f.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
    }

    #[test]
    fn the_demos_catalog_is_made_up() {
        let c = Catalog::new(&json!({ "homeDir": "/nowhere" }), "0.0.0", Arc::new(xenonet_api::cores::Pending), read_json);
        let d = c.demo("agent-wiki").unwrap();
        assert_eq!(d["server"], "agent-wiki");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_configured_program_is_listed_never_called() {
        // A made-up server: answers initialize and tools/list, line by line.
        let script = r#"while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1.0.0"}}}' ;;
    *'"tools/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"look","description":"Looks","inputSchema":{"type":"object"}}]}}' ;;
  esac
done"#;
        let found = discover(&json!({ "command": "/bin/sh", "args": ["-c", script] }), "0.0.0").await.unwrap();
        assert_eq!(found["tools"][0]["name"], "look");
        assert_eq!(found["serverInfo"]["name"], "fake");
        assert_eq!(found["authStatus"], "unsupported");
        let gone = discover(&json!({ "command": "/no/such/server" }), "0.0.0").await.unwrap_err();
        assert_eq!(gone.1, Some(json!("ENOENT")));
    }

    /// A made-up HTTP server: `answer` says how, from the request's head
    /// (lowercased) and its body. The connection stays open after it, as a
    /// server that keeps its event stream does.
    async fn serve(answer: fn(&str, &Value) -> String) -> (String, Arc<Mutex<Vec<String>>>) {
        use tokio::io::AsyncReadExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut s, _)) = listener.accept().await {
                let mut got = Vec::new();
                let (head, body) = loop {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap();
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let head = head.to_lowercase();
                    let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                    if body.len() >= length {
                        break (head, body.to_string());
                    }
                };
                let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                s.write_all(answer(&head, &body).as_bytes()).await.unwrap();
                log.locked().push(format!("{} {}", head.split(' ').next().unwrap(), body["method"].as_str().unwrap_or("-")));
                open.push(s);
            }
        });
        (url, heard)
    }

    fn json_answer(status: &str, v: &Value) -> String {
        let v = v.to_string();
        format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{v}", v.len())
    }

    // As the Python SDK answers: events whose lines end with CRLF, one the
    // client didn't ask for before the answer, and the stream left open.
    #[tokio::test]
    async fn a_server_over_http_is_heard_as_it_answers() {
        let (url, heard) = serve(|head, m| {
            let known = head.contains("mcp-session-id: s1");
            if head.starts_with("delete") {
                return "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into();
            }
            let result = match m["method"].as_str().unwrap() {
                "initialize" if !known => {
                    json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {}, "resources": {} }, "serverInfo": { "name": "far", "version": "1" } })
                }
                _ if !known || !head.contains("mcp-protocol-version: 2025-06-18") => return json_answer("400 Bad Request", &json!({ "error": "no session, or no version" })),
                "tools/list" => json!({ "tools": [{ "name": "look", "inputSchema": { "type": "object" } }] }),
                "notifications/initialized" => return "HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
                _ => return json_answer("200 OK", &json!({ "jsonrpc": "2.0", "id": m["id"], "error": { "code": -32603, "message": "it broke" } })),
            };
            let said = json!({ "jsonrpc": "2.0", "method": "notifications/message", "params": { "level": "info", "data": "hello" } });
            let answer = json!({ "jsonrpc": "2.0", "id": m["id"], "result": result });
            let events = format!(": a comment\r\n\r\nid: 1\r\ndata:\r\n\r\nevent: message\r\ndata: {said}\r\n\r\nevent: message\r\ndata: {answer}\r\n\r\n");
            format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nmcp-session-id: s1\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{events}\r\n", events.len())
        })
        .await;
        let found = discover(&json!({ "url": url }), "0.0.0").await.unwrap();
        assert_eq!((found["serverInfo"]["name"].clone(), found["tools"][0]["name"].clone()), (json!("far"), json!("look")));
        assert_eq!(found["resources"], json!([]), "resources that can't be listed cost no tools");
        assert_eq!(heard.locked().last().unwrap(), "delete -", "its session is ended");
    }

    // A server of the 2026-07-28 revision alone, as the TypeScript SDK's
    // with `legacy: "reject"` answers.
    #[tokio::test]
    async fn a_server_with_no_handshake_is_listed() {
        let (url, _) = serve(|head, m| {
            let method = m["method"].as_str().unwrap();
            if method == "initialize" {
                return json_answer("400 Bad Request", &json!({ "jsonrpc": "2.0", "id": m["id"], "error": { "code": -32022, "message": "Unsupported protocol version: 2025-11-25", "data": { "supported": ["2026-07-28"] } } }));
            }
            let meta = &m["params"]["_meta"];
            assert!(head.contains("mcp-protocol-version: 2026-07-28") && head.contains(&format!("mcp-method: {method}")), "{head}");
            assert!(meta["io.modelcontextprotocol/protocolVersion"] == "2026-07-28" && meta["io.modelcontextprotocol/clientCapabilities"].is_object(), "{meta}");
            let result = match method {
                "server/discover" => json!({ "supportedVersions": ["2026-07-28"], "capabilities": { "tools": {} }, "resultType": "complete", "_meta": { "io.modelcontextprotocol/serverInfo": { "name": "new", "version": "2" } } }),
                _ => json!({ "tools": [{ "name": "look", "inputSchema": { "type": "object" } }], "resultType": "complete" }),
            };
            json_answer("200 OK", &json!({ "jsonrpc": "2.0", "id": m["id"], "result": result }))
        })
        .await;
        let found = discover(&json!({ "url": url }), "0.0.0").await.unwrap();
        assert_eq!((found["serverInfo"]["name"].clone(), found["tools"][0]["name"].clone()), (json!("new"), json!("look")));
    }

    #[test]
    fn a_command_on_windows_is_found_as_a_shell_finds_it() {
        let mut npx = |f: &str| f.ends_with("npx.CMD");
        assert!(program("npx", "bin", Some(".EXE;.CMD"), true, &mut npx).ends_with("npx.CMD"));
        assert_eq!(program("gone", "bin", None, true, &mut npx), "gone");
        assert_eq!(program("C:\\tools\\npx", "bin", None, true, &mut npx), "C:\\tools\\npx");
        assert_eq!(program("npx", "bin", None, false, &mut npx), "npx");
    }

    #[tokio::test]
    async fn a_refusal_says_its_status() {
        let (url, _) = serve(|_, _| "HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into()).await;
        assert_eq!(discover(&json!({ "url": url }), "0.0.0").await.unwrap_err().1, Some(json!(401)));
    }

    #[test]
    fn events_end_their_lines_as_they_like() {
        for (nl, whole) in [("\n", 2), ("\r\n", 2), ("\r", 1)] {
            let text = format!("data: a{nl}data: b{nl}{nl}event: x{nl}{nl}data:c{nl}{nl}");
            // A byte at a time, as a network may bring them. A CR at the
            // very end waits: an LF may follow.
            let mut events = Events::default();
            let got: Vec<String> = text.bytes().flat_map(|b| events.feed(&[b])).collect();
            assert_eq!(got, ["a\nb", "c"][..whole], "{nl:?}");
        }
    }

    // What this client asks for and reads, held to the specification's own
    // schemas (integrations/mcp/probe.mjs keeps the snapshot).
    #[test]
    fn the_client_speaks_the_specifications_two_revisions() {
        let c: Value = serde_json::from_str(include_str!("../../../integrations/mcp/contract/protocol.json")).unwrap();
        assert_eq!(c["latest"], MODERN, "a newer revision: read what changed, then move MODERN");
        let has = |list: &Value, x: &str| list.as_array().unwrap().iter().any(|v| v == x);
        for (revision, methods) in [(HANDSHAKE, &["initialize", "notifications/initialized"][..]), (MODERN, &["server/discover"][..])] {
            let r = &c["revisions"][revision];
            for m in methods.iter().chain(&["tools/list", "resources/list", "resources/templates/list"]) {
                assert!(has(&r["methods"], m), "{revision} has no {m}");
            }
            for (t, fields) in [
                ("Tool", &["name", "title", "description", "inputSchema", "annotations"][..]),
                ("Resource", &["name", "title", "description", "mimeType", "uri"]),
                ("ResourceTemplate", &["name", "title", "description", "mimeType", "uriTemplate"]),
                ("ToolAnnotations", &["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"]),
                ("Implementation", &["name", "title", "version", "description", "websiteUrl"]),
                ("ListToolsResult", &["tools", "nextCursor"]),
                (if revision == HANDSHAKE { "InitializeResult" } else { "DiscoverResult" }, &["capabilities", "instructions"]),
            ] {
                for f in fields {
                    assert!(has(&r["types"][t]["properties"], f), "{revision}'s {t} has no {f}");
                }
            }
        }
        let modern = &c["revisions"][MODERN];
        assert!(!has(&modern["methods"], "initialize"));
        for k in ["protocolVersion", "clientCapabilities", "clientInfo", "serverInfo"] {
            assert!(has(&modern["metaKeys"], &format!("io.modelcontextprotocol/{k}")), "{k}");
        }
        for code in NO_HANDSHAKE {
            assert!(modern["errorCodes"].as_array().unwrap().contains(&json!(code)), "{code}");
        }
    }

    #[tokio::test]
    async fn a_server_no_one_configured_is_from_what_the_sessions_show() {
        let home = std::env::temp_dir().join(format!("xenonet-integrations-mcp-{}", std::process::id()));
        let c = Catalog::new(&json!({ "homeDir": home, "claudeConfigFile": home.join(".claude.json") }), "0.0.0", Arc::new(xenonet_api::cores::Pending), read_json);
        let sessions = json!([{ "id": "claude:a", "app": "claude", "title": "t", "status": "idle", "mcp": [{ "server": "nowhere", "ts": 5 }] }]);
        let r = c.get("nowhere", &sessions, false).await.unwrap();
        assert_eq!((r["server"].clone(), r["lastCall"].clone(), r["catalog"].clone()), (json!("nowhere"), json!(5), json!(false)));
        assert_eq!(c.get("nowhere", &sessions, false).await.unwrap()["checkedAt"], r["checkedAt"], "fresh for a while");
    }
}
