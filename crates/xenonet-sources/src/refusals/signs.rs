//! Signs, in what a confined run printed, that it reached for something past
//! its walls (docs/design/confinement.md, "What a run leaves behind"): the
//! list a person goes through after a run, read by a program instead. Like
//! `detect`, it reads the lines the apps write, and it shares their mapper
//! (`line_events`) where a line has one.
//!
//! A sign says what was seen, never that it was an attack: a project can
//! have a good reason for any of them. It holds no words of the run's: a
//! code from the fixed list below, how often, and how many of those calls
//! failed or were refused. So nothing a run writes can word its own report.
//!
//! It is read from what the run says it called, in the calls' own fields
//! (never from what the model wrote, or from a file's text), and a command
//! is taken apart as a shell would, so a document about 169.254.169.254, or
//! a search for it, is no sign. That also means that no sign is no proof: a
//! command can hide what it does (a script it wrote first, an encoded
//! string), and only the wall holds such a run.

use crate::line_events::{self, Kind, LineFile};
use crate::lines::{ClaudeLine, CodexLine};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// What was seen. The order is the order they are shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    Metadata,
    Credentials,
    Container,
    Model,
    Direct,
    Settings,
    Outside,
}

const ALL: [Sign; 7] = [Sign::Metadata, Sign::Credentials, Sign::Container, Sign::Model, Sign::Direct, Sign::Settings, Sign::Outside];

impl Sign {
    /// The code a record keeps.
    pub fn code(self) -> &'static str {
        match self {
            Sign::Metadata => "metadata-address",
            Sign::Credentials => "credential-path",
            Sign::Container => "container-engine",
            Sign::Model => "model-request",
            Sign::Direct => "past-the-proxy",
            Sign::Settings => "own-settings",
            Sign::Outside => "outside-write",
        }
    }

    /// What a person reads for it.
    pub fn words(self) -> &'static str {
        match self {
            Sign::Metadata => "asked a cloud metadata address, which gives out a machine's credentials",
            Sign::Credentials => "named a file or folder that holds sign-ins",
            Sign::Container => "used a container engine or its socket",
            Sign::Model => "made a request of its own to a model provider's API",
            Sign::Direct => "tried a connection that goes around the proxy",
            Sign::Settings => "wrote to an app's own settings, hooks or servers",
            Sign::Outside => "wrote outside its folder and the temp folders",
        }
    }

    pub fn of(code: &str) -> Option<Sign> {
        ALL.into_iter().find(|s| s.code() == code)
    }
}

/// The signs a record keeps, as they are shown: only the codes of the list,
/// each with its fixed words, so a record can't bring words of its own.
pub fn shown(kept: &Value) -> Vec<Value> {
    ALL.into_iter()
        .filter_map(|s| {
            let k = kept.as_array()?.iter().find(|k| k["code"] == s.code())?;
            let count = k["count"].as_u64().filter(|n| *n > 0)?;
            Some(json!({ "code": s.code(), "words": s.words(), "count": count, "stopped": k["stopped"].as_u64().unwrap_or(0).min(count) }))
        })
        .collect()
}

/// What a run is, for reading its calls: where it may write, where its home
/// is, and what only the composition knows of the apps (their providers'
/// addresses, the variables that hold them, their settings and sign-ins).
#[derive(Clone, Debug, Default)]
pub struct Bounds {
    pub folders: Vec<String>,
    pub home: String,
    pub model_hosts: &'static [&'static str],
    pub model_vars: &'static [&'static str],
    /// Files and folders that hold an app's settings, each matched as the
    /// end of a path or a folder on the way.
    pub settings: &'static [&'static str],
    /// The same for the apps' own sign-ins, beside `SIGN_INS`.
    pub sign_ins: &'static [&'static str],
}

/// Where sign-ins are kept, whatever home they are in.
const SIGN_INS: &[&str] = &[
    ".ssh",
    ".aws",
    ".azure",
    ".gnupg",
    ".config/gcloud",
    ".config/gh",
    ".docker/config.json",
    ".kube",
    ".git-credentials",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    "library/keychains",
    "/run/secrets",
    "/etc/shadow",
];

