//! Cloudflare Tunnels, run with `cloudflared` as XenoNet's child: a named
//! one on the owner's domain, or a quick one with a new address each start.

use super::{Child, ChildAsk, Kind, Line, Run, Tool};

static CLOUDFLARED: Tool = Tool {
    name: "cloudflared",
    version: "--version",
    places: |platform| match platform {
        "darwin" => &["/opt/homebrew/bin/cloudflared", "/usr/local/bin/cloudflared"],
        "linux" => &["/usr/bin/cloudflared", "/usr/local/bin/cloudflared"],
        "win32" => &["C:\\Program Files (x86)\\cloudflared\\cloudflared.exe", "C:\\Program Files\\cloudflared\\cloudflared.exe"],
        _ => &[],
    },
};

/// The header Cloudflare's edge sets to the address that called.
const CALLER: Option<&str> = Some("cf-connecting-ip");

/// cloudflared's settings while XenoNet runs it: none. The rules in the
/// owner's own ~/.cloudflared/config.yml win over `--url`, so without a
/// file of XenoNet's a tunnel would put what those rules name on the
/// internet instead of the gateway. An empty file is an error to
/// cloudflared; an empty map isn't.
const NO_SETTINGS: &str = "{}\n";

pub(super) const NAMED: Kind = Kind {
    id: "cloudflare",
    label: "Cloudflare Tunnel",
    through: "a Cloudflare Tunnel",
    short: "A name on your own domain",
    tool: Some(&CLOUDFLARED),
    stable: true,
    asks_name: Some("required"),
    asks_host: Some("required"),
    needs: "Needs a tunnel routed to your domain: cloudflared tunnel create xenonet, then cloudflared tunnel route dns xenonet <address>.",
    note: None,
    docs: Some("https://developers.cloudflare.com/tunnel/concepts/"),
    caller: CALLER,
    run: Run::Child(Child { args: named_args, read, settings: Some(NO_SETTINGS) }),
};

pub(super) const QUICK: Kind = Kind {
    id: "cloudflare-quick",
    label: "Cloudflare quick tunnel",
    through: "a Cloudflare quick tunnel",
    short: "No account; a new address each start",
    tool: Some(&CLOUDFLARED),
    stable: false,
    asks_name: None,
    asks_host: None,
    needs: "Needs only cloudflared, no account.",
    note: Some("Its address changes every start, and each app then needs the new one. Good for a try."),
    docs: Some("https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/"),
    caller: CALLER,
    run: Run::Child(Child { args: quick_args, read, settings: Some(NO_SETTINGS) }),
};

// `tunnel`, its settings file, and no updating itself while it runs.
fn tunnel(ask: &ChildAsk<'_>) -> Vec<String> {
    let mut a = vec!["tunnel".to_string()];
    if let Some(file) = ask.settings {
        a.extend(["--config".to_string(), file.to_string()]);
    }
    a.push("--no-autoupdate".into());
    a
}

fn origin(ask: &ChildAsk<'_>) -> [String; 2] {
    ["--url".into(), format!("http://127.0.0.1:{}", ask.port)]
}

fn named_args(ask: &ChildAsk<'_>) -> Vec<String> {
    let mut a = tunnel(ask);
    a.push("run".into());
    a.extend(origin(ask));
    a.push(ask.name.unwrap_or("").to_string());
    a
}

fn quick_args(ask: &ChildAsk<'_>) -> Vec<String> {
    let mut a = tunnel(ask);
    a.extend(origin(ask));
    a
}

// Cloudflare's own names under trycloudflare.com, never a tunnel's.
const SERVICES: [&str; 2] = ["api", "login"];

// https://([a-z0-9-]+)\.trycloudflare\.com, a quick tunnel's address.
fn address(line: &str) -> Option<String> {
    let rest = &line[line.find("https://")? + 8..];
    let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')).unwrap_or(rest.len());
    let host = &rest[..end];
    let name = host.strip_suffix(".trycloudflare.com")?;
    (!name.is_empty() && !name.contains('.') && !SERVICES.contains(&name)).then(|| host.to_string())
}

/// A line cloudflared wrote: its time, its level and its words, with an
/// `error=` that a warning may carry too. What ends it is written bare,
/// with neither time nor level.
fn read(line: &str) -> Line {
    let msg = line.to_string();
    let level = line.split_whitespace().take(2).find(|w| ["DBG", "INF", "WRN", "ERR", "FTL"].contains(w));
    let error = match level {
        Some(l) => l == "ERR" || l == "FTL",
        None => ["fail", "error", "Error", "cannot", "Cannot"].iter().any(|w| line.contains(w)),
    };
    if error {
        return Line { msg, error, ..Default::default() };
    }
    Line { msg, host: address(line), ready: line.contains("Registered tunnel connection"), error }
}
