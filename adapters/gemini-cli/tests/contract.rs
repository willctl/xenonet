//! The reader held against what Gemini CLI itself wrote
//! (integrations/gemini-cli/contract, which its probe.mjs records from a real
//! run): a session that writes, edits, fails an edit and starts a subagent,
//! resumed with its context compressed and given its title at the next start.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use xenonet_adapter::reader::files::StdFiles;
use xenonet_adapter::reader::native::{Checked, Threw};
use xenonet_gemini_cli::reader::{edit_tools, gemini_root, read_chat, Chat, GeminiCli, SOURCE};
use xenonet_schema::drift::DriftLog;
use xenonet_schema::vendor::{self, Readers};

const SESSION: &str = include_str!("../../../integrations/gemini-cli/contract/session.jsonl");
const SUBAGENT: &str = include_str!("../../../integrations/gemini-cli/contract/subagent.jsonl");
const RECORDS: &str = include_str!("../../../integrations/gemini-cli/contract/records.json");

#[expect(clippy::unnecessary_wraps, reason = "it stands in for a schema check, so it has a check's type")]
fn same(_: &Value) -> Result<Checked, Threw> {
    Ok(Checked::Same)
}

fn chat(text: &str) -> Chat {
    read_chat(text, &mut same).expect("no check failed").expect("a chat record")
}

fn paths(c: &Chat) -> Vec<&str> {
    c.edits.iter().map(|e| e.path.as_str()).collect()
}

fn records() -> Value {
    serde_json::from_str(RECORDS).expect("records.json is JSON")
}

#[test]
fn a_real_session_keeps_the_files_it_changed_through_a_compression() {
    assert!(SESSION.contains("\"$patch\":{\"removeIds\""), "the sample was compressed");
    assert!(SESSION.contains("/work/atlas/missing.txt"), "the sample has a failed edit");
    let c = chat(SESSION);
    assert_eq!((c.kind.as_deref(), c.summary.as_deref()), (Some("main"), Some("Write the files")));
    assert_eq!(c.model.as_deref(), Some("gemini-2.5-flash"));
    assert_eq!(paths(&c), ["/work/atlas/notes.txt", "/work/atlas/notes.txt", "more.txt"]);
    assert!(c.edits.iter().all(|e| e.at.is_some()) && c.started_at < c.updated_at);
    let sub = chat(SUBAGENT);
    assert_eq!((sub.kind.as_deref(), paths(&sub)), (Some("subagent"), vec!["/work/atlas/sub.txt"]));
}

#[test]
fn a_call_that_waits_for_approval_is_no_edit() {
    // The session as it was when its first call had been written down and
    // hadn't run.
    let at = SESSION.find("\"status\":\"scheduled\"").unwrap();
    let end = at + SESSION[at..].find('\n').unwrap();
    assert_eq!(paths(&chat(&SESSION[..end])), Vec::<&str>::new());
}

#[test]
fn real_records_fit_the_vendor_schema() {
    let schemas = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let drift = Arc::new(Mutex::new(DriftLog::new(50)));
    let readers = Readers::new(schemas, drift.clone());
    for line in SESSION.lines().chain(SUBAGENT.lines()) {
        let record: Value = serde_json::from_str(line).unwrap();
        assert_eq!(readers.check(SOURCE, &record, None, None, 1.0), vendor::Checked::Same, "{line}");
    }
    assert_eq!(drift.lock().unwrap().list(), Vec::<Value>::new());
}

#[test]
fn the_edit_tools_are_the_ones_it_declares() {
    let declared = records();
    for tool in edit_tools() {
        let args = declared["editTools"][tool.as_str()].as_array().unwrap_or_else(|| panic!("Gemini CLI declares no {tool}"));
        assert!(args.iter().any(|a| a == "file_path"), "{tool} takes file_path");
    }
}

#[test]
fn the_files_are_found_where_it_writes_them() {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gemini-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (main, sub) = (chat(SESSION), chat(SUBAGENT));
    let files = &records()["files"];
    let write = |kind: &str, id: &str, text: &str| {
        // A subagent's folder is named for the session that started it.
        let name = files[kind].as_str().unwrap().replace("<project>", "atlas").replace("<minute>", "2026-01-01T00-00").replace("<first 8 of the id>", &main.id[..8]);
        let at = home.join(name.replacen("<session id>", &main.id, 1).replace("<session id>", id));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write("session", &main.id, SESSION);
    write("subagent", &sub.id, SUBAGENT);
    write("project", "", "/work/atlas");

    let root = gemini_root(home.to_str(), "/nobody");
    let mut g = GeminiCli::new();
    g.read(Some(&root), main.updated_at.unwrap(), &mut StdFiles, &mut |_, _| Ok(Checked::Same));
    std::fs::remove_dir_all(&home).unwrap();
    let run = g.runs.get(&format!("gemini-cli:{}", main.id)).expect("the session");
    assert_eq!((run.cwd.as_deref(), run.parent_id.as_deref(), run.model.as_deref()), (Some("/work/atlas"), None, Some("gemini-2.5-flash")));
    let run = g.runs.get(&format!("gemini-cli:{}", sub.id)).expect("the subagent's run");
    assert_eq!(run.parent_id, Some(format!("gemini-cli:{}", main.id)));
}
