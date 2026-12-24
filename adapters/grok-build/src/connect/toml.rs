//! Just enough TOML to add and take out one MCP server in Grok Build's
//! config.toml and leave the rest of the file as it is. `grok mcp add`
//! rewrites the whole file and drops its comments, so XenoNet edits the
//! text itself.
//!
//! XenoNet's server is two tables, `[mcp_servers.<name>]` and
//! `[mcp_servers.<name>.env]`, each line of them a string or a list of
//! strings, written as JSON writes them (which TOML reads the same). It
//! finds its tables by their headers, takes out the lines from each header
//! to the next, and writes its own at the end. A server of that name
//! written another way is one XenoNet doesn't edit.
//!
//! Grok writes the same values its own way whenever it saves the file: a
//! list of more than one over several lines, and a string with a quote or a
//! backslash in it (a path on Windows) in single quotes. Both are read.

use serde_json::{Map, Value};
use xenonet_text::json::stringify;
use xenonet_text::text::{is_space, trim, DOT, SPACE};

/// A pattern compiled once. A settings file's white space and line ends
/// are JS's, not Unicode's, so `\s` and `.` are spelled out.
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        R.get_or_init(|| regex::Regex::new(&$p).expect("a pattern that compiles"))
    }};
}

// A key as a header or a key line has it: bare, or quoted.
fn toml_key(k: &str) -> String {
    if !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        k.to_string()
    } else {
        stringify(&Value::String(k.into()), 0)
    }
}

/// The dotted parts of a header or a key (mcp_servers."xenonet-dev".env),
/// unquoted, or None when they don't read as one.
pub fn key_parts(text: &str) -> Option<Vec<String>> {
    let s = trim(text);
    let b = s.as_bytes();
    let mut parts = Vec::new();
    let mut i = 0;
    let skip = |i: &mut usize| {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b'\t') {
            *i += 1;
        }
    };
    while i < b.len() {
        skip(&mut i);
        match b.get(i) {
            Some(q @ (b'"' | b'\'')) => {
                let end = s[i + 1..].find(*q as char)? + i + 1;
                parts.push(s[i + 1..end].to_string());
                i = end + 1;
            }
            _ => {
                let n = s[i..].bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-').count();
                if n == 0 {
                    return None;
                }
                parts.push(s[i..i + n].to_string());
                i += n;
            }
        }
        skip(&mut i);
        if i < b.len() {
            if b[i] != b'.' {
                return None;
            }
            i += 1;
            if i >= b.len() {
                return None;
            }
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// A line of the file: the table it's in, whether it's a header, and its
/// key and value when it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub header: bool,
    pub path: Vec<String>,
    pub key: Option<Vec<String>>,
    pub value: Option<String>,
}

/// The file's lines. A line inside a multi-line string (""" or ''') is one
/// of its value's, and so is one inside a list, whose first line has the
/// whole list as its value.
pub fn toml_lines(text: &str) -> Vec<Line> {
    let header = re!(format!(r"^[{SPACE}]*\[\[?([^\[\]#]+)\]\]?[{SPACE}]*(#{DOT}*)?$"));
    let pair = re!(format!(r"^[{SPACE}]*([^=#{SPACE}][^=#]*?)[{SPACE}]*=[{SPACE}]*({DOT}*)$"));
    let mut out = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut open: Option<&str> = None;
    let mut list: Option<usize> = None;
    for line in text.split('\n') {
        let bare = line.strip_suffix('\r').unwrap_or(line);
        if let Some(q) = open {
            out.push(Line { text: line.into(), header: false, path: path.clone(), key: None, value: None });
            if bare.matches(q).count() % 2 == 1 {
                open = None;
            }
            continue;
        }
        if let Some(at) = list {
            let whole = out[at].value.get_or_insert_with(String::new);
            whole.push('\n');
            whole.push_str(bare);
            if !list_open(whole) {
                list = None;
            }
            out.push(Line { text: line.into(), header: false, path: path.clone(), key: None, value: None });
            continue;
        }
        let parts = header.captures(bare).and_then(|h| key_parts(&h[1]));
        if let Some(parts) = parts {
            path = parts;
            out.push(Line { text: line.into(), header: true, path: path.clone(), key: None, value: None });
            continue;
        }
        let m = pair.captures(bare);
        let key = m.as_ref().and_then(|m| key_parts(&m[1]));
        let value = key.as_ref().and_then(|_| m.as_ref().map(|m| m[2].to_string()));
        if value.as_deref().is_some_and(list_open) {
            list = Some(out.len());
        } else if let Some(v) = &value {
            for q in ["\"\"\"", "'''"] {
                if v.matches(q).count() % 2 == 1 {
                    open = Some(q);
                }
            }
        }
        out.push(Line { text: line.into(), header: false, path: path.clone(), key, value });
    }
    out
}

// The quotes a string that text begins with is in: one, or three.
fn quotes(text: &str) -> Option<&'static str> {
    ["\"\"\"", "'''", "\"", "'"].into_iter().find(|q| text.starts_with(q))
}

