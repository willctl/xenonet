//! The xenonet command's arguments (cli/lib/args.js): flags (--flag,
//! --flag=value, --flag value for the flags that take one, --no-flag, -h,
//! -v) anywhere, and the rest in order. Everything after -- is taken as it
//! is. A flag that may come more than once (xenonet actor targets --add …
//! --add …) collects its values.
//!
//! Flags keep the values JS gives them, so the commands read them as the JS
//! does: true, false, a string, or a list of strings for the ones that
//! repeat, under the flag's name in camelCase.

use serde_json::{Map, Value};
use xenonet_api::client::Pick;
use xenonet_text::text::{display, to_number, truthy};

const TAKES_VALUE: &[&str] = &[
    "port",
    "only",
    "limit",
    "dir",
    "instance",
    "seconds",
    "theme",
    "size",
    "out",
    "last",
    "since",
    // xenonet logs
    "component",
    "code",
    // xenonet diagnose
    "model",
    // xenonet refusals
    "provider",
    // xenonet live
    "hours",
    // xenonet runs limits
    "minutes",
    "steps",
    // xenonet actor
    "name",
    "slug",
    "capabilities",
    "heartbeat",
    "product",
    "tokenFile",
    "presence",
    "status",
    "cwd",
    "pid",
    "target",
    "path",
    "count",
    "paths",
    "platform",
    "subject",
    "ref",
    "app",
    "add",
    "remove",
    "wait",
    "replyTo",
    // xenonet mcp assistant, xenonet assistant
    "grant",
    // xenonet gateway
    "tunnel",
    "host",
    // xenonet actor listen
    "exec",
    // xenonet net
    "at",
    "op",
    "on",
    "wake",
    "approve",
    // xenonet start
    "in",
    "mode",
    // xenonet intent
    "project",
    "delegation",
    "arbiter",
];
// Flags that take a value in one command only, because another command
// reads the same name as a switch: xenonet net set --start network, but
// a switch anywhere else.
const TAKES_VALUE_IN: &[(&str, &[&str])] = &[
    ("net", &["start", "network", "relay"]),
    ("cells", &["seen"]),
    ("identity", &["git", "push", "claude", "chatgpt", "mode"]),
    ("start", &["network", "allow", "confine"]),
    ("intent", &["network"]),
];
const REPEATS: &[&str] = &["add", "remove", "paths"];
/// Flags that take the word after them only when it's one of their
/// choices, and are on alone: `--mdns on|off`, and `--mdns` on its own
/// where it's a switch (xenonet net join, invite).
const TAKES_CHOICE: &[(&str, &[&str])] = &[("mdns", &["on", "off"])];

/// The flags given, by name: what JS's `flags` object holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flags(pub Map<String, Value>);

impl Flags {
    /// The flag's value, by its name in camelCase, as `parse` stores it: a
    /// hyphenated name here would never be found, whatever was typed.
    pub fn get(&self, key: &str) -> Option<&Value> {
        debug_assert!(!key.contains('-'), "flags are looked up in camelCase, not as --{key}");
        self.0.get(key)
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.0.insert(key.to_string(), value);
    }

    /// `!!flags.key`
    pub fn on(&self, key: &str) -> bool {
        truthy(self.get(key))
    }

    /// `flags.key === true`
    pub fn is_true(&self, key: &str) -> bool {
        self.get(key) == Some(&Value::Bool(true))
    }

    /// `flags.key === false`
    pub fn is_false(&self, key: &str) -> bool {
        self.get(key) == Some(&Value::Bool(false))
    }

    /// `flags.key !== undefined`
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// The value when `typeof flags.key === "string"`.
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_str)
    }

    /// `flags.key || null`, as text: what a template string makes of it.
    pub fn text(&self, key: &str) -> Option<String> {
        self.get(key).filter(|v| truthy(Some(v))).map(display)
    }

    /// `Number(flags.key)`, NaN when it isn't there.
    pub fn number(&self, key: &str) -> f64 {
        to_number(self.get(key))
    }

    /// `[].concat(flags.key ?? [])`, as text.
    pub fn list(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.iter().map(display).collect(),
            Some(v) => vec![display(v)],
        }
    }

    /// Which XenoNet the flags name, for core/client.js's candidates():
    /// --port (when it's anything), --demo, --dev, and XENONET_PORT.
    pub fn pick(&self) -> Pick {
        Pick {
            port: self.on("port").then(|| self.number("port")),
            demo: self.on("demo"),
            dev: self.on("dev"),
            env_port: std::env::var("XENONET_PORT").ok().filter(|p| !p.is_empty()),
        }
    }
}

/// What `parse` found: the flags, and the other words in order.
#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub flags: Flags,
    pub rest: Vec<String>,
}

// name.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())
pub fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-' {
            if let Some(&n) = chars.peek().filter(|n| n.is_ascii_lowercase()) {
                out.push(n.to_ascii_uppercase());
                chars.next();
                continue;
            }
        }
        out.push(c);
    }
    out
}

