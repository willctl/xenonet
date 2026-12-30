use crate::{mesh, views::*};
use serde_json::{Value as V, json};

#[test]
fn page_and_search_never_make_controls_from_user_text() {
    let p = json!({"title":"<button data-action='forget'>","slug":"example","type":"project","body":"<script>bad()</script>"});
    let html = detail(&p, &[], false);
    assert!(!html.contains("<script>"));
    assert!(!html.contains("<button data-action='forget'"));
    let result = json!({"terms":["bridge"],"results":[{"kind":"page","target":"example#history","snippets":["<img> bridge"],"label":"<test>"}]});
    let html = search(&result, "bridge", "all");
    assert!(html.contains("#/page/example\"") && html.contains("<mark>bridge</mark>"));
    assert!(!html.contains("<img>") && !html.contains("<test>"));
    assert!(question("Why did we switch?") && !question("bridge"));
}

#[test]
fn read_only_inbox_can_review_but_not_approve() {
    let held = json!({"changes":[{"batch":"a","index":0,"title":"Update","diff":[["+","<img>"]]}],"forget":[{"batch":"b","index":1,"text":"old text","matches":2}]});
    for owner in [true, false] {
        let h = inbox(&V::Null, &held, &V::Null, owner, &[]);
        assert!(h.contains("+ &lt;img&gt;") && h.contains("old text"));
        assert_eq!(h.contains("data-action=\"held\""), owner);
        assert_eq!(h.contains("data-action=\"forget\""), owner);
    }
}
#[test]
fn threads_show_earlier_questions_citations_and_live_controls() {
    let mut a = json!({"id":"q","question":"Next?","status":"running","thread":[{"question":"Why?","result":{"status":"done","answer":"Weekly","sources":[{"kind":"note","target":"note:xyz","title":"Record"}]}}]});
    let live = ask(&a, &[], &V::Null, "q");
    assert!(live.contains("Why?") && live.contains("#/note/xyz") && live.contains("data-action=\"cancel\""));
    a["status"] = json!("done");
    let done = ask(&a, &[], &V::Null, "q");
    assert!(done.contains("Ask a follow-up") && !done.contains("data-action=\"cancel\""));
}
#[test]
fn shader_vertex_layout_includes_crystal_and_detached_cap() {
    let vertices = mesh::stone();
    assert_eq!(vertices.len() % 30, 0);
    let mut seen = [false; 3];
    for v in vertices.as_chunks::<10>().0 {
        assert!(v.iter().all(|a| a.is_finite()));
        assert!(v[3..6].iter().map(|a| a * a).sum::<f32>() > 0.);
        seen[v[9] as usize] = true;
    }
    assert_eq!(seen, [true; 3]);
}

#[test]
fn one_page_preview_is_short_and_inert() {
    let page = json!({"title":"Plan","body":format!("# Plan\n## Decisions\n<script>test</script>\n{}", "é".repeat(600))});
    let h = preview(&page);
    assert!(h.contains("Decisions") && h.contains("&lt;script&gt;") && h.contains("…"));
    assert!(!h.contains("<script>") && !h.contains("# Plan") && h.matches('é').count() < 420);
    assert!(preview(&V::Null).is_empty());
}

#[test]
fn inbox_explains_filing_state_and_only_offers_relevant_actions() {
    let mut notes = json!({"notes":[{"id":"n","title":"Pickup","app":"Desk","status":"pending","attempts":0}]});
    let status = json!({"curator":{"running":false}});
    let h = inbox(&notes, &V::Null, &status, true, &[]);
    assert!(h.contains("Waiting to file") && h.contains("Saved by Desk") && h.contains("Open settings"));
    assert!(!h.contains("Attempts 0") && !h.contains("Retry failed") && !h.contains("Pause filing"));
    notes["notes"][0]["status"] = json!("dead");
    notes["notes"][0]["attempts"] = json!(3);
    let h = inbox(&notes, &V::Null, &status, true, &[]);
    assert!(h.contains("Retry failed") && h.contains("Attempts 3") && h.contains("Filing failed"));
    assert!(!inbox(&notes, &V::Null, &status, false, &[]).contains("Retry failed"));
}

#[test]
fn settings_explains_waiting_notes_before_diagnostics() {
    let nav = tabs("status", &V::Null);
    assert!(nav.contains("Settings") && nav.contains("Library") && nav.contains("History"));
    let st = json!({"queue":{"pending":2},"attention":[{"id":"curator-stopped","command":"restart"}]});
    let html = status(&st, &V::Null, true);
    assert!(html.contains("2 notes are waiting") && html.contains("Filing resumes"));
    assert!(html.find("2 notes").unwrap() < html.find("Diagnostics").unwrap());
}

