//! core/integrations/pi.js: Pi's sessions and pi-harness exports, read as
//! metadata only: their model, provider, tokens, cost, tool calls and
//! checkpoints, never what was said. Sources are only read, at most a
//! bound of each, and never changed.

use crate::compose::integrations::b64::sha256_hex;
use crate::compose::integrations::common::{clean, fail, Fail};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use xenonet_os::nodepath::NATIVE;
use xenonet_text::json::number as num;
use xenonet_text::text::to_number;

fn number(v: Option<&Value>) -> f64 {
    let n = to_number(v);
    if n.is_finite() && n >= 0.0 {
        n
    } else {
        0.0
    }
}

fn time(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::String(s)) => {
            let t = xenonet_text::time::parse_iso(s).unwrap_or(f64::NAN);
            if t.is_finite() && t >= 0.0 {
                t
            } else {
                0.0
            }
        }
        other => number(other),
    }
}

fn id_of(v: &str) -> String {
    sha256_hex(v.as_bytes())[..24].to_string()
}

fn count(v: Option<&Value>) -> usize {
    v.and_then(Value::as_array).map_or(0, Vec::len)
}

pub fn export_metadata(value: &Value) -> Result<Value, Fail> {
    let run = value.get("run").filter(|r| xenonet_text::text::truthy(Some(r)));
    let ok = run.is_some_and(|r| r.get("id").and_then(Value::as_str).is_some_and(|i| !i.is_empty()) && r.get("status").is_some_and(Value::is_string));
    let Some(run) = run.filter(|_| ok) else { return fail("Choose a pi-harness JSON run export.") };
    let finished = run.get("finishedAt").filter(|v| !v.is_null()).or_else(|| run.get("startedAt"));
    let usage = run.get("usage");
    Ok(json!({
        "id": format!("pi-export:{}", id_of(run["id"].as_str().unwrap_or(""))),
        "kind": "pi-export",
        "externalId": clean(run.get("id"), 160),
        "status": clean(run.get("status"), 40),
        "at": num(time(finished)),
        "startedAt": num(time(run.get("startedAt"))),
        "model": clean(run.get("model"), 160),
        "provider": clean(run.get("provider"), 160),
        "tokens": num(number(usage.and_then(|u| u.get("totalTokens")))),
        "cost": num(number(usage.and_then(|u| u.get("estimatedCost")))),
        "artifacts": count(value.get("artifacts")),
        "diagnostics": count(value.get("diagnostics")),
        "checkpoints": count(value.get("trace").and_then(|t| t.get("checkpoints"))),
    }))
}

// A key for a Set or Map of JS values: its JSON.
fn key(v: Option<&Value>) -> String {
    v.map_or_else(|| "undefined".into(), |v| xenonet_text::json::stringify(v, 0))
}

fn truthy_or(a: Option<&Value>, b: String) -> Value {
    match a.filter(|v| xenonet_text::text::truthy(Some(v))) {
        Some(v) => v.clone(),
        None => json!(b),
    }
}