// Whether --key takes the word after it, in the command named so far.
// xenonet identity check --push is the hook's switch, though identity rule
// --push takes an account.
fn takes_value(key: &str, command: Option<&String>, sub: Option<&String>) -> bool {
    if key == "push" && command.is_some_and(|c| c == "identity") && sub.is_some_and(|s| s == "check") {
        return false;
    }
    TAKES_VALUE.contains(&key) || TAKES_VALUE_IN.iter().any(|(c, keys)| command.is_some_and(|w| w == c) && keys.contains(&key))
}

pub fn parse(argv: &[String]) -> Parsed {
    let mut flags = Flags::default();
    let mut rest = Vec::new();
    let set = |flags: &mut Flags, key: &str, value: String| {
        if REPEATS.contains(&key) {
            let mut list = match flags.get(key) {
                Some(Value::Array(a)) => a.clone(),
                _ => Vec::new(),
            };
            list.push(Value::String(value));
            flags.set(key, Value::Array(list));
        } else {
            flags.set(key, Value::String(value));
        }
    };
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--" {
            rest.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if a == "-h" {
            flags.set("help", Value::Bool(true));
        } else if a == "-v" {
            flags.set("version", Value::Bool(true));
        } else if let Some(body) = a.strip_prefix("--") {
            // split(/=(.*)/s): the name, and everything after the first =.
            let (k, v) = match body.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (body, None),
            };
            let key = camel(k);
            if let Some(v) = v {
                set(&mut flags, &key, v.to_string());
            } else if takes_value(&key, rest.first(), rest.get(1)) && i + 1 < argv.len() {
                i += 1;
                set(&mut flags, &key, argv[i].clone());
            } else if let Some(next) = argv.get(i + 1).filter(|n| TAKES_CHOICE.iter().any(|(k, choices)| *k == key && choices.contains(&n.as_str()))) {
                set(&mut flags, &key, next.clone());
                i += 1;
            } else if let Some(name) = k.strip_prefix("no-") {
                flags.set(&camel(name), Value::Bool(false));
            } else {
                flags.set(&key, Value::Bool(true));
            }
        } else {
            rest.push(a.clone());
        }
        i += 1;
    }
    Parsed { flags, rest }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    fn flags(v: Value) -> Flags {
        Flags(v.as_object().unwrap().clone())
    }

    // The same cases as test/cli.test.js and test/cli-actor.test.js.
    #[test]
    fn flags_anywhere_values_negations_and_everything_after_dashes() {
        assert_eq!(
            parse(&args(&["doctor", "--only", "claude,codex", "--no-color", "--port=47842", "-h"])),
            Parsed { flags: flags(json!({ "only": "claude,codex", "color": false, "port": "47842", "help": true })), rest: args(&["doctor"]) }
        );
        assert_eq!(parse(&args(&["who", "--json", "src/a.js"])), Parsed { flags: flags(json!({ "json": true })), rest: args(&["who", "src/a.js"]) });
        assert_eq!(parse(&args(&["console", "--instance", "dev", "--", "type:--x"])), Parsed { flags: flags(json!({ "instance": "dev" })), rest: args(&["console", "type:--x"]) });
        assert_eq!(parse(&args(&["--dry-run"])).flags, flags(json!({ "dryRun": true })));
    }

    #[test]
    fn values_and_repeats() {
        let p = parse(&args(&["actor", "targets", "--add", "/a=watches", "--add", "claude:x=spawned", "--remove", "/b", "--replace"]));
        assert_eq!((p.rest, p.flags), (args(&["actor", "targets"]), flags(json!({ "add": ["/a=watches", "claude:x=spawned"], "remove": ["/b"], "replace": true }))));
        assert_eq!(
            parse(&args(&["actor", "heartbeat", "--status", "", "--presence", "idle", "--token-file=x"])).flags,
            flags(json!({ "status": "", "presence": "idle", "tokenFile": "x" }))
        );
        assert_eq!(
            parse(&args(&["actor", "event", "edited", "--paths", "a.ts", "--paths", "b.ts", "--count", "2"])).flags,
            flags(json!({ "paths": ["a.ts", "b.ts"], "count": "2" }))
        );
        // A flag that takes a value, last, has none: it's on.
        assert_eq!(parse(&args(&["agents", "--port"])).flags, flags(json!({ "port": true })));
        // Everything after the first =, and a negation's name in camelCase.
        assert_eq!(parse(&args(&["--a=b=c", "--no-exit-code", "-v"])).flags, flags(json!({ "a": "b=c", "exitCode": false, "version": true })));
        assert_eq!(camel("host-key-alias"), "hostKeyAlias");
        assert_eq!(camel("a-B-c-"), "a-BC-");
    }

    // Every flag a command's help shows with a value takes the word after
    // it, so "--on tower" is tower and not "--on" and a stray word.
    #[test]
    fn the_flags_help_shows_with_a_value_take_one() {
        let net = parse(&args(&["net", "set", "--on", "tower", "--start", "network", "--wake", "network"]));
        assert_eq!((net.rest, net.flags), (args(&["net", "set"]), flags(json!({ "on": "tower", "start": "network", "wake": "network" }))));
        assert_eq!(parse(&args(&["net", "set", "--on", "desk", "--approve", "p1"])).flags, flags(json!({ "on": "desk", "approve": "p1" })));
        let start = parse(&args(&["start", "--on", "desk", "--in", "~/app", "--app", "codex", "--mode", "plan", "fix", "it"]));
        assert_eq!((start.rest, start.flags), (args(&["start", "fix", "it"]), flags(json!({ "on": "desk", "in": "~/app", "app": "codex", "mode": "plan" }))));
        // A start and an intent name the network they go through.
        let start = parse(&args(&["start", "--on", "contractor-vm", "--network", "work", "tidy", "up"]));
        assert_eq!((start.rest, start.flags), (args(&["start", "tidy", "up"]), flags(json!({ "on": "contractor-vm", "network": "work" }))));
        let intent = parse(&args(&["intent", "make", "fix it", "--on", "desk", "--network", "net_home"]));
        assert_eq!((intent.rest, intent.flags), (args(&["intent", "make", "fix it"]), flags(json!({ "on": "desk", "network": "net_home" }))));
        assert_eq!(parse(&args(&["logs", "--component", "service", "--code", "doctor."])).flags, flags(json!({ "component": "service", "code": "doctor." })));
        assert_eq!(parse(&args(&["diagnose", "--model", "m"])).flags, flags(json!({ "model": "m" })));
        assert_eq!(parse(&args(&["refusals", "--provider", "claude"])).flags, flags(json!({ "provider": "claude" })));
        assert_eq!(parse(&args(&["live", "pause", "--hours", "2"])).flags, flags(json!({ "hours": "2" })));
        // --push takes an account for identity rule, and is the hook's switch for identity check.
        let rule = parse(&args(&["identity", "rule", "--git", "nova@example.com", "--push", "nova-dev@github.com"]));
        assert_eq!(rule.flags, flags(json!({ "git": "nova@example.com", "push": "nova-dev@github.com" })));
        let check = parse(&args(&["identity", "check", "--push", "origin", "https://github.com/acme/atlas.git"]));
        assert_eq!((check.rest, check.flags), (args(&["identity", "check", "origin", "https://github.com/acme/atlas.git"]), flags(json!({ "push": true }))));
        // --start is a switch everywhere but net.
        assert_eq!(parse(&args(&["status", "--start", "--demo"])).flags, flags(json!({ "start": true, "demo": true })));
    }

    // The --flags a command's help file shows with a value after them
    // (--on <id>, --start off|you|network|delegate), by command.
    fn flags_with_values_in_help() -> Vec<(String, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands/help");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let command = path.file_stem().unwrap().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&path).unwrap();
            for (at, _) in text.match_indices("--") {
                let after = &text[at + 2..];
                let name: String = after.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect();
                // The word right after it (one space or =, not a column's
                // padding), without the brackets around an optional flag.
                let Some(rest) = after[name.len()..].strip_prefix([' ', '=']) else { continue };
                let word = rest.split(char::is_whitespace).next().unwrap_or("").trim_end_matches([']', ')', ',', '.']);
                let choices = word.contains('|') && word.split('|').all(|w| w.starts_with(|c: char| c.is_ascii_lowercase()) && w.chars().all(char::is_alphanumeric));
                let placeholder = word.starts_with('<') || word == "…" || (word.len() == 1 && word.chars().all(|c| c.is_ascii_alphabetic()));
                if !name.is_empty() && !name.starts_with("no-") && (placeholder || choices) {
                    found.push((command.clone(), name));
                }
            }
        }
        found
    }

    #[test]
    fn every_flag_help_shows_with_a_value_takes_it() {
        let found = flags_with_values_in_help();
        assert!(found.len() > 20, "the help files show flags with values: {found:?}");
        let missed: Vec<String> = found
            .into_iter()
            .filter(|(command, name)| {
                let v = TAKES_CHOICE.iter().find(|(k, _)| *k == camel(name)).map_or("x", |(_, c)| c[0]);
                parse(&args(&[command, &format!("--{name}"), v])).flags.list(&camel(name)) != [v]
            })
            .map(|(command, name)| format!("xenonet {command} --{name}"))
            .collect();
        assert!(missed.is_empty(), "these read the word after them as a value in their help, and the parser doesn't: {missed:?}");
    }

    #[test]
    fn which_xenonet() {
        let f = parse(&args(&["--port", "5000", "--dev"])).flags;
        let p = f.pick();
        assert_eq!((p.port, p.dev, p.demo), (Some(5000.0), true, false));
        // --port with nothing after it is Number(true), as JS has it.
        assert_eq!(parse(&args(&["--port"])).flags.pick().port, Some(1.0));
        assert_eq!(parse(&args(&["--port="])).flags.pick().port, None);
    }
}
