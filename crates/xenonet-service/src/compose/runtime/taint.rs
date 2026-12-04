//! The mark a network that isn't shown everything leaves on what it reached.
//!
//! A session or an actor that a message, a wake or a handoff from such a
//! network was delivered to is marked in the store, and the mark is never
//! taken back by XenoNet: what it read may have changed what it does next,
//! and nothing here can tell. A marked one sees, messages, wakes and hands
//! off to only the confined sessions of its own project (a marked actor, of
//! the projects the guest network is shown), so what a guest said can't be
//! passed on through XenoNet's own tools to a session that reads the disk.
//! A mark that can't be read counts as a mark.

use serde_json::{json, Value};
use xenonet_net::share::Sharing;

use super::Runtime;

/// What a marked session is called to anyone but you.
pub const GUEST_WORDS: &str = "a session a guest network reached";

fn key(id: &str) -> String {
    format!("taint:{id}")
}

/// What the store says of `id`.
pub enum Taint {
    Clear,
    /// Marked, with the networks that reached it (none when the store
    /// couldn't say).
    Marked(Vec<String>),
}

/// Whether `id` is marked: itself or the session it was forked from.
pub fn state(w: &Runtime, id: &str) -> Taint {
    let root = crate::compose::runtime::starts::fork_root(w, id);
    let ids: Vec<&str> = std::iter::once(id).chain(root.as_deref()).collect();
    read_state(&ids, |s| w.store.0.db().setting(&key(s)).map_err(|e| e.message))
}

/// `state` over a reader of the marks: one that can't answer is a mark.
fn read_state(ids: &[&str], read: impl Fn(&str) -> Result<Value, String>) -> Taint {
    let mut networks: Vec<String> = Vec::new();
    let mut marked = false;
    for s in ids {
        match read(s) {
            Err(_) => return Taint::Marked(Vec::new()),
            Ok(v) if v.is_null() => {}
            Ok(v) => {
                marked = true;
                networks.extend(v["networks"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
            }
        }
    }
    if marked {
        Taint::Marked(networks)
    } else {
        Taint::Clear
    }
}

/// Marks `id` as reached by `network`, or says why it couldn't be: what
/// can't be marked isn't reached.
pub fn mark(w: &Runtime, id: &str, network: Option<&str>) -> Result<(), String> {
    mark_with(w, id, &network.map(str::to_string).into_iter().collect::<Vec<_>>())
}

/// `mark`, by several networks (what a marked sender passes on).
pub fn mark_with(w: &Runtime, id: &str, more: &[String]) -> Result<(), String> {
    let mut networks: Vec<String> = match state(w, id) {
        Taint::Marked(n) => n,
        Taint::Clear => Vec::new(),
    };
    networks.extend(more.iter().cloned());
    networks.sort();
    networks.dedup();
    let v = json!({ "networks": networks, "at": xenonet_net::node::now_ms() });
    w.store
        .0
        .db()
        .set_setting(&key(id), Some(&v))
        .map_err(|e| format!("what reached {id} from a network couldn't be marked in the store ({}), and nothing is delivered that can't be followed", e.message))
}

/// A copy of `parent` carries its marks, in the store, so a restart that
/// forgets whose copy it is leaves it marked all the same.
pub fn inherit(w: &Runtime, child: &str, parent: &str) -> Result<(), String> {
    match state(w, parent) {
        Taint::Clear => Ok(()),
        Taint::Marked(n) => mark_with(w, child, &n),
    }
}

/// Whether `id` is a session or an actor on this machine, which a mark is
/// kept for.
pub fn markable(id: &str) -> bool {
    !xenonet_engine::delivery::policy::is_you(id) && (xenonet_engine::engine::is_actor_agent(id) || xenonet_engine::engine::is_agent_id(id))
}

/// Why a marked `from` may not reach `to`, or None when it may (or `from`
/// is not marked).
pub fn refusal(w: &Runtime, from: &str, to: &str) -> Option<String> {
    let Taint::Marked(networks) = state(w, from) else { return None };
    // The person is always reachable: they are who the rule sends the rest to.
    if xenonet_engine::delivery::policy::is_you(to) {
        return None;
    }
    if replies_through(w, &networks, to) {
        return None;
    }
    if crate::compose::runtime::sandbox::is_confined(w, to) {
        let theirs = crate::compose::runtime::network::project_of_session(w, to);
        let allowed = if let Some(slug) = from.strip_prefix("actor:") {
            let _ = slug;
            theirs.as_ref().is_some_and(|p| {
                crate::compose::runtime::ground::governance(w).is_some_and(|g| networks.iter().any(|n| g.sharing(n) != Sharing::All && g.sharing(n).shows_project(p.as_str())))
            })
        } else {
            let mine = crate::compose::runtime::network::project_of_session(w, from);
            mine.is_some() && mine == theirs
        };
        if allowed {
            return None;
        }
    }
    Some(
        "what a network that isn't shown everything said reached this session, so it may only reach confined sessions in its own project: ask the person to pass on anything else"
            .into(),
    )
}

/// Whether `to` is a session on another machine that a network that marked
/// the caller reaches it through: the machine is in no other network, and
/// the session is in a project that network is shown. What the guest sent
/// and saw is already the guest's, so answering it relays nothing.
fn replies_through(w: &Runtime, networks: &[String], to: &str) -> bool {
    if networks.is_empty() || !to.starts_with("agt_") {
        return false;
    }
    let view = crate::compose::runtime::network::remote_view(w, to);
    let (Some(host), Some(project)) = (view["host"].as_str(), view["projectKey"].as_str()) else { return false };
    if view["app"].as_str() == Some("actor") || view["actor"].is_string() {
        return false;
    }
    let holding = crate::compose::runtime::network::networks_with(w, host);
    let Some(g) = crate::compose::runtime::ground::governance(w) else { return false };
    !holding.is_empty() && holding.iter().all(|n| networks.contains(n)) && holding.iter().any(|n| g.sharing(n) != Sharing::All && g.sharing(n).shows_project(project))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_that_fails_counts_as_a_mark_and_no_mark_is_clear() {
        assert!(matches!(read_state(&["claude:a"], |_| Err("disk".into())), Taint::Marked(n) if n.is_empty()));
        assert!(matches!(read_state(&["claude:a"], |_| Ok(Value::Null)), Taint::Clear));
        let marked = |s: &str| Ok(if s == "claude:root" { json!({ "networks": ["net_1"] }) } else { Value::Null });
        assert!(matches!(read_state(&["claude:a", "claude:root"], marked), Taint::Marked(n) if n == ["net_1"]), "a fork of a marked session is marked");
        assert!(matches!(read_state(&["claude:a", "claude:root"], |s| if s == "claude:root" { Err("x".into()) } else { Ok(Value::Null) }), Taint::Marked(_)));
    }
}
