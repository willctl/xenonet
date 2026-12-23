//! The identities' watch: the accounts work happens under. What each
//! app's files say (the Claude and ChatGPT sign-ins, gh's hosts.yml, ssh
//! aliases), each repo's git identity from `git config`, and the links on
//! the map, are `crate::identities`; this reads the files again
//! only when they change, runs git config, and keeps the watch's health.
//! Nothing here leaves the machine.

use crate::identities::{self as ids, LinkInput, Signin, TranscriptOwners};
use crate::runtime::blocks::{health_of, Block};
use crate::runtime::gatherer::{Gather, Options};
use crate::runtime::git::Git;
use crate::runtime::saved::Saved;
use crate::runtime::util::{lock, s, Clock};
use crate::runtime::vendor::Vendor;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_blocks::lifecycle::Lifecycle;

/// Where the watch reads.
#[derive(Clone, Debug)]
pub struct Files {
    pub home: String,
    /// The apps' sign-ins, one per kind of account, in the registry's
    /// order.
    pub signins: Vec<SigninFile>,
    pub gh_config_dir: String,
    /// The app whose transcripts name the account each of its sessions ran
    /// as, and the folder they're in.
    pub owners: Option<(String, Vec<String>)>,
}

/// A kind of account (identity/v1's), the file an app keeps its sign-in
/// in, and how its adapter reads it.
#[derive(Clone, Debug)]
pub struct SigninFile {
    pub kind: &'static str,
    /// The root it is the sign-in of, for one the person named; None for
    /// the app's default one.
    pub root: Option<String>,
    pub file: String,
    pub read: fn(&Value, &dyn xenonet_adapter::reader::VendorCheck) -> Value,
}

impl SigninFile {
    /// What its account and file are called among the accounts, and its
    /// timeline in the store: the kind, and for a named root `<kind>@<root>`.
    pub fn key(&self) -> String {
        match &self.root {
            Some(r) => format!("{}@{r}", self.kind),
            None => self.kind.to_string(),
        }
    }
}

struct Repo {
    path: String,
    origin: Value,
    source: Arc<Gather>,
}

struct Inner {
    life: Lifecycle,
    /// file → its source, read again when its mtime changes.
    files: Vec<(String, Arc<Gather>)>,
    /// project key → its repo's git identity.
    repos: Vec<(String, Repo)>,
    owners: TranscriptOwners,
}

pub struct IdentityWatch {
    at: Mutex<Arc<Files>>,
    vendor: Arc<Vendor>,
    /// The environment git config runs in: away from your own home folder
    /// (the demo, tests), it reads that folder's config, not yours.
    git_env: Option<Map<String, Value>>,
    inner: Mutex<Inner>,
    /// One pass over the repos at a time.
    pass: tokio::sync::Mutex<()>,
    clock: Clock,
    git: Git,
}

fn mtime(file: &str) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    xenonet_os::fs::mtime_ms_of(&m).ok().map(xenonet_text::json::number_string)
}

// JSON.parse for another app's file, whose error says where the text goes
// wrong and never quotes it (it can hold a token).
fn parse_json(text: &str) -> Result<Value, String> {
    xenonet_text::json::parse(text).map_err(|_| match xenonet_schema::vendor::json_error_at(text) {
        Some((line, column)) => format!("isn't valid JSON (line {line}, column {column})"),
        None => "isn't valid JSON".into(),
    })
}

impl IdentityWatch {
    /// A watch over `at`'s files, that reads `clock` and runs `git`.
    pub fn new(at: Files, vendor: Arc<Vendor>, env: &Map<String, Value>, clock: Clock, git: Git) -> Arc<IdentityWatch> {
        let yours = std::env::var("HOME").unwrap_or_default();
        let git_env = ids::git_env(env, &at.home, &yours);
        let owners = TranscriptOwners::over(at.owners.as_ref().map_or(&[][..], |(_, d)| d.as_slice()));
        Arc::new(IdentityWatch {
            at: Mutex::new(Arc::new(at)),
            vendor,
            git_env,
            inner: Mutex::new(Inner { life: Lifecycle::new(clock.now()), files: Vec::new(), repos: Vec::new(), owners }),
            pass: tokio::sync::Mutex::new(()),
            clock,
            git,
        })
    }

    fn at(&self) -> Arc<Files> {
        lock(&self.at).clone()
    }

    /// Reads these sign-ins and the transcripts in these folders from now
    /// on, in place of those before; what it holds of the rest stays.
    pub fn read_from(&self, signins: Vec<SigninFile>, owners: Option<(String, Vec<String>)>) {
        let mut g = lock(&self.inner);
        let before = self.at();
        let still = |f: &str| signins.iter().any(|s| s.file == f);
        // A file it couldn't read is no problem once it isn't read.
        g.files.retain(|(f, _)| still(f) || !before.signins.iter().any(|s| s.file == *f));
        g.owners = TranscriptOwners::over(owners.as_ref().map_or(&[][..], |(_, d)| d.as_slice()));
        *lock(&self.at) = Arc::new(Files { signins, owners, ..(*before).clone() });
    }

