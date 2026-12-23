//! What XenoNet reads of Hermes, held against what Hermes writes: the
//! contract the probe took from its source (integrations/hermes/contract),
//! and the state files Hermes Agent 1.0.8 left in a clean home on Linux
//! (tests/fixtures, sanitised).
#![expect(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests, which clippy.toml's test allowances don't reach: a failing test says where")]

use rusqlite::types::Value as Sql;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use xenonet_adapter::observe::{Actors, Db, Fail, Files, ObserverHost, Pins, Procs, Result, Stat, Vendor};
use xenonet_hermes::{files, observer, plugin};
use xenonet_schema::drift::DriftLog;
use xenonet_schema::vendor::{Checked, Readers};

const VERSION: &str = "1.0.8";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn contract(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root().join("integrations/hermes/contract").join(name)).unwrap()).unwrap()
}

/// The machine as the readers see it: real files, SQLite, and the vendor
/// schemas with their drift log.
struct Host {
    db: Mutex<Option<rusqlite::Connection>>,
    readers: Readers,
    lacking: Mutex<Vec<String>>,
}

impl Host {
    fn new() -> Self {
        Host { db: Mutex::new(None), readers: Readers::new(root().join("schemas"), Arc::new(Mutex::new(DriftLog::new(100)))), lacking: Mutex::default() }
    }

    /// Everything Hermes wrote that XenoNet didn't expect.
    fn drift(&self) -> Vec<String> {
        let seen = self.readers.drift().lock().unwrap().list();
        self.lacking.lock().unwrap().iter().cloned().chain(seen.iter().map(ToString::to_string)).collect()
    }
}

fn io(e: std::io::Error) -> Fail {
    let code = if e.kind() == std::io::ErrorKind::NotFound { "ENOENT" } else { "EIO" };
    Fail::coded(e.to_string(), code)
}

fn sql(e: rusqlite::Error) -> Fail {
    Fail::new(e.to_string())
}

impl Files for Host {
    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(io)
    }
    fn read_text(&self, path: &str) -> Result<String> {
        std::fs::read_to_string(path).map_err(io)
    }
    fn readdir(&self, _: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn dirs(&self, _: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn stat(&self, _: &str) -> Result<Stat> {
        Err(Fail::new("not asked for"))
    }
}

impl Db for Host {
    fn open(&self, file: &str) -> Result<()> {
        *self.db.lock().unwrap() = Some(rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql)?);
        Ok(())
    }
    fn all(&self, q: &str, args: &[Value]) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut st = db.as_ref().expect("an open database").prepare(q).map_err(sql)?;
        let names: Vec<String> = st.column_names().map(str::to_string).collect();
        let args: Vec<Sql> = args
            .iter()
            .map(|a| match a {
                Value::Number(n) if n.is_i64() => Sql::Integer(n.as_i64().unwrap()),
                Value::Number(n) => Sql::Real(n.as_f64().unwrap()),
                Value::String(s) => Sql::Text(s.clone()),
                _ => Sql::Null,
            })
            .collect();
        let rows = st
            .query_map(rusqlite::params_from_iter(args), |r| {
                let mut o = Map::new();
                for (i, n) in names.iter().enumerate() {
                    let v = match r.get::<_, Sql>(i)? {
                        Sql::Integer(n) => json!(n),
                        Sql::Real(f) => json!(f),
                        Sql::Text(s) => json!(s),
                        _ => Value::Null,
                    };
                    o.insert(n.clone(), v);
                }
                Ok(Value::Object(o))
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<Vec<Value>>>().map_err(sql)
    }
    fn get(&self, q: &str, args: &[Value]) -> Result<Value> {
        Ok(self.all(q, args)?.into_iter().next().unwrap_or(Value::Null))
    }
    fn close(&self) {
        *self.db.lock().unwrap() = None;
    }
}

impl Vendor for Host {
    fn check(&self, source: &str, record: &Value, version: Option<&str>) -> Value {
        match self.readers.check(source, record, version, None, 0.0) {
            Checked::Same => record.clone(),
            Checked::Stripped(x) => x,
            Checked::Dropped => Value::Null,
        }
    }
    fn unparsable(&self, source: &str, _: Option<&str>) {
        self.lacking.lock().unwrap().push(format!("{source} doesn't parse"));
    }
    fn missing(&self, source: &str, path: &str, _: Option<&str>) {
        self.lacking.lock().unwrap().push(format!("{source} has no {path}"));
    }
}

impl ObserverHost for Host {
    fn now(&self) -> f64 {
        0.0
    }
    fn home(&self) -> &'static str {
        "/home/nova"
    }
    fn observing(&self) -> bool {
        true
    }
    fn ok(&self, _: f64) {}
    fn problem(&self, _: &str, _: f64) {}
    fn actors(&self) -> &dyn Actors {
        unreachable!("the readers name no actor")
    }
    fn procs(&self) -> &dyn Procs {
        unreachable!("the readers look at no process")
    }
    fn files(&self) -> &dyn Files {
        self
    }
    fn spawns(&self) -> &dyn Pins {
        unreachable!("the readers attribute nothing")
    }
    fn db(&self) -> &dyn Db {
        self
    }
    fn vendor(&self) -> &dyn Vendor {
        self
    }
    fn plist_key(&self, _: &str, _: &str) -> Option<String> {
        None
    }
}

