//! Tailscale Funnel: `tailscale funnel --bg`, a setting of Tailscale's own
//! that it keeps across restarts, for the gateway's /mcp alone.

use super::{version_in, Found, Kind, Run, Tool, Tunnel};
use crate::gateway::actor_gateway::normal_host;
use serde_json::{json, Value};
use std::time::Duration;
use xenonet_os::sync::Locked;
use xenonet_text::json;

static TAILSCALE: Tool = Tool {
    name: "tailscale",
    version: "version",
    places: |platform| match platform {
        "darwin" => &["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"],
        "linux" => &["/usr/bin/tailscale", "/usr/local/bin/tailscale"],
        "win32" => &["C:\\Program Files\\Tailscale\\tailscale.exe"],
        _ => &[],
    },
};

pub(super) const KIND: Kind = Kind {
    id: "tailscale",
    label: "Tailscale Funnel",
    through: "Tailscale Funnel",
    short: "Your computer's tailnet name",
    tool: Some(&TAILSCALE),
    stable: true,
    asks_name: None,
    asks_host: None,
    needs: "Needs Tailscale signed in, with Funnel allowed for this computer in your tailnet's policy.",
    note: Some("Funnel puts the gateway's /mcp alone on the internet, and makes this computer's tailnet name public. Rename it in Tailscale first if the name says too much."),
    docs: Some("https://tailscale.com/docs/features/tailscale-funnel"),
    caller: None,
    run: Run::Funnel,
};

