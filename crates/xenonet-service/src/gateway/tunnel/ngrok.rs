//! ngrok, signed in, run as XenoNet's child on the owner's domain if named.

use super::{Child, ChildAsk, Kind, Line, Run, Tool};
use crate::gateway::actor_gateway::normal_host;
use xenonet_text::json;
use xenonet_text::text::{display, truthy};

static NGROK: Tool = Tool {
    name: "ngrok",
    version: "--version",
    places: |platform| match platform {
        "darwin" => &["/opt/homebrew/bin/ngrok", "/usr/local/bin/ngrok"],
        "linux" => &["/usr/local/bin/ngrok", "/usr/bin/ngrok", "/snap/bin/ngrok"],
        _ => &[],
    },
};

pub(super) const KIND: Kind = Kind {
    id: "ngrok",
    label: "ngrok",
    through: "ngrok",
    short: "Your ngrok domain",
    tool: Some(&NGROK),
    stable: true,
    asks_name: None,
    asks_host: Some("optional"),
    needs: "Needs your authtoken added: ngrok config add-authtoken <token>.",
    note: Some("Add your ngrok domain so the address stays the same."),
    docs: Some("https://ngrok.com/docs/agent/"),
    caller: None,
    run: Run::Child(Child { args, read, settings: None }),
};

fn args(ask: &ChildAsk<'_>) -> Vec<String> {
    let mut a = vec!["http".to_string(), format!("127.0.0.1:{}", ask.port)];
    // Its inspector keeps each request, tokens and all, on a local page
    // that any program on this computer can read.
    a.extend(["--inspect=false", "--log", "stdout", "--log-format", "json"].map(String::from));
    if let Some(h) = ask.host {
        a.extend(["--url".to_string(), format!("https://{h}")]);
    }
    a
}

/// A line of ngrok's log, a JSON object with its level (`lvl`), its words
/// (`msg`) and an error (`err`, "<nil>" for none).
fn read(line: &str) -> Line {
    let Ok(o) = json::parse(line) else { return Line { msg: line.into(), ..Default::default() } };
    let msg = || o.get("msg").filter(|m| !m.is_null()).map_or_else(|| line.to_string(), display);
    if o["msg"] == "started tunnel" && truthy(o.get("url")) {
        let url = display(&o["url"]);
        return Line { msg: format!("started {url}"), host: normal_host(Some(&url)), ready: true, error: false };
    }
    let err = o.get("err").filter(|e| truthy(Some(e)) && *e != "<nil>").map(display);
    if err.is_some() || o["lvl"] == "eror" || o["lvl"] == "crit" {
        return Line { msg: err.unwrap_or_else(msg), error: true, ..Default::default() };
    }
    Line { msg: msg(), ..Default::default() }
}