    /// "Detect identities again": nothing kept.
    pub fn forget(&self) {
        let mut g = lock(&self.inner);
        g.files.clear();
        g.repos.clear();
        g.owners = TranscriptOwners::over(self.at().owners.as_ref().map_or(&[][..], |(_, d)| d.as_slice()));
    }

    // What a file says, parsed again only when its mtime changes. A file
    // that isn't there says nothing, and so does one that can't be read or
    // parsed, until it's written again.
    fn file(&self, file: &str, parse: impl FnOnce(&str) -> Result<Value, String>) -> Value {
        let source = {
            let mut g = lock(&self.inner);
            match g.files.iter().find(|(f, _)| f == file) {
                Some((_, s)) => s.clone(),
                None => {
                    let name = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let s = Arc::new(Gather::new(&format!("identities:{name}"), Options { stamped: true, fallback: Value::Null, clock: self.clock.clone(), ..Default::default() }));
                    g.files.push((file.to_string(), s.clone()));
                    s
                }
            }
        };
        let f = file.to_string();
        let value = source.get(false, mtime(file), move || match std::fs::read_to_string(&f) {
            Ok(text) => parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
            Err(e) => Err(e.to_string()),
        });
        self.report();
        value
    }

    /// What each app says: each kind of account's sign-in (`claude`,
    /// `chatgpt`), gh, ssh, then the file each sign-in was read from
    /// (`claudeFile`, `chatgptFile`), with ssh's aliases as [[alias,
    /// host]…].
    pub fn accounts(&self) -> Value {
        self.accounts_of(&self.at())
    }

    fn accounts_of(&self, at: &Files) -> Value {
        let v = &self.vendor;
        let mut out = Map::new();
        for f in &at.signins {
            let read = f.read;
            let account = self.file(&f.file, |t| {
                let data = parse_json(t)?;
                Ok(read(&data, &**v))
            });
            out.insert(f.key(), account);
        }
        let gh = self.file(&Path::new(&at.gh_config_dir).join("hosts.yml").to_string_lossy(), |t| {
            v.check("github/gh/hosts", ids::gh_hosts_shape(t), None, None);
            Ok(Value::Array(ids::parse_gh_hosts(t)))
        });
        let ssh = self.file(&Path::new(&at.home).join(".ssh").join("config").to_string_lossy(), |t| Ok(json!(ids::parse_ssh_aliases(t))));
        out.insert("gh".into(), if gh.is_null() { json!([]) } else { gh });
        out.insert("ssh".into(), if ssh.is_null() { json!([]) } else { ssh });
        for f in &at.signins {
            out.insert(format!("{}File", f.key()), json!(f.file));
        }
        Value::Object(out)
    }

    fn global_stamp(&self) -> String {
        let xdg = self.git_env.as_ref().and_then(|e| e.get("XDG_CONFIG_HOME")).and_then(Value::as_str).map(str::to_string).or_else(|| std::env::var("XDG_CONFIG_HOME").ok());
        ids::global_stamp(&self.at().home, xdg.as_deref())
    }

    async fn git_config(&self, dir: &str) -> Option<Value> {
        let args: Vec<String> = ["-C", dir, "config", "--get-regexp", "^(user\\.(name|email)|credential\\..*)$"].iter().map(ToString::to_string).collect();
        let (env, clear): (Vec<(String, String)>, bool) = match &self.git_env {
            Some(e) => (e.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect(), true),
            None => (Vec::new(), false),
        };
        let ran = self.git.0.run(&args, &env, clear, Duration::from_secs(8)).await;
        // Exit status 1 just means nothing matched.
        (ran.ok || ran.code == Some(1)).then(|| ids::parse_git_config(&ran.stdout))
    }