// The string text begins with, its quotes included, and what comes after
// it, whether or not XenoNet reads that kind. None when it has no end.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let q = quotes(text)?;
    let mut at = q.len();
    loop {
        let rest = text.get(at..)?;
        if rest.starts_with(q) {
            break;
        }
        let c = rest.chars().next()?;
        at += c.len_utf8();
        if c == '\\' && q.starts_with('"') {
            at += text[at..].chars().next()?.len_utf8();
        }
    }
    at += q.len();
    if q.len() == 3 {
        // Up to two quotes of the string's own can touch the closing three.
        at += text[at..].bytes().take(2).take_while(|b| *b == q.as_bytes()[0]).count();
    }
    Some(text.split_at(at))
}

// The string text begins with, and what comes after it: in double quotes, as
// JSON reads it, or in single quotes (one or three), as it is. None for
// anything else, a """ string among them, which nothing here writes.
fn string(text: &str) -> Option<(String, &str)> {
    let q = quotes(text).filter(|q| *q != "\"\"\"")?;
    let (whole, rest) = quoted(text)?;
    if q == "\"" {
        let Value::String(s) = xenonet_text::json::parse(whole).ok()? else { return None };
        return Some((s, rest));
    }
    Some((whole[q.len()..whole.len() - q.len()].to_string(), rest))
}

// Text without the white space, line ends and comments it begins with.
fn past(text: &str) -> &str {
    let mut t = text.trim_start_matches(is_space);
    while t.starts_with('#') {
        t = t.find('\n').map_or("", |n| &t[n..]).trim_start_matches(is_space);
    }
    t
}

// Whether a value is a list whose end hasn't come yet: brackets still open,
// outside its strings and comments.
fn list_open(value: &str) -> bool {
    let mut t = trim(value);
    if !t.starts_with('[') {
        return false;
    }
    let mut depth = 0;
    while let Some(c) = past(t).chars().next() {
        t = past(t);
        if let Some(q) = quotes(t) {
            // Only a string in three quotes can go on to the next line.
            let Some((_, rest)) = quoted(t) else { return q.len() == 3 };
            t = rest;
            continue;
        }
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return false;
        }
        t = &t[c.len_utf8()..];
    }
    true
}

fn is_server(path: &[String], name: &str) -> bool {
    path.first().map(String::as_str) == Some("mcp_servers") && path.get(1).map(String::as_str) == Some(name)
}

/// Whether a file names server `name` in a form XenoNet doesn't edit: a
/// key for it outside its own tables.
pub fn foreign_server(text: &str, name: &str) -> bool {
    toml_lines(text).iter().any(|l| !l.header && !is_server(&l.path, name) && l.key.as_ref().is_some_and(|k| is_server(&[l.path.clone(), k.clone()].concat(), name)))
}

