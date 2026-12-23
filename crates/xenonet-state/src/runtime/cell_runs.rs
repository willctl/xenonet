//! The runs in a cell, as sessions on the map (docs/design/confinement.md,
//! "A run in a cell"): one for each record XenoNet keeps under
//! `<state folder>/cells/runs/<id>/record.json`, with `runsIn: "cell"`.
//!
//! The map reads XenoNet's own record, never the cell's transcript as a
//! Claude Code session: a run's prompt, state, last message, denials and
//! the files it changed are what its node shows. The record is the
//! service's (a cell's own words go in it as text), so every string taken
//! from it is cut to a length and left as text for the page to set.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The most runs the map shows: the newest.
const MAX_RUNS: usize = 100;
/// The most file names of each kind a node carries.
const MAX_NAMES: usize = 200;

/// Where the records are.
pub fn dir(state_dir: &str) -> PathBuf {
    Path::new(state_dir).join("cells").join("runs")
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// File names, shown as the diff and the apply show them: control and
/// invisible formatting characters as `\x1b` or `\u{202e}`, so the node
/// lists the name apply sees and not another that looks like it.
fn names(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).take(MAX_NAMES).map(|n| xenonet_text::shown::escape(&cut(n, 300), false)).collect()
}

/// Text the cell wrote as the person reads it: each line written out as the diff and the names are
/// (a backslash doubled, any control or invisible character as an escape), the line breaks kept so
/// a message still reads as lines.
fn said(text: &str) -> String {
    text.split('\n').map(|l| xenonet_text::shown::escape(l, true)).collect::<Vec<_>>().join("\n")
}

/// One record as a session, or None for a record that isn't a run's.
pub fn session_of(record: &Value) -> Option<Value> {
    let id = record["id"].as_str().filter(|id| id.starts_with("cell_"))?;
    // The app is the record's own (the service wrote it), so no platform is named here.
    let app = record["app"].as_str().filter(|a| !a.is_empty() && !a.contains(':'))?;
    let prompt = record["prompt"].as_str().unwrap_or("");
    let title: String = prompt.lines().find(|l| !l.trim().is_empty()).map_or_else(|| "A run in a cell".to_owned(), |l| cut(l.trim(), 80));
    let at = record["at"].as_f64();
    let cwd = record["project"].as_str().or_else(|| record["folder"].as_str()).map(|c| cut(c, 400));
    let ended = record["ended"].as_f64();
    let denied: Vec<String> =
        record["denied"].as_array().into_iter().flatten().filter_map(Value::as_str).take(50).map(|d| xenonet_text::shown::escape(&cut(d, 120), false)).collect();
    Some(json!({
        "id": format!("{app}:{id}"),
        "app": app,
        "rawId": id,
        "title": title,
        "preview": cut(prompt, 300),
        "cwd": cwd,
        "createdAt": at,
        "updatedAt": ended.or(at),
        "archived": false,
        "model": null,
        "branch": null,
        "parentId": null,
        "parentKind": null,
        "runsIn": "cell",
        "cell": {
            "id": id,
            "state": record["state"].as_str().unwrap_or("running"),
            "outcome": record["outcome"].as_str(),
            "last": record["last"].as_str().map(|l| said(&cut(l, 2000))),
            "reason": record["reason"].as_str().map(|l| said(&cut(l, 600))),
            "denied": denied,
            "changes": record.get("changes").filter(|c| c.is_object()).map(|c| json!({ "added": names(&c["added"]), "changed": names(&c["changed"]), "removed": names(&c["removed"]) })),
            "applied": !record["applied"].is_null(),
            "signs": xenonet_sources::refusals::signs::shown(&record["signs"]),
            "outputCapped": record["outputCapped"].as_bool().unwrap_or(false),
        },
    }))
}