/// `tailscale status --json` as the gateway needs it.
pub fn tailscale_self(text: &str) -> Value {
    let Ok(s) = json::parse(text) else { return json!({ "up": false, "why": "Tailscale's status isn't JSON" }) };
    let state = s.get("BackendState").and_then(Value::as_str);
    let version = s.get("Version").map(xenonet_text::text::display).and_then(|v| version_in(&v));
    if state != Some("Running") {
        let why = match state {
            Some("NeedsLogin") => "Tailscale isn't signed in on this computer".to_string(),
            Some("Stopped") => "Tailscale is turned off on this computer".to_string(),
            Some("NeedsMachineAuth") => "this computer waits for your approval in Tailscale's admin console".to_string(),
            Some("InUseOtherUser") => "another user of this computer is signed in to Tailscale".to_string(),
            Some("Starting" | "NoState") => "Tailscale is still starting".to_string(),
            Some(st) => format!("Tailscale is {}", st.to_lowercase()),
            None => "Tailscale is not running".to_string(),
        };
        return json!({ "up": false, "version": version, "why": why });
    }
    let me = &s["Self"];
    let mut caps: Vec<String> = me["CapMap"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    caps.extend(me["Capabilities"].as_array().cloned().unwrap_or_default().iter().map(xenonet_text::text::display));
    let funnel = caps.iter().any(|c| c == "funnel" || c.starts_with("https://tailscale.com/cap/funnel"));
    json!({ "up": true, "version": version, "host": normal_host(me["DNSName"].as_str()), "funnel": funnel })
}

/// The one path Funnel publishes: the actor gateway's MCP endpoint. The
/// network's routes and A2A stay off the internet.
pub const FUNNEL_PATH: &str = "/mcp";

/// The command that has Funnel publish the gateway's `/mcp` alone.
pub fn funnel_args(port: u16) -> Vec<String> {
    ["funnel", "--bg", "--yes", "--set-path", FUNNEL_PATH, &format!("http://127.0.0.1:{port}{FUNNEL_PATH}")].iter().map(ToString::to_string).collect()
}

/// What `tailscale funnel status --json` serves on port 443 of this
/// computer's name: nothing, the gateway's `/mcp` alone (on the internet,
/// or the tailnet only), the gateway's whole port as an older XenoNet set
/// it up ("wide", which XenoNet narrows), something else at one path
/// (which Repair may replace), or other paths beside the gateway's, which
/// Funnel would put on the internet with it. `public` lists the paths on
/// the internet.
pub fn funnel_of(conf: &Value, host: &str, port: u16) -> Value {
    let hp = format!("{host}:443");
    let handlers = conf.get("Web").and_then(|w| w.get(&hp)).and_then(|w| w.get("Handlers")).and_then(Value::as_object).cloned().unwrap_or_default();
    let mounts: Vec<String> = handlers.keys().cloned().collect();
    let funnel = conf.get("AllowFunnel").and_then(|a| a.get(&hp)) == Some(&json!(true));
    let public = if funnel { mounts.clone() } else { Vec::new() };
    if handlers.is_empty() {
        return json!({ "state": "none", "public": public });
    }
    let proxy = |m: &str| handlers.get(m).and_then(|h| h.get("Proxy")).filter(|p| !p.is_null()).map(xenonet_text::text::display);
    let to_us = |m: &str, path: &str| proxy(m).is_some_and(|p| p.replacen("localhost", "127.0.0.1", 1).trim_end_matches('/') == format!("http://127.0.0.1:{port}{path}"));
    let ours = |m: &str| (m == FUNNEL_PATH && to_us(m, FUNNEL_PATH)) || (m == "/" && to_us(m, ""));
    if mounts.iter().any(|m| !ours(m)) {
        if mounts.len() > 1 {
            return json!({ "state": "shared", "target": mounts.join(", "), "public": public });
        }
        return json!({ "state": "elsewhere", "target": proxy("/").unwrap_or_else(|| mounts[0].clone()), "public": public });
    }
    let state = if handlers.contains_key("/") {
        "wide"
    } else if funnel {
        "ours"
    } else {
        "tailnet"
    };
    json!({ "state": state, "public": public })
}

impl Tunnel {
    // The Tailscale command to use: the one whose version is the running
    // Tailscale's. An older command beside a newer Tailscale can set Funnel
    // up so that its name never reaches the internet's DNS.
    pub(super) async fn matching(&self) -> (Option<Found>, Option<Value>, Option<String>) {
        let found = self.tool(&TAILSCALE).await;
        if found.is_empty() {
            return (None, None, Some("XenoNet can't find Tailscale on this computer".into()));
        }
        let mut me = None;
        for t in &found {
            let out = self.host.run(&t.path, &["status".into(), "--json".into()], Duration::from_secs(5)).await;
            if xenonet_text::text::trim(&out.stdout).is_empty() {
                continue;
            }
            me = Some(tailscale_self(&out.stdout));
            break;
        }
        let Some(me) = me else { return (None, None, Some("Tailscale didn't answer: is it running?".into())) };
        let version = me["version"].as_str();
        let bin = found.iter().find(|t| t.version.is_some() && t.version.as_deref() == version).cloned().unwrap_or_else(|| found[0].clone());
        self.inner.locked().tailscale_bin = Some((self.host.now(), bin.clone()));
        if me["up"] != json!(true) {
            let why = xenonet_text::text::display(&me["why"]);
            return (Some(bin), Some(me), Some(why));
        }
        if !me["host"].is_string() {
            return (Some(bin), Some(me), Some("Tailscale didn't say this computer's name: turn on MagicDNS and HTTPS certificates for your tailnet".into()));
        }
        (Some(bin), Some(me), None)
    }

    // What Funnel serves now, and the paths it puts on the internet, kept
    // for the view.
    async fn funnel_now(&self, bin: &Found, host: &str) -> Value {
        let out = self.host.run(&bin.path, &["funnel".into(), "status".into(), "--json".into()], Duration::from_secs(5)).await;
        let conf = json::parse(if out.stdout.is_empty() { "{}" } else { &out.stdout }).unwrap_or_else(|_| json!({}));
        let f = funnel_of(&conf, host, self.port);
        self.inner.locked().public = Some(f["public"].clone());
        f
    }

    async fn funnel_off(&self, bin: &Found) {
        let out = self.host.run(&bin.path, &["funnel".into(), "--yes".into(), "--https=443".into(), "off".into()], Duration::from_secs(10)).await;
        if !out.ok {
            let why = if out.stderr.trim().is_empty() { out.stdout.trim().to_string() } else { out.stderr.trim().to_string() };
            (self.hooks.log)("gateway.tunnel", &format!("tailscale funnel off failed: {why}"));
        }
    }

    pub(super) async fn funnel_up(&self, take_over: bool) {
        if self.inner.locked().state.0 != "up" {
            self.set_state("starting", Some("setting up Tailscale Funnel".into()));
        }
        // matching() names the tool and its status whenever it gives no
        // reason it can't go on.
        let (bin, me) = match self.matching().await {
            (Some(bin), Some(me), None) => (bin, me),
            (_, _, why) => return self.set_state("failed", why),
        };
        let host = me["host"].as_str().unwrap_or("").to_string();
        (self.hooks.on_host)(&host);
        if me["funnel"] != json!(true) {
            return self.set_state(
                "failed",
                Some("your tailnet doesn't allow Funnel for this computer yet: allow it in the tailnet's access controls (Tailscale's Funnel guide says how), then Repair".into()),
            );
        }
        let mut f = self.funnel_now(&bin, &host).await;
        if f["state"] == "shared" {
            return self.set_state("failed", Some(format!("Tailscale already serves other paths on this computer's port 443 ({}), and Funnel would put them on the internet with the gateway: pick another tunnel, or move them", xenonet_text::text::display(&f["target"]))));
        }
        if f["state"] == "elsewhere" && !take_over {
            return self.set_state(
                "failed",
                Some(format!(
                    "Tailscale Funnel on this computer already forwards to {}, not to this XenoNet's gateway: Repair points it here instead",
                    xenonet_text::text::display(&f["target"])
                )),
            );
        }
        if f["state"] != "ours" {
            // The whole port, as an older XenoNet published it, or what
            // Repair replaces: cleared first, so /mcp is all that's left.
            if f["state"] == "wide" || f["state"] == "elsewhere" {
                self.funnel_off(&bin).await;
            }
            let out = self.host.run(&bin.path, &funnel_args(self.port), Duration::from_secs(20)).await;
            let said = format!("{}\n{}", out.stdout, out.stderr);
            if let Some(link) = said.split_whitespace().find(|w| w.starts_with("https://login.tailscale.com/")) {
                return self.set_state("failed", Some(format!("Tailscale asks you to allow Funnel for this computer at {link}; then Repair")));
            }
            f = self.funnel_now(&bin, &host).await;
            if f["state"] != "ours" {
                let last = xenonet_text::text::trim(&said).split('\n').next_back().filter(|l| !l.is_empty()).unwrap_or("it said nothing").to_string();
                return self.set_state("failed", Some(format!("tailscale funnel didn't take: {last}")));
            }
            (self.hooks.log)("gateway.tunnel", &format!("Tailscale Funnel forwards {host}{FUNNEL_PATH} alone to port {}", self.port));
        }
        self.set_state("up", None);
    }

    // Turns Funnel off, if what it serves is this gateway alone.
    pub(super) async fn funnel_down(&self) {
        let (bin, me, _) = self.matching().await;
        let (Some(bin), Some(host)) = (bin, me.as_ref().and_then(|m| m["host"].as_str().map(str::to_string))) else { return };
        let f = self.funnel_now(&bin, &host).await;
        if f["state"] == "ours" || f["state"] == "tailnet" || f["state"] == "wide" {
            self.funnel_off(&bin).await;
        }
        self.inner.locked().public = None;
    }
}