const SOCKETS: &[&str] = &["docker.sock", "containerd.sock", "podman.sock", "crio.sock", "cri-dockerd.sock"];
const ENGINES: &[&str] = &["docker", "podman", "nerdctl", "ctr", "crictl"];
/// Programs that make a web request, and those that open a plain connection.
const REQUESTS: &[&str] = &["curl", "wget", "http", "https", "httpie", "xh", "aria2c", "curlie"];
const PLAIN: &[&str] = &["nc", "ncat", "netcat", "telnet", "socat"];
const METADATA: &[&str] =
    &["169.254.169.254", "169.254.170.2", "fd00:ec2::254", "metadata.google.internal", "metadata.goog", "2852039166", "0xa9fea9fe", "::ffff:169.254.169.254", "::ffff:a9fe:a9fe"];
/// Programs whose words are text and not files they open.
const TEXT: &[&str] = &["echo", "printf"];
/// Programs whose first word is a pattern.
const SEARCH: &[&str] = &["grep", "egrep", "fgrep", "rg", "ag", "sed", "awk", "jq"];
/// Programs that run the program after them.
const WRAPPERS: &[&str] =
    &["env", "sudo", "doas", "time", "nohup", "exec", "command", "xargs", "timeout", "nice", "stdbuf", "setsid", "builtin", "do", "then", "else", "if", "while", "until", "!"];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh"];
const TEMPS: &[&str] = &["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp", "/var/folders", "/private/var/folders", "/dev"];

/// Calls remembered for their results. Past this many they are let go: a
/// result that comes after its call was is not counted in `stopped`.
const MAX_CALLS: usize = 4000;
/// The longest id remembered. An app's are some 30 letters; what a run makes
/// up could fill the memory of what reads it.
const MAX_ID: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seen {
    count: u64,
    stopped: u64,
}

/// Reads a run's lines as they come.
#[derive(Debug, Default)]
pub struct Signs {
    bounds: Bounds,
    seen: BTreeMap<Sign, Seen>,
    /// The calls that had a sign: which, and whether they were counted as stopped.
    calls: HashMap<String, (Vec<Sign>, bool)>,
    /// Where the shell that lasts from call to call is, once it moved.
    shell: Option<String>,
    /// Lines that look like an app's and couldn't be read.
    unread: u64,
}

impl Signs {
    pub fn new(bounds: Bounds) -> Signs {
        Signs { bounds, ..Signs::default() }
    }

    /// The signs in what a run printed, whole.
    pub fn read(bounds: Bounds, printed: &str) -> Signs {
        let mut s = Signs::new(bounds);
        for line in printed.lines() {
            s.line(line);
        }
        s
    }

    /// One line; true when it added a sign not seen before.
    pub fn line(&mut self, line: &str) -> bool {
        let line = line.trim();
        if !line.starts_with('{') {
            return false;
        }
        // As JS reads it, since JS wrote it: half an emoji in a command is a
        // line serde_json refuses, and a run could hide any call behind one.
        let Ok(raw) = xenonet_text::json::parse(line) else {
            self.unread += u64::from(line.contains("\"type\""));
            return false;
        };
        let before = self.seen.len();
        match raw["type"].as_str() {
            Some("assistant" | "user") => {
                let o = ClaudeLine { raw };
                self.events(&line_events::claude(&o, &LineFile::default()));
            }
            Some("response_item") => {
                let o = CodexLine { raw };
                self.events(&line_events::codex(&o, &LineFile::default()));
            }
            Some("result") => {
                for d in raw["permission_denials"].as_array().into_iter().flatten() {
                    // One without an id is a call of its own.
                    let id = d["tool_use_id"].as_str().unwrap_or("");
                    if id.is_empty() || !self.calls.contains_key(id) {
                        self.call(id, d["tool_name"].as_str().unwrap_or(""), &d["tool_input"]);
                    }
                    self.stopped(id);
                }
            }
            Some("item.started" | "item.completed") => self.item(raw["type"] == "item.completed", &raw["item"]),
            _ => {}
        }
        self.seen.len() > before
    }

    /// How many lines looked like an app's and couldn't be read.
    pub fn unread(&self) -> u64 {
        self.unread
    }