/// The file without server `name`'s tables (its own and its sub-tables),
/// each from its header to the next table's; the rest as it was. Comments
/// right above the next table, or at the end of the file, are yours (XenoNet
/// writes none), so they stay.
pub fn without_server(text: &str, name: &str) -> String {
    let mut kept = Vec::new();
    let mut dropping = false;
    // The comments, and the blank lines after them, since the last line of
    // the table being dropped.
    let mut above: Vec<String> = Vec::new();
    for l in toml_lines(text) {
        if l.header {
            dropping = is_server(&l.path, name);
            if !dropping {
                kept.append(&mut above);
            }
            above.clear();
        }
        if !dropping {
            kept.push(l.text);
        } else if trim(&l.text).starts_with('#') || (trim(&l.text).is_empty() && !above.is_empty()) {
            above.push(l.text);
        } else if !trim(&l.text).is_empty() {
            above.clear();
        }
    }
    kept.append(&mut above);
    kept.join("\n")
}

fn json_text(s: &str) -> String {
    stringify(&Value::String(s.into()), 0)
}

/// Server `name` as XenoNet writes it: its command and arguments, then its
/// environment.
pub fn server_toml(name: &str, command: &str, args: &[String], env: &[(String, String)]) -> String {
    let head = format!("mcp_servers.{}", toml_key(name));
    let args: Vec<String> = args.iter().map(|a| json_text(a)).collect();
    let mut lines = vec![format!("[{head}]"), format!("command = {}", json_text(command)), format!("args = [{}]", args.join(", ")), String::new(), format!("[{head}.env]")];
    lines.extend(env.iter().map(|(k, v)| format!("{} = {}", toml_key(k), json_text(v))));
    lines.join("\n")
}

/// The file with server `name` written as given, in place of the one there
/// was, at the end after a blank line. Err when the file names it in a
/// form XenoNet doesn't edit.
pub fn with_server(text: &str, name: &str, command: &str, args: &[String], env: &[(String, String)]) -> Result<String, String> {
    if foreign_server(text, name) {
        return Err(format!("it names mcp_servers.{name} in a form XenoNet doesn't edit"));
    }
    let without = without_server(text, name);
    let rest = without.trim_end_matches(is_space);
    let gap = if rest.is_empty() { String::new() } else { format!("{rest}\n\n") };
    Ok(format!("{gap}{}\n", server_toml(name, command, args, env)))
}

// A value as XenoNet or Grok writes them: a string, or a list of strings;
// None for any other.
fn value(text: &str) -> Option<Value> {
    let t = trim(text);
    let Some(mut t) = t.strip_prefix('[') else {
        let (s, rest) = string(t)?;
        return past(rest).is_empty().then_some(Value::String(s));
    };
    let mut list = Vec::new();
    loop {
        t = past(t);
        if let Some(rest) = t.strip_prefix(']') {
            return past(rest).is_empty().then_some(Value::Array(list));
        }
        let (s, rest) = string(t)?;
        list.push(Value::String(s));
        t = past(rest);
        // A comma, which the last one can have too.
        t = match t.strip_prefix(',') {
            Some(rest) => rest,
            None if t.starts_with(']') => t,
            None => return None,
        };
    }
}

