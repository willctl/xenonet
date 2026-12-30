//! Keep the destination beside its token. A client cannot redirect a saved grant
//! or become a local principal when the server is down.
use serde_json::{Value, json};
use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, Stdio};
use xenolith_core::{embed, grants, paths::AppPaths, wiki};

pub mod projects;
#[derive(Debug)]
enum Failure {
    Client,
    Transport(i32),
    Http(u16),
    Protocol,
}
impl Failure {
    fn temporary(&self) -> bool {
        matches!(self, Self::Transport(6 | 7 | 28 | 52 | 55 | 56) | Self::Http(502..=504))
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Client => f.write_str("could not run the HTTPS client"),
            Self::Transport(28) => f.write_str("HTTPS request timed out"),
            Self::Transport(60) => f.write_str("HTTPS certificate verification failed"),
            Self::Transport(n) => write!(f, "HTTPS transport failed (curl {n})"),
            Self::Http(401) => f.write_str("server rejected the app credential (HTTP 401)"),
            Self::Http(n) => write!(f, "server returned HTTP {n}"),
            Self::Protocol => f.write_str("invalid MCP reply"),
        }
    }
}
struct Remote {
    projects: bool,
    url: String,
    token: String,
    session: Option<String>,
}

impl Remote {
    fn new(url: &str, token: &str) -> Option<Self> {
        grants::looks_like_token(token).then_some(())?;
        Self::endpoint(url, token)
    }
    fn endpoint(url: &str, token: &str) -> Option<Self> {
        let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
        if host.is_empty()
            || !host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
            || path.split('/').any(|p| p.is_empty() || matches!(p, "." | "..") || !p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._~-".contains(&c)))
            || path.rsplit('/').next() != Some("mcp")
        {
            return None;
        }
        Some(Self { projects: false, url: url.into(), token: token.into(), session: None })
    }

    fn load() -> Option<Self> {
        let text = std::fs::read_to_string(AppPaths::current().config_dir.join("remote.json")).ok()?;
        let profile: Value = serde_json::from_str(&text).ok()?;
        let mut client = Self::new(profile["url"].as_str()?, profile["token"].as_str()?)?;
        client.projects = profile["projects"] == true;
        Some(client)
    }

    fn post(&mut self, msg: &Value, seconds: &str) -> Option<Value> {
        self.send(msg, seconds).ok()
    }

    // Only the interactive stdio bridge retries. A lost response after a
    // write, a pairing code exchange or a grant request is ambiguous.
    fn interactive(&mut self, msg: &Value) -> Result<Value, Failure> {
        let startup = matches!(msg["method"].as_str(), Some("initialize" | "notifications/initialized" | "tools/list" | "ping"));
        let read = msg["method"] == "tools/call" && matches!(msg["params"]["name"].as_str(), Some("context_search" | "context_read" | "context_start"));
        let timeout = if startup {
            "6"
        } else if read {
            "25"
        } else {
            "60"
        };
        match self.send(msg, timeout) {
            Err(e) if (startup || read) && e.temporary() => {
                eprintln!("xenolith: {e}. Retrying once.");
                std::thread::sleep(std::time::Duration::from_millis(300));
                self.send(msg, timeout)
            }
            other => other,
        }
    }
    fn send(&mut self, msg: &Value, seconds: &str) -> Result<Value, Failure> {
        // As for embeddings, neither the credential nor the message belongs on the command line.
        let data = msg.to_string().replace('\\', "\\\\").replace('"', "\\\"");
        let mut config = format!("header = \"Authorization: Bearer {}\"\ndata-binary = \"{data}\"\n", self.token);
        let mut cmd = Command::new(embed::curl());
        cmd.args([
            "-q",
            "-s",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            seconds,
            "--max-filesize",
            "16777216",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Accept: application/json, text/event-stream",
            "-H",
            "Via: 1.1 xenolith",
            "-w",
            "\n%{http_code}\n%header{mcp-session-id}",
            "-K",
            "-",
            "--url",
            &self.url,
        ]);
        if let Some(id) = &self.session {
            config.push_str(&format!("header = \"Mcp-Session-Id: {id}\"\n"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| Failure::Client)?;
        let sent = child.stdin.take().ok_or(Failure::Client)?.write_all(config.as_bytes());
        let output = child.wait_with_output().map_err(|_| Failure::Client)?;
        if !output.status.success() {
            return Err(Failure::Transport(output.status.code().unwrap_or(-1)));
        }
        if sent.is_err() {
            return Err(Failure::Client);
        }
        let text = String::from_utf8(output.stdout).map_err(|_| Failure::Protocol)?;
        let (rest, session) = text.rsplit_once('\n').ok_or(Failure::Protocol)?;
        let (body, status) = rest.rsplit_once('\n').ok_or(Failure::Protocol)?;
        if status == "202" && msg.get("id").is_none() {
            return Ok(Value::Null);
        }
        if !matches!(status, "200" | "403") {
            return Err(Failure::Http(status.parse().unwrap_or(0)));
        }
        let response: Value = serde_json::from_str(body).map_err(|_| Failure::Protocol)?;
        if response["jsonrpc"] != "2.0" || response.get("id") != Some(msg.get("id").ok_or(Failure::Protocol)?) || (response.get("result").is_none() && response.get("error").is_none()) {
            return Err(Failure::Protocol);
        }
        if msg["method"] == "initialize" && session.len() == 36 && session.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
            self.session = Some(session.into());
        }
        Ok(response)
    }
}

fn configure(url: &str) -> Option<()> {
    if std::io::stdin().is_terminal() {
        return None;
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    let remote = Remote::new(url, line.trim())?;
    save(remote)
}

fn connect(url: &str) -> Option<()> {
    let base = url.trim_end_matches('/');
    let normalized;
    let url = if let Some(authority) = base.strip_prefix("https://").map(|s| s.strip_suffix("/ui").unwrap_or(s)).filter(|s| !s.contains('/')) {
        normalized = format!("https://{authority}/mcp");
        &normalized
    } else {
        base
    };
    let mut remote = Remote::endpoint(url, "")?;
    let dest = AppPaths::current().config_dir.join("remote.json");
    if dest.exists() {
        eprintln!("A connection already exists. Choose another XENOLITH_CONFIG_DIR or use remote configure to replace it.");
        return None;
    }
    eprintln!("Connecting to {url}. In Xenolith Settings choose Connect an app. Paste the one-time app code here and press Enter.");
    let mut code = String::new();
    std::io::stdin().read_line(&mut code).ok()?;
    let code = code.trim();
    let secret = code.strip_prefix("xl_app_")?;
    if secret.len() != 32 || !secret.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    remote.token = code.into();
    let reply = remote.post(&json!({"jsonrpc":"2.0","id":1,"method":"xenolith/connect"}), "15")?;
    let result = &reply["result"];
    let mut client = Remote::new(url, result["token"].as_str()?)?;
    client.projects = result["projects"] == true;
    save(client)?;
    eprintln!(
        "{} Token ID: {}",
        if result["projects"] == true {
            "Automatic Git projects enabled. Use the Xenolith plugin with Claude Code or Codex."
        } else if result["worker"] == true {
            "Project reader connected for up to 24 hours. Use xenolith remote serve in an isolated worker profile."
        } else {
            "Connected for up to 30 days. Use xenolith remote serve for MCP and xenolith remote hook for SessionStart."
        },
        result["id"].as_str().filter(|v| v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).unwrap_or("see xenolith access")
    );
    Some(())
}
fn save(remote: Remote) -> Option<()> {
    let dir = AppPaths::current().config_dir;
    std::fs::create_dir_all(&dir).ok()?;
    wiki::write_private(
        &dir.join("remote.json"),
        &{
            let mut v = json!({"url":remote.url,"token":remote.token});
            if remote.projects {
                v["projects"] = json!(true)
            }
            v.to_string()
        },
        &[],
    )
    .ok()
}

pub fn automatic() -> bool {
    Remote::load().is_some_and(|r| r.projects)
}
fn serve() -> Option<()> {
    let Some(mut remote) = Remote::load() else {
        eprintln!("xenolith: missing or invalid remote profile");
        return None;
    };
    if remote.projects {
        let mut router = projects::Router::new(remote);
        for line in std::io::stdin().lock().lines() {
            let d: Value = serde_json::from_str(&line.ok()?).ok()?;
            if d.get("id").is_some() {
                writeln!(std::io::stdout().lock(), "{}", router.answer(&d)).ok()?;
            }
        }
        return Some(());
    }
    for line in std::io::stdin().lock().lines() {
        let line = line.ok()?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_str(&line).ok()?;
        let reply = match remote.interactive(&msg) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("xenolith: {error}");
                // Keep the transport open after a temporary outage. Return
                // an error for this request, never replay a possible write.
                if error.temporary() && msg["method"] != "initialize" && msg.get("id").is_some() {
                    json!({"jsonrpc":"2.0","id":msg["id"],"error":{"code":-32000,"message":format!("Xenolith unavailable. {error}.")}})
                } else {
                    return None;
                }
            }
        };
        if !reply.is_null() {
            writeln!(std::io::stdout().lock(), "{reply}").ok()?;
        }
    }
    Some(())
}

fn collect() -> Option<String> {
    // Never send the event, working directory or transcript. Leave the page list for context_start.
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"context_start","arguments":{"app":"hook"}}});
    let reply = Remote::load()?.post(&request, "4")?;
    let result = &reply["result"];
    if result["isError"] == true {
        return None;
    }
    let text = result["content"][0]["text"].as_str()?;
    if text.starts_with("Read-only project ") {
        return Some(text.chars().take(300).collect());
    }
    let heading = format!("## {}\n\n", xenolith_core::start::WANTS);
    let mut out = crate::hook::RULES.to_string();
    if let Some((_, rest)) = text.split_once(&heading) {
        out.push_str("\n\n");
        out.push_str(&heading);
        out.extend(rest.split("\n## ").next()?.trim().chars().take(2000));
    }
    Some(out)
}

pub fn run(args: &[String]) -> ! {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["connect", url] => connect(url),
        ["configure", url] => configure(url),
        ["serve"] => std::process::exit(i32::from(serve().is_none())),
        ["hook", "role"] => {
            let _ = projects::register();
            std::process::exit(0)
        }
        ["hook"] if automatic() => crate::hook::run_with(|| {
            Some("Parents: call context_start and save reusable Git decisions in project:current. Give workers explicit permission to read the project as needed. Workers: skip session setup and saves. Return findings to the parent.".into())
        }),
        ["hook"] => crate::hook::run_with(collect),
        ["hook", "stop"] => crate::hook::run_stop(),
        ["hook", ..] => std::process::exit(0),
        _ => crate::usage(),
    };
    if result.is_none() {
        eprintln!("xenolith remote: check the HTTPS /mcp endpoint and grant. Pipe the token to xenolith remote configure <url>.");
        std::process::exit(1)
    }
    std::process::exit(0)
}