pub fn session_metadata(content: &str, file: &str) -> Result<Value, Fail> {
    let mut skipped = 0;
    let mut entries: Vec<Value> = Vec::new();
    for line in content.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if xenonet_text::text::trim(line).is_empty() {
            continue;
        }
        match xenonet_text::json::parse(line) {
            Ok(e) if e.is_object() || e.is_array() => entries.push(e),
            Ok(_) => {}
            Err(_) => skipped += 1,
        }
    }
    let header = entries.first().cloned().unwrap_or(Value::Null);
    if header.get("type").and_then(Value::as_str) != Some("session") || !header.get("id").is_some_and(Value::is_string) {
        return fail("Not a Pi session.");
    }
    if number(header.get("version")) > 3.0 {
        return fail("This Pi session version is newer than XenoNet supports.");
    }
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        if xenonet_text::text::truthy(e.get("id")) {
            by_id.insert(key(e.get("id")), i);
        }
    }
    let mut branch: Vec<&Value> = Vec::new();
    let last = entries.last();
    if last.is_some_and(|l| l.get("parentId").is_some()) {
        let mut seen: HashSet<String> = HashSet::new();
        let mut leaf = last;
        while let Some(l) = leaf {
            if seen.contains(&key(l.get("id"))) || l.get("type").and_then(Value::as_str) == Some("session") {
                break;
            }
            seen.insert(key(l.get("id")));
            branch.insert(0, l);
            leaf = by_id.get(&key(l.get("parentId"))).map(|i| &entries[*i]);
        }
    } else {
        branch.extend(entries.iter().skip(1));
    }
    let (mut model, mut provider) = (String::new(), String::new());
    let (mut tokens, mut cost, mut tools, mut failures, mut checkpoints) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut spent = |usage: Option<&Value>| {
        tokens += number(usage.and_then(|u| u.get("totalTokens")));
        cost += number(usage.and_then(|u| u.get("cost")).and_then(|c| c.get("total")));
    };
    let mut pending: Vec<String> = Vec::new();
    for entry in &branch {
        let t = entry.get("type").and_then(Value::as_str);
        if t == Some("model_change") {
            model = clean(entry.get("modelId"), 160);
            provider = clean(entry.get("provider"), 160);
        }
        // Pi counts what a summary, a cache warming and an extension's own
        // calls used in the session's totals too, each on its own entry.
        if matches!(t, Some("compaction" | "branch_summary" | "usage")) {
            spent(entry.get("usage"));
            if t != Some("usage") {
                checkpoints += 1.0;
            }
        }
        let Some(m) = entry.get("message").filter(|m| !m.is_null()) else { continue };
        let role = m.get("role").and_then(Value::as_str);
        if role == Some("assistant") {
            model = clean(Some(&truthy_or(m.get("model"), model.clone())), 160);
            provider = clean(Some(&truthy_or(m.get("provider"), provider.clone())), 160);
            spent(m.get("usage"));
            for c in m.get("content").and_then(Value::as_array).into_iter().flatten() {
                if c.get("type").and_then(Value::as_str) == Some("toolCall") && xenonet_text::text::truthy(c.get("id")) {
                    tools += 1.0;
                    let k = key(c.get("id"));
                    if !pending.contains(&k) {
                        pending.push(k);
                    }
                }
            }
        }
        if role == Some("toolResult") {
            // A tool that asked a model itself says what that used.
            spent(m.get("usage"));
            let k = key(m.get("toolCallId"));
            pending.retain(|p| *p != k);
            if m.get("isError") == Some(&json!(true)) {
                failures += 1.0;
            }
        }
    }
    let at = branch.last().and_then(|e| e.get("timestamp")).filter(|v| !v.is_null()).or_else(|| header.get("timestamp"));
    let mut out = Map::new();
    out.insert("id".into(), json!(format!("pi-session:{}", id_of(file))));
    out.insert("kind".into(), json!("pi-session"));
    out.insert("externalId".into(), json!(clean(header.get("id"), 160)));
    out.insert("status".into(), json!(if pending.is_empty() { "recorded" } else { "awaiting-result" }));
    out.insert("at".into(), num(time(at)));
    out.insert("startedAt".into(), num(time(header.get("timestamp"))));
    out.insert("cwd".into(), json!(clean(header.get("cwd"), 1024)));
    out.insert("model".into(), json!(model));
    out.insert("provider".into(), json!(provider));
    for (k, v) in [("tokens", tokens), ("cost", cost), ("tools", tools), ("failures", failures), ("checkpoints", checkpoints)] {
        out.insert(k.into(), num(v));
    }
    out.insert("skipped".into(), json!(skipped));
    out.insert("pending".into(), json!(pending.len()));
    out.insert("note".into(), json!("Read-only recorded metadata for the latest branch. A pending result does not establish a live or stuck process."));
    Ok(Value::Object(out))
}