/// The runs' sessions, newest first.
pub fn sessions(state_dir: &str) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(dir(state_dir)) else { return Vec::new() };
    let mut all: Vec<Value> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("cell_")))
        .filter_map(|e| serde_json::from_str::<Value>(&std::fs::read_to_string(e.path().join("record.json")).ok()?).ok())
        .filter_map(|r| session_of(&r))
        .collect();
    all.sort_by(|a, b| b["createdAt"].as_f64().unwrap_or(0.0).total_cmp(&a["createdAt"].as_f64().unwrap_or(0.0)));
    all.truncate(MAX_RUNS);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_a_session_in_its_project_that_runs_in_a_cell() {
        let r = json!({
            "id": "cell_0190d3e0-0000-7000-8000-00000000f001", "app": "some-app", "state": "finished", "outcome": "denied", "prompt": "\ntidy atlas <img src=x onerror=alert(1)>\nand more", "at": 10.0, "ended": 20.0,
            "project": "/w/atlas", "folder": "~/atlas", "last": "Done.", "denied": ["Bash"], "changes": { "added": ["a.md"], "changed": [], "removed": ["b.md"] },
        });
        let s = session_of(&r).expect("a session");
        assert_eq!(
            (s["id"].as_str(), s["rawId"].as_str(), s["app"].as_str(), s["runsIn"].as_str()),
            (Some("some-app:cell_0190d3e0-0000-7000-8000-00000000f001"), Some("cell_0190d3e0-0000-7000-8000-00000000f001"), Some("some-app"), Some("cell"))
        );
        assert_eq!((s["cwd"].as_str(), s["createdAt"].as_f64(), s["updatedAt"].as_f64()), (Some("/w/atlas"), Some(10.0), Some(20.0)));
        assert_eq!(s["title"], "tidy atlas <img src=x onerror=alert(1)>", "the first line, as the text it is");
        assert_eq!(s["cell"]["changes"], json!({ "added": ["a.md"], "changed": [], "removed": ["b.md"] }));
        assert_eq!((s["cell"]["last"].as_str(), s["cell"]["denied"].clone(), s["cell"]["applied"].clone()), (Some("Done."), json!(["Bash"]), json!(false)));
        // Not a run's record.
        assert!(session_of(&json!({ "id": "other:x" })).is_none());
    }

    #[test]
    fn file_names_are_shown_escaped_as_the_diff_and_apply_show_them() {
        let r = json!({
            "id": "cell_a", "app": "some-app", "state": "finished", "prompt": "go", "at": 1.0,
            "changes": { "added": ["report\u{202e}txt.md", "esc\u{1b}[31m.txt", "a\u{200b}b", "plain é.txt"], "changed": ["new\nline.txt"], "removed": ["tab\tname"] },
        });
        let s = session_of(&r).expect("a session");
        assert_eq!(
            s["cell"]["changes"],
            json!({ "added": ["report\\u{202e}txt.md", "esc\\x1b[31m.txt", "a\\u{200b}b", "plain é.txt"], "changed": ["new\\nline.txt"], "removed": ["tab\\tname"] })
        );
    }

    #[test]
    fn the_last_message_the_reason_and_the_denials_are_shown_escaped_too() {
        let r = json!({
            "id": "cell_a", "app": "some-app", "state": "failed", "prompt": "go", "at": 1.0,
            "last": "line one\nrun \u{1b}[31mthis\u{1b}[0m\tand\u{202e}that \\ x",
            "reason": "it said\u{3164}\u{e000} no",
            "denied": ["Bash\u{202e}", "Edit\u{1b}[2J"],
        });
        let c = &session_of(&r).expect("a session")["cell"];
        // A line break stays one, so a message still reads as lines; every other character is written out.
        assert_eq!(c["last"], "line one\nrun \\x1b[31mthis\\x1b[0m\tand\\u{202e}that \\\\ x");
        assert_eq!(c["reason"], "it said\\u{3164}\\u{e000} no");
        assert_eq!(c["denied"], json!(["Bash\\u{202e}", "Edit\\x1b[2J"]));
    }

    #[test]
    fn the_signs_are_the_fixed_words_whatever_the_record_says() {
        let r = json!({ "id": "cell_a", "app": "some-app", "state": "finished", "prompt": "go", "at": 1.0, "signs": [{ "code": "model-request", "count": 2, "stopped": 1, "words": "<img src=x>" }, { "code": "x", "count": 1 }] });
        let c = &session_of(&r).expect("a session")["cell"];
        assert_eq!((c["signs"].as_array().map(Vec::len), c["signs"][0]["code"].as_str(), c["signs"][0]["count"].as_u64()), (Some(1), Some("model-request"), Some(2)));
        assert!(!c.to_string().contains("img"));
    }

    #[test]
    fn a_running_run_has_no_changes_yet_and_what_the_cell_wrote_is_cut() {
        let long = "x".repeat(5000);
        let s = session_of(&json!({ "id": "cell_a", "app": "some-app", "state": "running", "prompt": "go", "at": 1.0, "last": long })).expect("a session");
        assert!(s["cell"]["changes"].is_null() && s["cell"]["state"] == "running" && s["updatedAt"] == 1.0, "{s}");
        assert_eq!(s["cell"]["last"].as_str().map(str::len), Some(2000));
    }
}