#[test]
fn library_counts_and_owner_controls_are_distinct() {
    let library = pages(&vec![json!({"type":"project"}); 1148], "all");
    assert!(library.contains(r#"aria-pressed="true"><span>All</span> <b>1148</b>"#));
    assert!(library.contains(r#"aria-pressed="false"><span>project</span> <b>1148</b>"#));
    let header = chrome();
    assert!(header.contains("icon.svg") && !header.contains("<dialog"));
    let html = status(&json!({}), &json!({"agents":[{"account":"Example","ready":false,"trouble":"off"}]}), true);
    assert!(html.contains("Disabled") && !html.contains("unavailable off"));
    assert!(html.contains("effort-ask") && html.contains("effort-curator") && !html.contains("Pause motion"));
}

#[test]
fn page_links_can_only_open_a_local_page() {
    use crate::markdown::{page_slug, render};
    for uri in ["xenolith://page/weekend-studio", "xenolith::/page/weekend-studio", "xenolith:/page/weekend-studio", "xenolith://machine/local/pages/weekend-studio"] {
        assert_eq!(page_slug(uri), Some("weekend-studio"));
        assert!(render(&format!("[read]({uri})"), &[]).contains("href=\"#/page/weekend-studio\""));
    }
    for uri in [
        "xenolith://project/sample/pages/other",
        "xenolith://page/",
        "xenolith://page/..",
        "xenolith://page/%2e%2e",
        "xenolith://page/abc#owner=0",
        "xenolith://page/a?x",
        "xenolith://page/Abc",
        "xenolith://page/a/b",
    ] {
        assert_eq!(page_slug(uri), None);
    }
    let h = detail(&json!({"title":"Test","slug":"sample","path":"private-path"}), &[], false);
    assert!(h.contains("xenolith://page/sample") && !h.contains("private-path") && !h.contains("data-action=\"copy\""));
}

#[test]
fn sessions_escape_titles_and_worker_choices() {
    let html = reflect(&json!({"workerCalls":3,"sessions":[{"topic":"<script>","saved":["<img>"],"app":"x","reads":3,"writes":1}]}), "sessions");
    assert!(html.contains("3 subagent calls") && html.contains("&lt;script&gt;") && !html.contains("<img>"));
    assert!(workers(&json!({"projects":[]})).contains("spaces add"));
    assert!(!workers(&json!({"projects":["<input>"]})).contains("<input>"));
}

#[test]
fn pairing_displays_the_running_endpoint() {
    let mut st = json!({"mcpUrl":"http://127.0.0.1:49111/mcp"});
    assert!(pairing_address(&st, true).contains("http://127.0.0.1:49111/ui/"));
    st["httpsUrl"] = json!("https://memory.example:8443");
    assert!(pairing_address(&st, true).contains("https://memory.example:8443/ui/"));
    let command = pairing_address(&st, false);
    assert!(command.contains("xenolith remote connect https://memory.example:8443/mcp"));
    assert!(!command.contains("127.0.0.1"))
}

#[test]
fn sign_in_separates_the_command_from_the_credential() {
    let screen = sign_in("14 days", true);
    for text in ["14 days", "xenolith pair", "Copy command", "id=\"remember\"", "type=\"password\"", "<svg"] {
        assert!(screen.contains(text));
    }
    assert!(!sign_in("12 hours", false).contains("id=\"remember\""));
    assert!(!screen.contains("<strong>"));
    assert!(chrome().contains(SIGNAL));
    assert!(SIGNAL.contains("role=\"status\""));
}

#[test]
fn sessions_distinguish_named_projects_and_local_sources() {
    let row = json!({"id":"1234567890abcdef","space":"project:repo-deadbeef","app":"Codex","saved":["<draft>"],"writes":1,"last":"2026-02-01T03:04:05Z"});
    let list = reflect(&json!({"sessions":[row],"projects":{"project:repo-deadbeef":"atlas"}}), "sessions");
    assert!(list.contains("atlas") && list.contains("&lt;draft&gt;") && list.contains("#/history/sessions/1234567890abcdef"));
    assert!(!list.contains("deadbeef"));
    let detail = session_detail(&json!({"session":row,"events":[
        {"space":"machine:local","tool":"context_read","subject":"pages/atlas.md"},
        {"space":"project:atlas","tool":"context_read","subject":"pages/private.md"},
        {"space":"machine:local","tool":"context_search","subject":"<img>","hits":0,"repeated":true},
        {"space":"machine:local","tool":"context_log","note":"first-save"}
    ]}));
    assert!(detail.contains("#/page/atlas") && detail.contains("#/note/first-save") && !detail.contains("#/page/private"));
    assert!(detail.contains("No matches") && detail.contains("Repeat") && !detail.contains("<img>"));
    assert!(session_detail(&V::Null).contains("outside the available history"));
}

#[test]
fn only_confirmed_remembered_browsers_promise_restart_access() {
    let status = json!({"persistentBrowsers":true,"browserExpiresAt":"2027-01-09T19:10:00Z"});
    assert!(browser_access(&status, false, "14 days").contains("2027-01-09 19:10"));
    assert!(browser_access(&status, false, "14 days").contains("Remembered browser"));
    assert!(!browser_access(&status, true, "14 days").contains("Remembered browser"));
    assert!(!browser_access(&V::Null, false, "14 days").contains("Remembered browser"));
}
