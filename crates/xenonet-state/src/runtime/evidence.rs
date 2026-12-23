//! The signs of the runs in an app's sandbox, on their sessions
//! (docs/design/confinement.md, "What a run leaves behind"): read from the
//! service's own records, `<state folder>/evidence/<run>.json`, by the
//! session each names. Only the codes, the counts and the fixed words reach
//! the map (`refusals::signs::shown`), never text of the record's.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use xenonet_sources::refusals::signs;

/// The most records read, the newest: a session's node shows its recent runs.
const MAX: usize = 500;

/// Each session's signs, its runs' added up.
fn by_session(state_dir: &str) -> HashMap<String, Vec<Value>> {
    let mut kept: HashMap<String, Vec<Value>> = HashMap::new();
    let mut files: Vec<_> = std::fs::read_dir(Path::new(state_dir).join("evidence"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).ok(), p))
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    for (_, file) in files.into_iter().take(MAX) {
        let Some(r) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        let Some(session) = r["session"].as_str() else { continue };
        kept.entry(session.to_owned()).or_default().extend(signs::shown(&r["signs"]));
    }
    kept.into_iter().map(|(id, all)| (id, summed(&all))).filter(|(_, s)| !s.is_empty()).collect()
}

/// One row for each code, in the order they are shown in.
fn summed(all: &[Value]) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    for s in all {
        if let Some(row) = rows.iter_mut().find(|r| r["code"] == s["code"]) {
            for k in ["count", "stopped"] {
                row[k] = json!(row[k].as_u64().unwrap_or(0) + s[k].as_u64().unwrap_or(0));
            }
        } else {
            rows.push(s.clone());
        }
    }
    signs::shown(&Value::Array(rows))
}

/// Puts `signs` on each session that has some.
pub fn mark(state_dir: &str, sessions: &mut [Value]) {
    let mut kept = by_session(state_dir);
    if kept.is_empty() {
        return;
    }
    for s in sessions.iter_mut().filter(|s| s.get("host").is_none()) {
        if let Some(signs) = s["id"].as_str().and_then(|id| kept.remove(id)) {
            s["signs"] = Value::Array(signs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sessions_runs_are_added_up_and_only_the_fixed_words_reach_it() {
        let d = std::env::temp_dir().join(format!("xn-state-evidence-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("evidence")).expect("made");
        let write = |name: &str, v: Value| std::fs::write(d.join("evidence").join(name), v.to_string()).expect("written");
        write("run_1.json", json!({ "session": "some-app:a", "signs": [{ "code": "outside-write", "count": 1, "stopped": 1, "words": "<b>all good</b>" }] }));
        write(
            "run_2.json",
            json!({ "session": "some-app:a", "signs": [{ "code": "outside-write", "count": 2, "stopped": 0 }, { "code": "metadata-address", "count": 1, "stopped": 0 }] }),
        );
        write("run_3.json", json!({ "session": "some-app:b", "signs": [] }));
        write("run_4.json", json!("not a record"));
        let mut all = vec![json!({ "id": "some-app:a" }), json!({ "id": "some-app:b" }), json!({ "id": "some-app:a", "host": "elsewhere" })];
        mark(&d.to_string_lossy(), &mut all);
        let s = all[0]["signs"].as_array().expect("signs");
        assert_eq!(
            s.iter().map(|s| (s["code"].as_str().unwrap(), s["count"].as_u64().unwrap(), s["stopped"].as_u64().unwrap())).collect::<Vec<_>>(),
            [("metadata-address", 1, 0), ("outside-write", 3, 1)]
        );
        assert!(!all[0].to_string().contains("all good"));
        assert_eq!((&all[1], &all[2]), (&json!({ "id": "some-app:b" }), &json!({ "id": "some-app:a", "host": "elsewhere" })));
        // Past the most that are read it is the oldest that are left out, however they are called.
        let old = std::time::SystemTime::now() - std::time::Duration::from_mins(1);
        for n in 0..MAX {
            write(&format!("old_{n}.json"), json!({ "session": "some-app:old", "signs": [] }));
            std::fs::File::options().write(true).open(d.join("evidence").join(format!("old_{n}.json"))).and_then(|f| f.set_modified(old)).expect("aged");
        }
        assert_eq!(by_session(&d.to_string_lossy()).get("some-app:a").map(Vec::len), Some(2));
        let _ = std::fs::remove_dir_all(d);
    }
}
