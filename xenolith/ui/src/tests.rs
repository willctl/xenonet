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