/// Every MCP server a file names in tables of its own
/// (`[mcp_servers.<name>]` and `[mcp_servers.<name>.env]`), as JSON has
/// them: `{ mcp_servers: { <name>: { command, args, url, enabled, env } } }`,
/// each part only when it's written in a form XenoNet reads (a string, or a
/// list of strings, as it or Grok writes them; true or false). What the MCP-info
/// catalog reads of Grok Build's settings.
pub fn mcp_servers(text: &str) -> Value {
    let mut servers = Map::new();
    for l in toml_lines(text) {
        if l.path.first().map(String::as_str) != Some("mcp_servers") || l.path.len() < 2 {
            continue;
        }
        let Value::Object(server) = servers.entry(l.path[1].clone()).or_insert_with(|| Value::Object(Map::new())) else { continue };
        let (false, Some(key), Some(v)) = (l.header, &l.key, &l.value) else { continue };
        let key: Vec<&str> = l.path[2..].iter().chain(key.iter()).map(String::as_str).collect();
        match key.as_slice() {
            [k @ ("command" | "args" | "url")] => {
                if let Some(v) = value(v) {
                    server.insert((*k).into(), v);
                }
            }
            ["enabled"] => match trim(v) {
                "true" => {
                    server.insert("enabled".into(), Value::Bool(true));
                }
                "false" => {
                    server.insert("enabled".into(), Value::Bool(false));
                }
                _ => {}
            },
            ["env", k] => {
                if let Some(v @ Value::String(_)) = value(v) {
                    if let Value::Object(env) = server.entry("env").or_insert_with(|| Value::Object(Map::new())) {
                        env.insert((*k).into(), v);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Map::new();
    out.insert("mcp_servers".into(), Value::Object(servers));
    Value::Object(out)
}

/// A settings file the MCP-info catalog reads, as JSON has it: a
/// config.toml (Grok Build's) as the MCP servers it names, the rest JSON;
/// {} for one that isn't there or doesn't read.
pub fn read_settings(file: Option<&str>) -> Value {
    let Some(text) = file.and_then(|f| std::fs::read(f).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()) else { return Value::Object(Map::new()) };
    // By its name's extension exactly.
    if file.is_some_and(|f| std::path::Path::new(f).extension().is_some_and(|e| e == "toml")) {
        return mcp_servers(&text);
    }
    xenonet_text::json::parse(&text).unwrap_or_else(|_| Value::Object(Map::new()))
}

/// Server `name` as the file has it: { command, args, env } from its
/// tables (a part it doesn't have is null; one it has in a form XenoNet
/// doesn't write is left out), or None when it has none.
pub fn read_server(text: &str, name: &str) -> Option<Value> {
    let lines: Vec<Line> = toml_lines(text).into_iter().filter(|l| is_server(&l.path, name)).collect();
    if !lines.iter().any(|l| l.header && l.path.len() == 2) {
        return None;
    }
    let mut server = Map::new();
    for k in ["command", "args", "env"] {
        server.insert(k.into(), Value::Null);
    }
    // A part in a form XenoNet doesn't write: the key goes.
    let set = |m: &mut Map<String, Value>, k: &str, v: Option<Value>| match v {
        Some(v) => {
            m.insert(k.into(), v);
        }
        None => {
            m.remove(k);
        }
    };
    for l in &lines {
        let (false, Some(key), Some(v)) = (l.header, &l.key, &l.value) else { continue };
        let key: Vec<&str> = l.path[2..].iter().chain(key.iter()).map(String::as_str).collect();
        match key.as_slice() {
            [k @ ("command" | "args")] => set(&mut server, k, value(v)),
            ["env", k] => {
                let mut env = match server.get("env") {
                    Some(Value::Object(e)) => e.clone(),
                    _ => Map::new(),
                };
                set(&mut env, k, value(v));
                server.insert("env".into(), Value::Object(env));
            }
            ["env"] => set(&mut server, "env", None),
            _ => {}
        }
    }
    // The keys in a fixed order.
    let mut ordered = Map::new();
    for k in ["command", "args", "env"] {
        if let Some(v) = server.remove(k) {
            ordered.insert(k.into(), v);
        }
    }
    Some(Value::Object(ordered))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MINE: &str = "[mcp_servers.xenonet]\ncommand = \"/bin/xenonet\"\nargs = [\"mcp\"]\n\n[mcp_servers.xenonet.env]\nXENONET_PORT = \"47840\"";

    #[test]
    fn keys_and_lines() {
        assert_eq!(key_parts(r#"mcp_servers."xenonet-dev" . env"#), Some(vec!["mcp_servers".into(), "xenonet-dev".into(), "env".into()]));
        assert_eq!(key_parts("a.'b c'"), Some(vec!["a".into(), "b c".into()]));
        assert_eq!((key_parts("a."), key_parts("a b"), key_parts("1, 2")), (None, None, None));
        let lines = toml_lines("x = \"\"\"\n[not.a.header]\n\"\"\"\n[cli]\ninstaller = \"internal\"");
        assert_eq!(lines.iter().map(|l| l.header).collect::<Vec<_>>(), [false, false, false, true, false]);
        assert_eq!(lines[4].path, ["cli"]);
    }

    #[test]
    fn a_server_in_and_out_with_the_rest_as_it_was() {
        let text = "# my settings\n[cli]\ninstaller = \"internal\" # kept\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let env = [("XENONET_PORT".to_string(), "47840".to_string())];
        let with = with_server(text, "xenonet", "/bin/xenonet", &["mcp".into()], &env).unwrap();
        assert_eq!(with, format!("{}\n\n{MINE}\n", text.trim_end()));
        assert_eq!(read_server(&with, "xenonet"), Some(json!({ "command": "/bin/xenonet", "args": ["mcp"], "env": { "XENONET_PORT": "47840" } })));
        assert_eq!(read_server(&with, "other"), Some(json!({ "command": "x", "args": null, "env": null })));
        assert_eq!(with_server(&with, "xenonet", "/bin/xenonet", &["mcp".into()], &env).unwrap(), with, "again, the same");
        assert_eq!(without_server(&with, "xenonet").trim_end(), text.trim_end());
        assert_eq!(read_server(text, "xenonet"), None);
        assert_eq!(
            with_server("", "xenonet-dev", "/x", &["mcp".into(), "console".into()], &[]).unwrap(),
            "[mcp_servers.xenonet-dev]\ncommand = \"/x\"\nargs = [\"mcp\", \"console\"]\n\n[mcp_servers.xenonet-dev.env]\n"
        );
        assert_eq!(
            read_server("[mcp_servers.xenonet]\ncommand = \"\"\"long\"\"\"\nenv = { A = \"b\" }", "xenonet"),
            Some(json!({ "args": null })),
            "a form it doesn't read is left out"
        );
    }

    #[test]
    fn comments_above_the_next_table_or_at_the_end_stay() {
        let text = format!("[cli]\nx = 1\n\n{MINE}\n\n# my own server\n# and why\n\n[mcp_servers.other]\ncommand = \"x\"\n");
        assert_eq!(without_server(&text, "xenonet"), "[cli]\nx = 1\n\n# my own server\n# and why\n\n[mcp_servers.other]\ncommand = \"x\"\n");
        assert_eq!(without_server(&format!("[cli]\n{MINE}\n\n# later\n"), "xenonet"), "[cli]\n# later\n");
        // One inside XenoNet's own tables goes with them.
        assert_eq!(without_server(&MINE.replace("\n\n", "\n# in between\n\n"), "xenonet"), "");
    }

    #[test]
    fn a_server_written_another_way_is_left_alone() {
        for text in ["[mcp_servers]\nxenonet = { command = \"x\" }", "mcp_servers.xenonet.command = \"x\""] {
            assert!(foreign_server(text, "xenonet"), "{text}");
            assert!(with_server(text, "xenonet", "/x", &[], &[]).is_err());
        }
        assert!(!foreign_server(MINE, "xenonet") && !foreign_server("[mcp_servers]\nother = {}", "xenonet"));
    }

    // What Grok Build 1.0.116 made of the file when it saved it (grok mcp
    // add), with XenoNet's server on Windows in it.
    const SAVED_BY_GROK: &str = "[mcp_servers.xenonet]\ncommand = 'C:\\Program Files\\XenoNet\\xenonet.exe'\nargs = [\n    \"mcp\",\n    \"console\",\n]\n\n[mcp_servers.xenonet.env]\nXENONET_PORT = \"47840\"\n\n[mcp_servers.one]\ncommand = \"node\"\nargs = [\n    'say \"hi\"',\n    '''it's \"\\''',\n    \"#a, ]\",\n    \"[mcp_servers.x]\",\n]\nenabled = true\n";

    #[test]
    fn values_as_grok_saves_them() {
        let server = read_server(SAVED_BY_GROK, "xenonet").unwrap();
        assert_eq!(server["command"], serde_json::json!("C:\\Program Files\\XenoNet\\xenonet.exe"));
        assert_eq!((&server["args"], &server["env"]), (&serde_json::json!(["mcp", "console"]), &serde_json::json!({ "XENONET_PORT": "47840" })));
        let one = &mcp_servers(SAVED_BY_GROK)["mcp_servers"]["one"];
        assert_eq!(one, &serde_json::json!({ "command": "node", "args": ["say \"hi\"", "it's \"\\", "#a, ]", "[mcp_servers.x]"], "enabled": true }));
        // Taking a server out takes the whole of its list.
        let left = without_server(SAVED_BY_GROK, "one");
        assert!(left.ends_with("XENONET_PORT = \"47840\"\n"), "{left}");
        // Writing it again puts XenoNet's in place of what Grok saved.
        let again = with_server(SAVED_BY_GROK, "xenonet", "/x", &["mcp".into()], &[]).unwrap();
        assert!(again.starts_with("[mcp_servers.one]") && again.ends_with("[mcp_servers.xenonet]\ncommand = \"/x\"\nargs = [\"mcp\"]\n\n[mcp_servers.xenonet.env]\n"), "{again}");
    }

    #[test]
    fn a_list_goes_on_until_its_end() {
        assert_eq!(value("[ # none\n\"a\", # one ]\n 'b' ]  # done"), Some(serde_json::json!(["a", "b"])));
        assert!(list_open("[") && list_open("[\"]\",") && list_open("[ # ]") && list_open("[[1, 2],"));
        assert!(!list_open("[]") && !list_open("[[1], [2]]") && !list_open("\"[\"") && !list_open("'['"));
        // A bracket in a string of a kind XenoNet doesn't read is still no
        // bracket: the list ends, and the tables after it are seen.
        for own in ["\"\"\"a [ b\"\"\"", "\"\"\"a \"[\"\"\"\"", "\"\\U0001F600 [\"", "'''['''", "'\\['"] {
            assert!(!list_open(&format!("[{own}]")) && list_open(&format!("[{own},")), "{own}");
            let text = format!("[mcp_servers.one]\nargs = [{own}]\n\n{MINE}");
            assert_eq!(read_server(&text, "xenonet"), read_server(MINE, "xenonet"), "{own}");
        }
        assert!(list_open("[\"\"\"a ]") && !list_open("[\"a") && !list_open("['a"));
        for bad in ["[\"a\" \"b\"]", "[1]", "\"a\" b", "\"\"\"a\"\"\"", "'a", "{ a = 1 }", ""] {
            assert_eq!(value(bad), None, "{bad}");
        }
        assert_eq!(value("'''a''''"), Some(serde_json::json!("a'")));
    }

    #[test]
    fn every_server_as_json_has_them() {
        let text = "[cli]\nx = 1\n[mcp_servers.lib]\ncommand = \"node\"\nargs = [\"a\"]\nenabled = true\n[mcp_servers.lib.env]\nTOKEN = \"t\"\nN = 5\n[mcp_servers.remote]\nurl = \"https://example.com\"\nenabled = no\ntimeout = 30\n";
        assert_eq!(
            mcp_servers(text),
            serde_json::json!({ "mcp_servers": { "lib": { "command": "node", "args": ["a"], "enabled": true, "env": { "TOKEN": "t" } }, "remote": { "url": "https://example.com" } } })
        );
        assert_eq!(mcp_servers("[mcp_servers]\nlib = { command = \"x\" }"), serde_json::json!({ "mcp_servers": {} }));
        assert_eq!(read_settings(None), serde_json::json!({}));
    }
}
