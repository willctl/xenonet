//! What opens Codex's threads in the ChatGPT app.

use serde_json::Value;
use xenonet_adapter::open::{as_text, uuid_at, Opener};

fn action(node: &Value) -> Option<&'static str> {
    uuid_at(node, "rawId").then_some("Open in ChatGPT · Codex")
}

fn url(node: &Value) -> Option<String> {
    uuid_at(node, "rawId").then(|| format!("codex://threads/{}", as_text(node.get("rawId"))))
}

fn handoff(folder: Option<&str>, text: &str) -> String {
    let mut pairs = vec![("prompt", text)];
    if let Some(f) = folder {
        pairs.push(("path", f));
    }
    format!("codex://threads/new?{}", xenonet_text::url::form(&pairs))
}

pub fn opener() -> Opener {
    Opener { action, url, new_session: None, handoff, needs_input: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deep_links_only_for_ids_that_look_like_ids() {
        let o = opener();
        let codex = json!({ "rawId": "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b" });
        assert_eq!((o.url)(&codex).as_deref(), Some("codex://threads/0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b"));
        assert_eq!((o.url)(&json!({ "rawId": "x&calc.exe" })), None);
        assert_eq!((o.handoff)(Some("C:\\p"), "go"), "codex://threads/new?prompt=go&path=C%3A%5Cp");
    }

    #[test]
    fn a_thread_and_a_new_one_are_opened_as_codex_itself_opens_them() {
        let desktop: Value = serde_json::from_str(include_str!("../../../integrations/chatgpt-desktop/contract/desktop.json")).expect("the contract");
        let id = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b";
        assert_eq!(url(&json!({ "rawId": id })), desktop["thread"].as_str().map(|u| u.replace("{thread_id}", id)));
        for os in ["mac", "windows"] {
            let base = desktop["newThread"][os].as_str().and_then(|u| u.strip_suffix("{query}")).expect("a link");
            assert!(handoff(Some("/w/atlas"), "go").starts_with(base), "{os}");
        }
        assert!(desktop["newThread"]["parameters"].as_array().expect("parameters").contains(&json!("path")));
        // The team the registry checks the app's signature against, and the bundles its own codex is looked for in.
        let codex = xenonet_adapter::apps::app("codex").expect("the registry has codex");
        assert_eq!(codex.team.as_deref(), desktop["macos"]["teamId"].as_str());
        for bundle in desktop["macos"]["bundles"].as_array().expect("bundles") {
            // Joined as this system joins paths, which is how they are looked for.
            let inside = xenonet_os::paths::join_all(&["/Applications", bundle.as_str().expect("a name"), "Contents", "Resources", "codex"]);
            struct Only(String);
            impl xenonet_adapter::dirs::Look for Only {
                fn exists(&mut self, f: &str) -> bool {
                    f == self.0
                }
                fn readdir(&mut self, _: &str) -> Result<Vec<String>, xenonet_adapter::dirs::Unreadable> {
                    Err(xenonet_adapter::dirs::Unreadable)
                }
                fn mtime(&mut self, _: &str) -> f64 {
                    0.0
                }
            }
            let found = crate::bundled::binaries(&xenonet_adapter::dirs::Env::default(), "darwin", "/Users/nova", &mut Only(inside.clone()));
            assert_eq!(found, [inside]);
        }
    }
}