/// A Hermes home with the files `named` in it.
fn home(tag: &str, named: &[(&str, &str)]) -> String {
    let d = std::env::temp_dir().join(format!("xn-hermes-contract-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("cron")).unwrap();
    for (n, text) in named {
        std::fs::write(d.join(n), text).unwrap();
    }
    d.display().to_string()
}

/// A session database with the columns the contract says Hermes makes, at
/// its schema version.
fn state_db(dir: &str) -> String {
    let c = contract("state-db.json");
    let file = Path::new(dir).join("state.db");
    let db = rusqlite::Connection::open(&file).unwrap();
    for (table, cols) in c["tables"].as_object().unwrap() {
        let cols: Vec<String> = cols.as_object().unwrap().iter().map(|(n, t)| format!("{n} {}", t.as_str().unwrap_or_else(|| panic!("Hermes has no {table}.{n}")))).collect();
        db.execute_batch(&format!("CREATE TABLE {table} ({})", cols.join(", "))).unwrap();
    }
    db.execute("INSERT INTO schema_version VALUES (?)", [c["schema_version"].as_i64().unwrap()]).unwrap();
    file.display().to_string()
}

#[test]
fn the_session_database_reads_with_no_drift() {
    let h = Host::new();
    let dir = home("db", &[]);
    let file = state_db(&dir);
    let db = rusqlite::Connection::open(&file).unwrap();
    // As Hermes 1.0.8 wrote them for a terminal call and an edit.
    db.execute_batch(
        r#"INSERT INTO sessions (id, source, started_at, cwd, archived, hidden, model, billing_provider, input_tokens, output_tokens, cache_read_tokens, estimated_cost_usd, cost_status, cost_source, last_activity_at, last_activity_description)
             VALUES ('local-1', 'cli', 1000.5, '/home/nova/atlas', 0, 0, 'mock-1', 'custom', 300, 50, 200, 0.0, 'unknown', 'none', 1003.0, 'executing tool: write_file');
           INSERT INTO messages (id, session_id, role, tool_name, tool_calls, timestamp, active) VALUES
             (1, 'local-1', 'user', NULL, NULL, 1001.0, 1),
             (2, 'local-1', 'assistant', NULL, '[{"id": "c1", "call_id": "c1", "response_item_id": "fc_1", "type": "function", "function": {"name": "write_file", "arguments": "{\"path\": \"/home/nova/atlas/a.txt\", \"content\": \"SECRET\"}"}}]', 1002.0, 1),
             (3, 'local-1', 'tool', 'write_file', NULL, 1003.0, 1);
           INSERT INTO session_model_usage (session_id, model, billing_provider, billing_mode, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, estimated_cost_usd, actual_cost_usd, cost_status)
             VALUES ('local-1', 'mock-1', 'custom', '', 300, 50, 200, 0, 0, 0.0, 0.0, 'unknown'), ('local-1', 'mock-1', 'auto', '', 60, 10, 40, 0, 0, 0.0, 0.0, NULL);
           INSERT INTO gateway_heartbeats (pid, started_at, last_heartbeat, profile) VALUES (42, 900.0, 1000.0, 'default');"#,
    )
    .unwrap();
    let got = files::read_state_db(&h, &file, &Value::Null, 0.0, &[]);
    assert_eq!((&got["state"], &got["lastId"], got["messages"].as_array().unwrap().len()), (&json!("ok"), &json!(3), 3), "{got}");
    assert_eq!(got["toolPaths"][0]["path"], json!("/home/nova/atlas/a.txt"));
    assert_eq!((&got["sessions"][0]["cwd"], got["modelUsage"].as_array().unwrap().len(), &got["heartbeats"][0]["pid"]), (&json!("/home/nova/atlas"), 2, &json!(42)));
    assert!(!got.to_string().contains("SECRET"));
    assert_eq!(h.drift(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_state_files_read_with_no_drift() {
    let h = Host::new();
    let dir = home(
        "files",
        &[
            ("spawn-ledger.json", include_str!("fixtures/spawn-ledger.json")),
            ("gateway_state.json", include_str!("fixtures/gateway_state.json")),
            ("processes.json", include_str!("fixtures/processes.json")),
            ("cron/jobs.json", include_str!("fixtures/jobs.json")),
            ("cron/ticker_heartbeat", "1798046698.3953748 24114"),
            ("cron/ticker_last_success", "1798046698.3968816"),
        ],
    );
    let v = Some(VERSION);
    let g = files::read_gateway(&h, &dir, v);
    assert_eq!((&g["gateway"]["state"], &g["gateway"]["activeAgents"]), (&json!("running"), &json!(1)), "{g}");
    let p = files::read_processes(&h, &dir, v);
    assert_eq!((&p["entries"][0]["cwd"], &p["entries"][0]["startTime"]), (&json!("/home/nova/atlas"), &json!(196_254)), "{p}");
    assert!(!p.to_string().contains("sleep"), "never a command");
    let l = files::read_ledger(&h, &dir, v);
    assert_eq!(l["entries"][0]["purpose"], json!("cli"), "{l}");
    assert!(!l.to_string().contains("argv") && !l.to_string().contains("chat"), "never argv: {l}");
    let t = files::read_ticker(&h, &dir, v);
    assert_eq!(t["ticker"]["pid"], json!(24114), "{t}");
    let j = files::read_jobs(&h, &dir, v);
    assert_eq!((j["jobs"].as_array().unwrap().len(), &j["jobs"][0]["enabled"], &j["jobs"][0]["status"]), (1, &json!(true), &json!("ok")), "{j}");
    assert!(j["jobs"][0]["lastRunAt"].is_number() && !j.to_string().contains("say hi"), "when, never what: {j}");
    assert_eq!(h.drift(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn every_way_a_job_ends_and_any_purpose_of_a_process_is_read() {
    let h = Host::new();
    let c = contract("state-files.json");
    let ends: Vec<&String> = c["cron last_status"].as_object().unwrap().keys().collect();
    let jobs: Vec<Value> = ends.iter().map(|s| json!({ "id": s, "last_status": s })).collect();
    let ledger = json!([{ "pid": 7, "purpose": "terminal-background", "hermes_home": "/home/nova/.hermes" }, { "pid": 8, "purpose": "gateway", "profile": "", "hermes_home": "/home/nova/.hermes/profiles/work" }]);
    let dir = home("open", &[("cron/jobs.json", &json!({ "jobs": jobs }).to_string()), ("spawn-ledger.json", &ledger.to_string())]);
    assert_eq!(files::read_jobs(&h, &dir, Some(VERSION))["jobs"].as_array().unwrap().len(), ends.len());
    let l = files::read_ledger(&h, &dir, Some(VERSION));
    assert_eq!((l["entries"].as_array().unwrap().len(), &l["entries"][0]["profile"], &l["entries"][1]["profile"]), (2, &Value::Null, &json!("work")), "{l}");
    assert_eq!(h.drift(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_contract_has_every_field_and_tool_this_reads() {
    for name in ["state-files.json", "tools.json"] {
        let c = contract(name);
        let gone: Vec<String> = c
            .as_object()
            .unwrap()
            .iter()
            .flat_map(|(k, v)| match v {
                Value::Object(o) => o.iter().filter(|(_, v)| **v != json!(true)).map(|(f, _)| format!("{k}: {f}")).collect(),
                Value::Bool(false) => vec![k.clone()],
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(gone, Vec::<String>::new(), "gone from Hermes, in {name}");
    }
    let tools = contract("tools.json");
    for t in files::EDIT_TOOLS {
        assert_eq!(tools[t], json!(true), "{t}");
    }
    for (t, _) in tools.as_object().unwrap() {
        assert!(observer::tool_words(t).is_some(), "no words for {t}");
    }
}

/// The plugin takes hooks by name and reads their arguments by keyword, so
/// a renamed one is silent: every one it uses is in the contract.
#[test]
fn the_plugins_hooks_are_hermess() {
    let c = contract("plugin.json");
    let source = plugin::FILES[1].1;
    let hooks = c["hooks"].as_object().unwrap();
    for (name, passed) in hooks {
        assert!(!passed.is_null(), "Hermes has no hook {name}");
        assert!(source.contains(&format!("(\"{name}\", r.")), "the plugin doesn't take {name}");
    }
    assert_eq!(source.matches(", r.").count(), hooks.len(), "a hook the contract doesn't cover");
    let passes = |hook: &str, arg: &str| assert!(hooks[hook].as_array().unwrap().contains(&json!(arg)), "{hook} has no {arg}");
    for a in ["tool_name", "args", "status"] {
        passes("post_tool_call", a);
    }
    for a in ["failed", "interrupted", "platform", "session_id"] {
        passes("on_session_end", a);
    }
    passes("subagent_stop", "child_status");
    assert!(c["context"]["inject_message"].as_array().unwrap().contains(&json!("session_key")));
    assert_eq!((&c["context"]["session_cwd"], &c["session_key_helper"], &c["injection_setting"]), (&json!([]), &json!(true), &json!(true)));
    assert_eq!(c["tool_statuses"], json!(["blocked", "cancelled", "error", "ok", "timeout"]));
}

#[test]
fn a_start_on_linux_is_ticks_since_boot() {
    assert_eq!(contract("state-files.json")["linux_start_time_is_ticks_since_boot"], json!(true));
    let boot = 1_798_045_000_000.0;
    // 1962.54 s after boot, as the kernel counts it, and the table to 10 ms.
    let start = boot + 1_962_540.0;
    let same = |v: Value, boot| files::same_start(&v, start, 2000.0, boot);
    assert!(same(json!(196_254), Some(boot)));
    assert!(!same(json!(196_254), None) && !same(json!(150_000), Some(boot)));
    assert!(same(json!(start / 1000.0), None) && same(json!(start / 10.0), None), "epoch seconds, and centiseconds");
    #[cfg(target_os = "linux")]
    assert!(files::boot_ms().unwrap() > 1e12);
}