    /// Each repo's git identity, read again when its config or yours
    /// changes. Says whether anything changed.
    pub async fn refresh_repos(&self, projects: &[Value]) -> bool {
        if !self.git.0.available() {
            return false;
        }
        let _one = self.pass.lock().await;
        let global = self.global_stamp();
        let ssh: Vec<(String, String)> =
            crate::runtime::util::items(self.accounts().get("ssh")).iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))).collect();
        let repos: Vec<&Value> = projects.iter().filter(|p| xenonet_text::text::truthy(p.get("git")) && s(p, "role") != Some("group")).collect();
        let mut changed = false;
        // One after another: each is a git config of its own, and in
        // parallel they'd read the same.
        for p in &repos {
            let key = s(p, "key").unwrap_or_default().to_string();
            let path = s(p, "path").unwrap_or_default().to_string();
            let origin = p.get("git").and_then(|g| g.get("origin")).cloned().unwrap_or(Value::Null);
            let source = {
                let mut g = lock(&self.inner);
                match g.repos.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, r)) => {
                        r.path = path.clone();
                        r.origin = origin.clone();
                        r.source.clone()
                    }
                    None => {
                        let source = Arc::new(Gather::new("identities:repo", Options { stamped: true, retry: true, keep: true, clock: self.clock.clone(), ..Default::default() }));
                        g.repos.push((key.clone(), Repo { path: path.clone(), origin: origin.clone(), source: source.clone() }));
                        source
                    }
                }
            };
            let stamp = format!("{global}|{}|{}", ids::repo_config_mtime(&path).map_or_else(|| "null".into(), xenonet_text::json::number_string), origin.as_str().unwrap_or(""));
            // The guard goes before value() takes the same lock: in a block's
            // tail, as the guard was, it would last the whole statement.
            let good = lock(&source.state).good();
            let before = good.then(|| source.value());
            let home = self.at().home.clone();
            let p2 = path.clone();
            let ssh2 = ssh.clone();
            let origin2 = origin.clone();
            let value = source
                .run(false, Some(stamp), || async move {
                    let cfg = self.git_config(&p2).await.ok_or_else(|| ids::unreadable_config(&p2, &home))?;
                    let push = ids::push_account(Some(&origin2), Some(&cfg), &ssh2).map_err(|e| e.0)?;
                    Ok(json!({ "name": cfg.get("name").cloned().unwrap_or(Value::Null), "email": cfg.get("email").cloned().unwrap_or(Value::Null), "push": push }))
                })
                .await;
            if source.last().is_some_and(|l| l.ok) && Some(&value) != before.as_ref() {
                changed = true;
            }
        }
        lock(&self.inner).repos.retain(|(k, _)| repos.iter().any(|p| s(p, "key") == Some(k.as_str())));
        self.report();
        changed
    }

    // Degraded while a source couldn't be read the last time it was, and
    // running again once they all can.
    fn report(&self) {
        let mut g = lock(&self.inner);
        let file = g.files.iter().find_map(|(f, s)| s.last().filter(|l| !l.ok).map(|l| (f.clone(), l.error.unwrap_or_default())));
        let repo = g.repos.iter().find_map(|(_, r)| r.source.last().filter(|l| !l.ok).map(|l| l.error.unwrap_or_default()));
        let state = g.life.state.as_str().to_string();
        let last = g.life.last_error.as_ref().map(|e| e.message.clone());
        let (say, problem) = ids::report(file.as_ref().map(|(f, e)| (f.as_str(), e.as_str())), repo.as_deref(), &self.at().home, &state, last.as_deref());
        let now = self.clock.now();
        match say {
            "ok" => g.life.ok(now),
            "problem" => g.life.problem(problem.as_deref().unwrap_or_default(), now),
            _ => {}
        }
    }

    /// Links the map's sessions and projects to identities, and keeps what
    /// that changes of the saved state. Gives the identities, and whether
    /// the saved state changed.
    pub fn link(&self, graph: &mut Value, store: &Saved) -> Result<Vec<Value>, String> {
        let now = self.clock.now();
        // One set of files for the whole of it.
        let at = self.at();
        let saved = store.identities();
        let nodes = crate::runtime::util::items(graph.get("nodes")).to_vec();
        let mut owners: Vec<(Value, Value)> = Vec::new();
        {
            let mut g = lock(&self.inner);
            for n in &nodes {
                let id = s(n, "id").unwrap_or_default();
                let pinned = saved.get("pins").and_then(|p| p.get(id)).is_some_and(|p| xenonet_text::text::truthy(Some(p)));
                let owned = at.owners.as_ref().is_some_and(|(app, _)| s(n, "app") == Some(app.as_str()));
                if s(n, "kind") == Some("session") && owned && !xenonet_text::text::truthy(n.get("claudeAccount")) && !pinned {
                    owners.push((json!(id), g.owners.owner(id, now).unwrap_or(Value::Null)));
                }
            }
        }
        let repos: Vec<(Value, Value)> = {
            let g = lock(&self.inner);
            g.repos.iter().filter(|(_, r)| lock(&r.source.state).good()).map(|(k, r)| (json!(k), r.source.value())).collect()
        };
        let accounts = self.accounts_of(&at);
        let ssh: Vec<(String, String)> =
            crate::runtime::util::items(accounts.get("ssh")).iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))).collect();
        let node_input: Vec<Value> = nodes
            .iter()
            .map(|n| {
                let mut m = Map::new();
                for k in ["id", "kind", "app", "claudeAccount", "provider", "updatedAt", "createdAt", "root"] {
                    if let Some(v) = n.get(k) {
                        m.insert(k.into(), v.clone());
                    }
                }
                if let Some(o) = n.get("git").and_then(|g| g.get("origin")) {
                    m.insert("origin".into(), o.clone());
                }
                for k in ["key", "group", "name"] {
                    if let Some(v) = n.get(k) {
                        m.insert(k.into(), v.clone());
                    }
                }
                Value::Object(m)
            })
            .collect();
        let links: Vec<(Value, Value, Value)> = crate::runtime::util::items(graph.get("links"))
            .iter()
            .map(|l| (l.get("source").cloned().unwrap_or(Value::Null), l.get("target").cloned().unwrap_or(Value::Null), l.get("kind").cloned().unwrap_or(Value::Null)))
            .collect();
        let mut account_input = Map::new();
        for f in &at.signins {
            account_input.insert(f.key(), accounts[f.key().as_str()].clone());
        }
        account_input.insert("gh".into(), accounts["gh"].clone());
        for f in &at.signins {
            let k = format!("{}File", f.key());
            account_input.insert(k.clone(), accounts[k.as_str()].clone());
        }
        let account_input = Value::Object(account_input);
        let rooted: Vec<ids::RootedSignin> = at.signins.iter().filter_map(|f| Some(ids::RootedSignin::new(f.kind, f.root.as_deref()?))).collect();
        let home = Some(at.home.as_str()).filter(|h| !h.is_empty());
        let out = ids::link_identities(LinkInput {
            rooted: &rooted,
            nodes: &node_input,
            links: &links,
            accounts: &account_input,
            ssh: &ssh,
            repos: &repos,
            owners: &owners,
            saved: &saved,
            home,
            now,
        })
        .map_err(|e| e.0)?;
        if let Some(Value::Array(list)) = graph.get_mut("nodes") {
            for (i, link) in out.ran_as {
                if let Some(n) = list.get_mut(i).and_then(Value::as_object_mut) {
                    n.insert("ranAs".into(), link);
                }
            }
            for (i, links) in out.identities {
                if let Some(n) = list.get_mut(i).and_then(Value::as_object_mut) {
                    n.insert("identities".into(), links);
                }
            }
            // Each project's rule, checked against what was just read.
            if let Some(rules) = saved.get("rules") {
                ids::apply_rules(list, rules, &out.list, &links);
            }
        }
        // What linking changed of the saved state: the sign-in timelines
        // and what's remembered of each identity, each kept as it changes.
        for (app, op) in &out.signins {
            let had = saved.get("signins").and_then(|s| s.get(app.as_str()));
            let mut list = had.and_then(Value::as_array).cloned().unwrap_or_default();
            match op {
                Signin::Same if had.is_some_and(Value::is_array) => continue,
                Signin::Same => {}
                Signin::Extend(to) => {
                    if let Some(last) = list.last_mut().and_then(Value::as_object_mut) {
                        last.insert("to".into(), crate::runtime::util::num(*to));
                    }
                }
                Signin::Push { span, drop } => {
                    list.push(span.clone());
                    let n = (*drop).min(list.len());
                    list.drain(..n);
                }
            }
            store.set_signins(app, &Value::Array(list));
        }
        // Only what changed is written: a refresh that saw the same leaves
        // the store alone.
        for (id, whole, value) in &out.known {
            let had = saved.get("known").and_then(|k| k.get(id));
            if *whole {
                if had != Some(value) {
                    store.set_identity_known(id, value);
                }
            } else if let (Some(Value::Object(k)), Value::Object(v)) = (had, value) {
                let mut next = k.clone();
                for (a, b) in v {
                    next.insert(a.clone(), b.clone());
                }
                if &next != k {
                    store.set_identity_known(id, &Value::Object(next));
                }
            }
        }
        if let Some(g) = graph.as_object_mut() {
            g.insert("identities".into(), Value::Array(out.list.clone()));
        }
        Ok(out.list)
    }
}

impl Block for IdentityWatch {
    fn name(&self) -> String {
        "identities".into()
    }
    fn health(&self) -> Value {
        let g = lock(&self.inner);
        let runs = |list: Vec<&Arc<Gather>>| list.iter().map(|s| lock(&s.state).runs()).sum::<f64>();
        let file_reads = runs(g.files.iter().map(|(_, s)| s).collect());
        let repo_reads = runs(g.repos.iter().map(|(_, r)| &r.source).collect());
        health_of(
            "identities",
            "gatherer",
            &g.life,
            &[("files", g.files.len() as f64), ("fileReads", file_reads), ("repos", g.repos.len() as f64), ("repoReads", repo_reads)],
            Value::Null,
        )
    }
}
