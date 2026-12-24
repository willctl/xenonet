//! What XenoNet reads of Claude desktop and asks of it, against what's
//! known of the app in public: its documented links, and a reported sample
//! of the record it keeps of a session (integrations/claude-desktop).

use serde_json::{json, Value};
use std::path::Path;
use xenonet_adapter::reader::{Lister, Unchecked};
use xenonet_claude_code::reader::listing::Claude;
use xenonet_claude_code::Adapter;

fn contract(name: &str) -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/claude-desktop/contract").join(name);
    xenonet_text::json::parse(&std::fs::read_to_string(file).expect("the contract")).expect("JSON")
}

#[test]
fn a_new_session_opens_by_the_documented_link() {
    let links = contract("links.json");
    let opener = Adapter::platform().opener().expect("Claude Code opens in Claude desktop");
    for url in [(opener.new_session.expect("a new session").url)("/w/atlas"), (opener.handoff)(Some("/w/atlas"), "go on")] {
        let (link, query) = url.split_once('?').expect("a query");
        assert_eq!(Some(link), links["newSession"].as_str());
        for pair in query.split('&') {
            let name = pair.split('=').next().expect("a name");
            assert!(links["parameters"].as_array().expect("names").iter().any(|p| p == name), "{name} is documented");
        }
    }
}

#[test]
fn a_session_shows_what_the_desktops_record_says() {
    let record = contract("session.json");
    let home = std::env::temp_dir().join(format!("xenonet-claude-desktop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (projects, desktop) = (home.join("projects"), home.join("Claude"));
    let id = record["cliSessionId"].as_str().expect("an id");
    let folder = projects.join("-w-atlas");
    std::fs::create_dir_all(&folder).expect("a folder");
    let line = json!({ "type": "user", "uuid": "u1", "parentUuid": null, "timestamp": "2026-10-03T12:00:00Z", "message": { "role": "user", "content": "Add refunds" } });
    std::fs::write(folder.join(format!("{id}.jsonl")), format!("{line}\n")).expect("a transcript");
    let (account, org) = ("0190d3e0-0000-7000-a000-000000000001", "0190d3e0-0000-7000-b000-000000000001");
    let kept = desktop.join("claude-code-sessions").join(account).join(org);
    std::fs::create_dir_all(&kept).expect("a folder");
    let file = kept.join(format!("{}.json", record["sessionId"].as_str().expect("an id")));
    std::fs::write(&file, record.to_string()).expect("a record");

    let claude = Claude::new(&projects.to_string_lossy(), Some(&desktop.to_string_lossy()));
    let list = claude.sessions(&Unchecked).expect("the sessions");
    let s = &list[0];
    for (ours, theirs) in [
        ("title", "title"),
        ("desktopId", "sessionId"),
        ("cwd", "originCwd"),
        ("model", "model"),
        ("effort", "effort"),
        ("permissionMode", "permissionMode"),
        ("archived", "isArchived"),
    ] {
        assert_eq!(s[ours], record[theirs], "{ours}");
    }
    assert_eq!(s["claudeAccount"], json!({ "account": account, "org": org }));

    // A rename changes the title and who gave it, and nothing else.
    claude.rename(&Unchecked, s, "Refunds").expect("renamed").desktop.expect("in the desktop").expect("written");
    let mut want = record;
    want["title"] = json!("Refunds");
    want["titleSource"] = json!("user");
    let got = xenonet_text::json::parse(&std::fs::read_to_string(&file).expect("the record")).expect("JSON");
    assert_eq!(got, want);
    std::fs::remove_dir_all(&home).expect("cleaned up");
}