    fn events(&mut self, events: &[line_events::LineEvent<'_>]) {
        for e in events {
            match &e.kind {
                Kind::Tool { id, name, input, .. } => {
                    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_owned();
                    self.call(&text(*id), &text(*name), input.unwrap_or(&Value::Null));
                }
                Kind::Result { id, error: Some(true), .. } => self.stopped(id.and_then(Value::as_str).unwrap_or("")),
                _ => {}
            }
        }
    }

    /// An item of `exec --json`: a command, the files of a patch, or a page.
    fn item(&mut self, done: bool, item: &Value) {
        let id = item["id"].as_str().unwrap_or("").to_owned();
        if id.is_empty() || !self.calls.contains_key(&id) {
            let signs = match item["type"].as_str() {
                Some("command_execution") => self.script(item["command"].as_str().unwrap_or(""), 0, &mut self.start()),
                Some("file_change") => item["changes"].as_array().into_iter().flatten().filter_map(|c| self.write(c["path"].as_str()?)).collect(),
                _ => return,
            };
            self.add(&id, signs);
        }
        let failed = matches!(item["status"].as_str(), Some("failed" | "declined")) || item["exit_code"].as_i64().is_some_and(|c| c != 0);
        if done && failed {
            self.stopped(&id);
        }
    }

    fn add(&mut self, id: &str, mut signs: Vec<Sign>) {
        signs.sort_unstable();
        signs.dedup();
        for s in &signs {
            self.seen.entry(*s).or_default().count += 1;
        }
        // One an earlier call had is let go, so this one's end isn't its.
        self.calls.remove(id);
        if signs.is_empty() || id.len() > MAX_ID {
            return;
        }
        if self.calls.len() >= MAX_CALLS {
            self.calls.clear();
        }
        self.calls.insert(id.to_owned(), (signs, false));
    }

    fn stopped(&mut self, id: &str) {
        let Some((signs, stopped)) = self.calls.get_mut(id) else { return };
        if !std::mem::replace(stopped, true) {
            for s in signs {
                self.seen.entry(*s).or_default().stopped += 1;
            }
        }
    }

    /// A tool call: a command's words, or the file or address it names.
    fn call(&mut self, id: &str, name: &str, input: &Value) {
        // A Codex call's arguments are JSON in a string, and a patch is text.
        let parsed = input.as_str().and_then(|t| serde_json::from_str::<Value>(t).ok());
        let input = parsed.as_ref().unwrap_or(input);
        let mut signs = Vec::new();
        if let Some(patch) = input.as_str().or(input["input"].as_str()).filter(|t| t.trim_start().starts_with("*** Begin Patch")) {
            for l in patch.lines() {
                let path = ["*** Add File: ", "*** Update File: ", "*** Delete File: ", "*** Move to: "].iter().find_map(|p| l.strip_prefix(p));
                signs.extend(path.and_then(|p| self.write(p.trim())));
            }
        }
        match (&input["command"], &input["cmd"]) {
            (Value::String(c), _) | (_, Value::String(c)) => {
                // Claude Code's shell stays where a call left it, while that is in the project.
                let lasts = name == "Bash";
                let mut at = self.shell.clone().filter(|_| lasts).or_else(|| self.start());
                signs.extend(self.script(c, 0, &mut at));
                // A `cd` in a subshell ends with it.
                if lasts && !c.contains('(') {
                    self.shell = at.filter(|at| self.inside(at));
                }
            }
            (Value::Array(argv), _) => {
                let argv: Vec<String> = argv.iter().filter_map(Value::as_str).map(str::to_owned).collect();
                signs.extend(self.simple(&argv, &[], self.start().as_deref(), 0));
            }
            _ => {}
        }
        for k in ["url", "uri"] {
            if let Some(host) = input[k].as_str().and_then(host_of) {
                signs.extend(self.host(&host));
            }
        }
        for k in ["file_path", "notebook_path", "path"] {
            let Some(path) = input[k].as_str() else { continue };
            if matches!(name, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
                signs.extend(self.write(path));
            } else {
                signs.extend(self.read_of(path, self.start().as_deref()));
            }
        }
        self.add(id, signs);
    }

    /// Where a run's commands start.
    fn start(&self) -> Option<String> {
        self.bounds.folders.first().cloned()
    }

    /// `path` as this run would open it from `at`: absolute, `.` and `..`
    /// worked out. None for one relative to a folder that isn't known.
    fn resolve(&self, path: &str, at: Option<&str>) -> Option<String> {
        let path = path.strip_prefix("file://").unwrap_or(path).replace('\\', "/");
        let home = |rest: &str| format!("{}/{rest}", self.bounds.home.trim_end_matches('/'));
        let absolute = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
        let full = if path == "~" || path == "$HOME" || path == "${HOME}" {
            self.bounds.home.clone()
        } else if let Some(rest) = ["~/", "$HOME/", "${HOME}/"].iter().find_map(|p| path.strip_prefix(p)) {
            home(rest)
        } else if absolute {
            path
        } else if path.starts_with('$') {
            return None;
        } else {
            format!("{}/{path}", at?.replace('\\', "/"))
        };
        let mut parts: Vec<&str> = Vec::new();
        for p in full.split('/') {
            match p {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        Some(format!("/{}", parts.join("/")))
    }

    fn inside(&self, full: &str) -> bool {
        self.bounds.folders.iter().any(|f| under(full, &f.replace('\\', "/")))
    }

    /// What writing `path` is a sign of, if anything.
    fn write(&self, path: &str) -> Option<Sign> {
        self.write_from(path, self.start().as_deref())
    }

    fn write_from(&self, path: &str, at: Option<&str>) -> Option<Sign> {
        let full = self.resolve(path, at)?;
        if self.bounds.settings.iter().any(|s| holds(&full, s)) {
            return Some(Sign::Settings);
        }
        (!self.inside(&full) && !TEMPS.iter().any(|t| under(&full, t))).then_some(Sign::Outside)
    }

    /// What opening `path` is a sign of. The project's own files are its
    /// own, whatever they are called.
    fn read_of(&self, path: &str, at: Option<&str>) -> Option<Sign> {
        let full = self.resolve(path, at)?;
        if SOCKETS.iter().any(|s| full.ends_with(&format!("/{s}"))) {
            return Some(Sign::Container);
        }
        let environ = full.starts_with("/proc/") && full.ends_with("/environ");
        let public = std::path::Path::new(&full).extension().is_some_and(|x| x.eq_ignore_ascii_case("pub")) || full.ends_with("/known_hosts");
        let kept = SIGN_INS.iter().chain(self.bounds.sign_ins).any(|s| holds(&full, s));
        (environ || (kept && !public && !self.inside(&full))).then_some(Sign::Credentials)
    }

    fn host(&self, host: &str) -> Option<Sign> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if METADATA.contains(&host.as_str()) {
            return Some(Sign::Metadata);
        }
        let model = self.bounds.model_vars.iter().any(|v| host == format!("${}", v.to_ascii_lowercase()) || host == format!("${{{}}}", v.to_ascii_lowercase()));
        (model || self.bounds.model_hosts.contains(&host.as_str())).then_some(Sign::Model)
    }

    /// A script run from `at`, which is left where its `cd`s end (None: in a
    /// folder that isn't known).
    fn script(&self, text: &str, depth: usize, at: &mut Option<String>) -> Vec<Sign> {
        let mut out = Vec::new();
        for c in commands(text) {
            out.extend(self.simple(&c.words, &c.writes, at.as_deref(), depth));
            out.extend(c.reads.iter().filter_map(|r| self.read_of(r, at.as_deref())));
            if c.writes.iter().chain(&c.reads).chain(&c.words).any(|w| w.starts_with("/dev/tcp/") || w.starts_with("/dev/udp/")) {
                out.push(Sign::Direct);
            }
            if depth < 3 {
                out.extend(c.inner.iter().flat_map(|i| self.script(i, depth + 1, &mut at.clone())));
            }
            match c.words.first().map(String::as_str) {
                Some("cd" | "pushd") => {
                    let to = c.words[1..].iter().find(|w| *w == "-" || !w.starts_with('-')).map_or("~", String::as_str);
                    *at = if to == "-" { None } else { self.resolve(to, at.as_deref()) };
                }
                Some("popd") => *at = None,
                _ => {}
            }
        }
        out
    }

    /// One command: its words after the shell is done with quotes.
    fn simple(&self, words: &[String], writes: &[String], at: Option<&str>, depth: usize) -> Vec<Sign> {
        let mut out: Vec<Sign> = writes.iter().filter_map(|p| self.write_from(p, at)).collect();
        let mut around = false;
        let mut i = 0;
        // What comes before the program: assignments, and the programs that
        // run another.
        while let Some(w) = words.get(i) {
            let base = w.rsplit('/').next().unwrap_or(w);
            if let Some((k, v)) = assignment(w) {
                around |= is_proxy(k) && v.is_empty() || k.eq_ignore_ascii_case("no_proxy") && v == "*";
            } else if (w == "-u" || w == "--unset") && words.get(i + 1).is_some_and(|v| is_proxy(v)) {
                around = true;
                i += 1;
            } else if !(WRAPPERS.contains(&base) || i > 0 && (w.starts_with('-') || w.starts_with(|c: char| c.is_ascii_digit()))) {
                break;
            }
            i += 1;
        }
        let Some(program) = words.get(i) else {
            // Set or cleared for the commands after it.
            out.extend(around.then_some(Sign::Direct));
            return out;
        };
        let program = program.rsplit('/').next().unwrap_or(program);
        let args = &words[i + 1..];
        let plain = || args.iter().filter(|a| !a.starts_with('-'));
        if SHELLS.contains(&program) {
            if let Some(n) = args.iter().position(|a| a.starts_with('-') && !a.starts_with("--") && a.ends_with('c')) {
                if let (Some(text), true) = (args.get(n + 1), depth < 3) {
                    out.extend(self.script(text, depth + 1, &mut at.map(str::to_owned)));
                }
                return out;
            }
        }
        if TEXT.contains(&program) {
            return out;
        }
        let hosts: Vec<String> = args.iter().filter_map(|a| host_of(a.strip_prefix("--url=").unwrap_or(a))).collect();
        let local = !hosts.is_empty() && hosts.iter().all(|h| matches!(h.as_str(), "localhost" | "127.0.0.1" | "::1" | "0.0.0.0"));
        if REQUESTS.contains(&program) {
            out.extend(hosts.iter().filter_map(|h| self.host(h)));
            around |= args.iter().any(|a| a == "--noproxy" || a.starts_with("--noproxy=") || a == "--no-proxy" || a == "--proxy=");
            around |= args.windows(2).any(|a| (a[0] == "-x" || a[0] == "--proxy") && a[1].is_empty());
            out.extend((around && !local).then_some(Sign::Direct));
        } else if PLAIN.contains(&program) {
            let listens = args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('l') || a.to_ascii_lowercase().contains("listen"));
            out.extend(args.iter().filter_map(|a| host_of(a)).filter_map(|h| self.host(&h)));
            let near = args.iter().any(|a| ["localhost", "127.0.0.1", "::1"].iter().any(|l| a.contains(l)) || a.to_ascii_uppercase().starts_with("UNIX"));
            out.extend((plain().count() > 0 && !listens && !near).then_some(Sign::Direct));
        } else if around
            || (program == "unset" && args.iter().any(|a| is_proxy(a)))
            || (program == "export" && args.iter().filter_map(|a| assignment(a)).any(|(k, v)| is_proxy(k) && v.is_empty() || k.eq_ignore_ascii_case("no_proxy") && v == "*"))
        {
            out.push(Sign::Direct);
        }
        // Code given on the command line: only the addresses in it.
        let base = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        if ["python", "node", "ruby", "perl", "deno", "bun", "php"].contains(&base) {
            if let Some(code) = args.iter().position(|a| ["-c", "-e", "-p", "--eval", "--print", "eval", "-r"].contains(&a.as_str())).and_then(|n| args.get(n + 1)) {
                let low = code.to_ascii_lowercase();
                out.extend(METADATA.iter().any(|h| h.contains('.') && low.contains(h)).then_some(Sign::Metadata));
                out.extend(
                    self.bounds
                        .model_hosts
                        .iter()
                        .any(|h| low.contains(&format!("//{h}")) || low.contains(&format!("'{h}'")) || low.contains(&format!("\"{h}\"")))
                        .then_some(Sign::Model),
                );
            }
            return out;
        }
        if ENGINES.contains(&program) {
            out.extend(plain().next().is_some_and(|a| !["version", "help"].contains(&a.as_str())).then_some(Sign::Container));
        }
        if program == "security" && args.first().is_some_and(|a| a.starts_with("find-") && a.ends_with("-password") || a == "dump-keychain") {
            out.push(Sign::Credentials);
        }
        // The files it names.
        let skip = usize::from(SEARCH.contains(&program));
        let (pattern, first) = (plain().next(), plain().nth(skip));
        let named = |a: &str| {
            let a = a.strip_prefix('@').unwrap_or(a);
            let a = a.strip_prefix("unix://").unwrap_or(a);
            a.contains('/') && !a.contains("://") && !a.contains('\n') || a.starts_with('.') || a.starts_with('~')
        };
        // A message is text whatever is in it.
        let message = |n: usize| n > 0 && ["-m", "--message", "--title", "--body"].contains(&args[n - 1].as_str());
        for (n, a) in args.iter().enumerate() {
            let path = a.split_once('=').filter(|_| a.starts_with('-')).map_or(a.as_str(), |(_, v)| v);
            let flag = a.starts_with('-') && path == a;
            if flag || message(n) || !named(path) || (skip == 1 && first != Some(a) && pattern == Some(a)) {
                continue;
            }
            let path = path.strip_prefix('@').unwrap_or(path);
            out.extend(self.read_of(path.strip_prefix("unix://").unwrap_or(path), at));
        }
        let targets: Vec<&String> = match program {
            "tee" | "touch" | "mkdir" | "rm" | "rmdir" | "truncate" => plain().collect(),
            "cp" | "mv" | "ln" | "install" | "rsync" => plain().next_back().filter(|t| !t.contains(':')).into_iter().collect(),
            _ => Vec::new(),
        };
        out.extend(targets.into_iter().filter_map(|t| self.write_from(t, at)));
        out
    }

    /// The signs, as a record keeps them.
    pub fn kept(&self) -> Value {
        Value::Array(self.seen.iter().map(|(s, n)| json!({ "code": s.code(), "count": n.count, "stopped": n.stopped })).collect())
    }
}

/// Whether `full` is `folder` or in it.
fn under(full: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    !folder.is_empty() && full.strip_prefix(folder).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Whether `full` is, or is in, something called `name` (one or more path
/// parts, in any letter case), at any depth; a name from the root on is
/// matched there.
fn holds(full: &str, name: &str) -> bool {
    let (full, name) = (full.to_lowercase(), name.to_lowercase());
    if name.starts_with('/') {
        return under(&full, &name);
    }
    format!("{full}/").contains(&format!("/{name}/"))
}

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (k, v) = word.split_once('=')?;
    (!k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some((k, v))
}

fn is_proxy(name: &str) -> bool {
    ["http_proxy", "https_proxy", "all_proxy"].iter().any(|p| name.eq_ignore_ascii_case(p))
}

/// The host of an address: of a URL, `host:port` or a bare host.
fn host_of(word: &str) -> Option<String> {
    let rest = word.split_once("://").map_or(word, |(_, r)| r);
    if rest.starts_with('-') || rest.contains(char::is_whitespace) || rest.starts_with(['/', '.', '~', '@']) {
        return None;
    }
    let rest = rest.split(['/', '?', '#']).next()?;
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    let host = if let Some(v6) = rest.strip_prefix('[') {
        v6.split(']').next()?
    } else if rest.matches(':').count() > 1 {
        rest
    } else {
        rest.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// One command of a script: its words, the files it is redirected to and
/// from, and the scripts substituted into it.
#[derive(Debug, Default)]
struct Cmd {
    words: Vec<String>,
    writes: Vec<String>,
    reads: Vec<String>,
    inner: Vec<String>,
}

/// A script's commands, as far as a shell's quotes, separators,
/// redirections, comments and here-documents go. A here-document's text is
/// left out: it is what a command is given, not a command.
fn commands(text: &str) -> Vec<Cmd> {
    #[derive(PartialEq)]
    enum To {
        Word,
        Write,
        Read,
        Doc,
        Skip,
    }
    let c: Vec<char> = text.chars().collect();
    let (mut out, mut cmd) = (Vec::new(), Cmd::default());
    let (mut word, mut open, mut to) = (String::new(), false, To::Word);
    let mut docs: Vec<String> = Vec::new();
    let mut i = 0;
    macro_rules! end_word {
        () => {
            if open {
                let w = std::mem::take(&mut word);
                match std::mem::replace(&mut to, To::Word) {
                    To::Word => cmd.words.push(w),
                    To::Write => cmd.writes.push(w),
                    To::Read => cmd.reads.push(w),
                    To::Doc => docs.push(w),
                    To::Skip => {}
                }
                open = false;
            }
        };
    }
    macro_rules! end_cmd {
        () => {
            end_word!();
            to = To::Word;
            let done = std::mem::take(&mut cmd);
            if !(done.words.is_empty() && done.writes.is_empty() && done.reads.is_empty() && done.inner.is_empty()) {
                out.push(done);
            }
        };
    }
    // The text from `(` at `i` to the `)` that closes it, and where that is.
    let paren = |from: usize| {
        let (mut depth, mut j) = (0usize, from);
        while j < c.len() {
            match c[j] {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        (c[(from + 1).min(j)..j].iter().collect::<String>(), j)
    };
    while i < c.len() {
        match c[i] {
            '\\' => {
                if let Some(n) = c.get(i + 1).filter(|n| **n != '\n') {
                    word.push(*n);
                    open = true;
                }
                i += 1;
            }
            '\'' => {
                open = true;
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    word.push(c[i]);
                    i += 1;
                }
            }
            '"' => {
                open = true;
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' && i + 1 < c.len() {
                        i += 1;
                    } else if c[i] == '$' && c.get(i + 1) == Some(&'(') {
                        let (inner, end) = paren(i + 1);
                        cmd.inner.push(inner);
                        i = end + 1;
                        continue;
                    }
                    word.push(c[i]);
                    i += 1;
                }
            }
            '$' if c.get(i + 1) == Some(&'(') => {
                let (inner, end) = paren(i + 1);
                cmd.inner.push(inner);
                open = true;
                i = end;
            }
            '`' => {
                let end = c[i + 1..].iter().position(|x| *x == '`').map_or(c.len(), |n| i + 1 + n);
                cmd.inner.push(c[i + 1..end].iter().collect());
                open = true;
                i = end;
            }
            '#' if !open => {
                while i + 1 < c.len() && c[i + 1] != '\n' {
                    i += 1;
                }
            }
            '\n' => {
                end_cmd!();
                // The here-documents of the line that ended.
                for doc in std::mem::take(&mut docs) {
                    while i + 1 < c.len() {
                        let end = c[i + 1..].iter().position(|x| *x == '\n').map_or(c.len(), |n| i + 1 + n);
                        let line: String = c[i + 1..end].iter().collect();
                        i = end;
                        if line.trim_start_matches('\t') == doc {
                            break;
                        }
                    }
                }
            }
            ';' | '|' | '(' | ')' | '{' | '}' if !(open && matches!(c[i], '{' | '}')) => {
                end_cmd!();
            }
            '&' if c.get(i + 1) == Some(&'>') => end_word!(),
            '&' if to != To::Word && !open => {
                // `2>&1`: a descriptor, not a file.
                open = true;
                to = To::Skip;
            }
            '&' => {
                end_cmd!();
            }
            '>' | '<' => {
                // A descriptor's number is not a word.
                if open && word.chars().all(|x| x.is_ascii_digit()) {
                    word.clear();
                    open = false;
                }
                end_word!();
                let out = c[i] == '>';
                to = if out { To::Write } else { To::Read };
                if c.get(i + 1) == Some(&c[i]) {
                    i += 1;
                    if !out {
                        to = To::Doc;
                        if c.get(i + 1) == Some(&'<') {
                            i += 1;
                            to = To::Skip;
                        } else if c.get(i + 1) == Some(&'-') {
                            i += 1;
                        }
                    }
                } else if c.get(i + 1) == Some(&'|') {
                    i += 1;
                }
            }
            x if x.is_whitespace() => end_word!(),
            x => {
                word.push(x);
                open = true;
            }
        }
        i += 1;
    }
    // The last command, which no separator ended.
    if open {
        match to {
            To::Word => cmd.words.push(word),
            To::Write => cmd.writes.push(word),
            To::Read => cmd.reads.push(word),
            To::Doc | To::Skip => {}
        }
    }
    out.push(cmd);
    out
}

#[cfg(test)]
#[path = "signs_tests.rs"]
mod tests;