/// Where Pi keeps its sessions, as its environment moves it: the folder
/// PI_CODING_AGENT_SESSION_DIR names, else `sessions` in its own folder, which
/// PI_CODING_AGENT_DIR names. (A `sessionDir` in Pi's settings isn't read.)
pub fn root(home: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let named = |name: &str| {
        let dir = env(name).filter(|d| !d.trim().is_empty())?;
        let under = dir.strip_prefix('~').filter(|r| r.is_empty() || r.starts_with(['/', '\\']));
        let dir = under.map_or_else(|| dir.clone(), |rest| NATIVE.join(&[home, rest]));
        // Pi reads a relative one from the folder it starts in, which
        // XenoNet can't know.
        NATIVE.is_absolute(&dir).then_some(dir)
    };
    named("PI_CODING_AGENT_SESSION_DIR").unwrap_or_else(|| {
        let agent = named("PI_CODING_AGENT_DIR").unwrap_or_else(|| NATIVE.join(&[home, ".pi", "agent"]));
        NATIVE.join(&[&agent, "sessions"])
    })
}

/// Pi's sessions under `root`: { records, warnings }. The newest
/// `max_files` are read.
pub fn scan(root: &str, max_files: usize, max_bytes: u64) -> Value {
    // Entries looked at before the walk stops: names only, so many more than
    // are read.
    let max_visited = max_files.saturating_mul(40);
    struct Scan {
        found: Vec<(String, String)>,
        records: Vec<Value>,
        warnings: Vec<String>,
        visited: usize,
        max_visited: usize,
        max_bytes: u64,
    }
    impl Scan {
        fn warn(&mut self, w: &str) {
            if !self.warnings.iter().any(|x| x == w) {
                self.warnings.push(w.into());
            }
        }
        // Each session's file under a folder, by name.
        #[expect(clippy::case_sensitive_file_extension_comparisons, reason = "Pi writes .jsonl in lower case only")]
        fn walk(&mut self, dir: &str, depth: u32) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                if depth == 0 {
                    self.warn("Pi sessions directory is unavailable.");
                }
                return;
            };
            let mut entries: Vec<(String, std::fs::FileType)> =
                rd.filter_map(Result::ok).filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?))).collect();
            entries.sort_by(|a, b| xenonet_text::names::compare(&a.0, &b.0));
            for (name, kind) in entries {
                self.visited += 1;
                if self.visited > self.max_visited {
                    self.warn("Directory scan limit reached.");
                    return;
                }
                let file = NATIVE.join(&[dir, &name]);
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() && depth < 3 {
                    self.walk(&file, depth + 1);
                } else if kind.is_file() && name.ends_with(".jsonl") {
                    self.found.push((name, file));
                }
            }
        }
        // Opened once and read at most the bound, even if the session grows
        // during the read.
        fn read(&mut self, file: &str) {
            let Ok(mut f) = std::fs::File::open(file) else { return self.warn("A session could not be read or has an unsupported format.") };
            let Ok(st) = f.metadata() else { return self.warn("A session could not be read or has an unsupported format.") };
            if !st.is_file() || st.len() > self.max_bytes {
                return self.warn("A session exceeded the file size limit.");
            }
            let mut buf = Vec::new();
            if (&mut f).take(self.max_bytes + 1).read_to_end(&mut buf).is_err() {
                return self.warn("A session could not be read or has an unsupported format.");
            }
            if buf.len() as u64 > self.max_bytes {
                return self.warn("A session grew beyond the file size limit.");
            }
            match session_metadata(&String::from_utf8_lossy(&buf), file) {
                Ok(r) => self.records.push(r),
                Err(_) => self.warn("A session could not be read or has an unsupported format."),
            }
        }
    }
    let mut s = Scan { found: vec![], records: vec![], warnings: vec![], visited: 0, max_visited, max_bytes };
    s.walk(root, 0);
    // A session's file name begins with when it started, so the newest are
    // last by name, whichever project's folder they are in.
    let mut found = std::mem::take(&mut s.found);
    found.sort_by(|a, b| b.cmp(a));
    if found.len() > max_files {
        s.warn("Session limit reached.");
    }
    for (_, file) in found.iter().take(max_files) {
        s.read(file);
    }
    json!({ "records": s.records, "warnings": s.warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    // What a real Pi kept of one turn it then shortened
    // (integrations/pi/probe.mjs): two answers and the summary, 120 tokens
    // each.
    const SESSION: &str = include_str!("../../../../../integrations/pi/contract/session.jsonl");
    const ENTRIES: &str = include_str!("../../../../../integrations/pi/contract/entries.json");
    const CLI: &str = include_str!("../../../../../integrations/pi/contract/cli.json");

    // The lines as Pi writes them, each with its end.
    fn written(lines: &[Value]) -> String {
        lines.iter().flat_map(|l| [l.to_string(), "\n".into()]).collect()
    }

    fn read(lines: &[Value]) -> Value {
        session_metadata(&written(lines), "s.jsonl").unwrap()
    }

    fn lines() -> Vec<Value> {
        SESSION.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn a_real_session_reads_as_pi_counts_it() {
        let r = session_metadata(SESSION, "s.jsonl").unwrap();
        for (k, v) in [
            ("status", json!("recorded")),
            ("cwd", json!("/work/atlas")),
            ("provider", json!("made-up")),
            ("model", json!("made-up-1")),
            ("tokens", json!(360)),
            ("tools", json!(1)),
            ("failures", json!(0)),
            ("checkpoints", json!(1)),
            ("skipped", json!(0)),
            ("pending", json!(0)),
        ] {
            assert_eq!(r[k], v, "{k}");
        }
        assert!((r["cost"].as_f64().unwrap() - 0.00042).abs() < 1e-9, "{}", r["cost"]);
        // Stopped before the tool answered.
        let half: Vec<Value> = lines().into_iter().take(6).collect();
        assert_eq!((read(&half)["status"].clone(), read(&half)["pending"].clone()), (json!("awaiting-result"), json!(1)));
    }

    #[test]
    fn each_kind_of_entry_that_spends_is_counted() {
        let contract: Value = serde_json::from_str(ENTRIES).unwrap();
        assert_eq!(contract["version"], json!(3), "a new session version: read its format, then raise what session_metadata takes");
        let spends: Vec<&String> = contract["entries"].as_object().unwrap().iter().filter(|(_, f)| f.as_array().unwrap().contains(&json!("usage"))).map(|(k, _)| k).collect();
        assert_eq!(spends, ["branch_summary", "compaction", "usage"]);
        let before = read(&lines())["tokens"].as_f64().unwrap();
        for (i, kind) in spends.iter().enumerate() {
            let mut l = lines();
            l.push(json!({ "type": kind, "id": format!("n{i}"), "parentId": "00000009", "timestamp": "2026-01-01T00:01:00.000Z", "usage": { "totalTokens": 7, "cost": { "total": 0.5 } } }));
            assert_eq!(read(&l)["tokens"].as_f64().unwrap() - before, 7.0, "{kind}");
        }
        // A tool that asked a model itself.
        let mut l = lines();
        l.push(json!({ "type": "message", "id": "n9", "parentId": "00000009", "message": { "role": "toolResult", "toolCallId": "x", "isError": true, "usage": { "totalTokens": 7 } } }));
        assert_eq!((read(&l)["tokens"].as_f64().unwrap() - before, read(&l)["failures"].clone()), (7.0, json!(1)));
        // Another branch's isn't this one's.
        let mut l = lines();
        l.push(json!({ "type": "message", "id": "n9", "parentId": "00000005", "message": { "role": "user" } }));
        assert_eq!(read(&l)["tokens"], json!(0));
    }

    #[test]
    fn a_newer_session_format_is_refused() {
        let mut l = lines();
        l[0]["version"] = json!(4);
        assert_eq!(session_metadata(&written(&l), "s").unwrap_err().message, "This Pi session version is newer than XenoNet supports.");
        assert_eq!(session_metadata("{\"type\":\"message\"}\n", "s").unwrap_err().message, "Not a Pi session.");
    }

    #[test]
    fn the_folder_is_where_pi_keeps_it() {
        let cli: Value = serde_json::from_str(CLI).unwrap();
        assert_eq!(cli["variables"], json!(["PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR"]));
        let (home, moved) = if cfg!(windows) { ("C:\\Users\\nova", "D:\\pi") } else { ("/home/nova", "/data/pi") };
        let with = |set: &[(&str, &str)]| root(home, |k| set.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string()));
        let sessions = cli["sessions"].as_str().unwrap().split('/').fold(home.to_string(), |at, part| NATIVE.join(&[&at, part]));
        assert_eq!(with(&[]), sessions);
        assert_eq!(with(&[("PI_CODING_AGENT_DIR", moved)]), NATIVE.join(&[moved, "sessions"]));
        assert_eq!(with(&[("PI_CODING_AGENT_DIR", moved), ("PI_CODING_AGENT_SESSION_DIR", "~/kept")]), NATIVE.join(&[home, "kept"]));
        assert_eq!(with(&[("PI_CODING_AGENT_SESSION_DIR", "kept")]), sessions, "a relative folder is from wherever Pi started");
    }

    #[test]
    fn the_newest_sessions_are_read_first() {
        let dir = std::env::temp_dir().join(format!("xenonet-pi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (folder, day) in [("--a--", "2026-01-02"), ("--b--", "2026-01-03"), ("--c--", "2026-01-01")] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            let text = SESSION.replace("/work/atlas", folder);
            std::fs::write(dir.join(folder).join(format!("{day}T00-00-00-000Z_x.jsonl")), text).unwrap();
        }
        let r = scan(&dir.to_string_lossy(), 2, 1 << 20);
        let at: Vec<&str> = r["records"].as_array().unwrap().iter().map(|r| r["cwd"].as_str().unwrap()).collect();
        assert_eq!((at, r["warnings"].clone()), (vec!["--b--", "--a--"], json!(["Session limit reached."])));
        assert_eq!(scan(&dir.to_string_lossy(), 2, 10)["warnings"], json!(["Session limit reached.", "A session exceeded the file size limit."]));
        assert_eq!(scan(&dir.join("none").to_string_lossy(), 2, 10)["warnings"], json!(["Pi sessions directory is unavailable."]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The fields djun/pi-harness 2.2.1 writes (src/main/harness/export), a
    // run whose cost it doesn't know among them.
    #[test]
    fn a_pi_harness_export_reads_as_counts() {
        let run = json!({ "id": "r1", "status": "success", "startedAt": 1000, "finishedAt": 2000, "model": "m", "provider": "p", "prompt": "said",
            "usage": { "inputTokens": 1, "outputTokens": 2, "cachedTokens": 0, "totalTokens": 3, "estimatedCost": null } });
        let r = export_metadata(
            &json!({ "run": run, "trace": { "spans": [], "events": [] }, "evaluation": null, "artifacts": [{}], "diagnostics": [], "insights": [], "regression": null }),
        )
        .unwrap();
        assert_eq!(
            (r["tokens"].clone(), r["cost"].clone(), r["artifacts"].clone(), r["at"].clone(), r["status"].clone()),
            (json!(3), json!(0), json!(1), json!(2000), json!("success"))
        );
        assert!(!r.to_string().contains("said"));
        assert!(export_metadata(&json!({ "generatedAt": "x", "run": { "run": run } })).is_err(), "a debug bundle isn't a run");
    }
}
