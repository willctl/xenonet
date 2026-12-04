//! What each network sees of this machine (phase 5, revision 8): a network's
//! presence carries only the sessions in confirmed checkouts of the
//! projects the person shares into that network.
//!
//! The first network a person founds or joins on a machine shares all of
//! it, as the one network did before. Every network after that starts with
//! none: the person shares projects into it from the window (phase 5's
//! commit 13). Each gets its row when it is adopted, and a network with no
//! row is shown nothing. What comes in is held to the same sharing (the
//! authz crate's `Ground::sees`). Sessions carry no network of their own, so the project a
//! session's folder is a confirmed checkout of (presence's `projectKey`,
//! a `prj_…`) is what decides.
//!
//! A machine in several networks with a peer shows that peer the union of
//! what it shares into them: it is one connection, and the peer is in each.
//! A session the peer no longer sees goes out as removed, so a delta never
//! leaves a session showing that has moved out of what is shared; a delta
//! names only sessions the peer was shown, so a session's id never reaches
//! a peer it isn't shared with.

use serde_json::{json, Value};
use std::collections::BTreeSet;

/// How a sharing names an actor: `actor:<slug>`, the actor's own id. A
/// project is `prj_…`, so the two never meet.
pub fn actor_key(slug: &str) -> String {
    format!("actor:{slug}")
}

/// What one network is shown of this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sharing {
    /// Everything: the first network.
    All,
    /// The sessions in confirmed checkouts of these projects (`prj_…`), and
    /// the actors named (`actor:<slug>`, see [`actor_key`]): an actor sits in
    /// no project, so it is shared by name.
    Projects(BTreeSet<String>),
}

impl Sharing {
    /// What a network shares until the person says otherwise: everything
    /// for the first network this machine is in, nothing for the others.
    pub fn default_for(first: bool) -> Sharing {
        if first {
            Sharing::All
        } else {
            Sharing::Projects(BTreeSet::new())
        }
    }

    /// Whether an agent of this machine's own presence is shown: a session by
    /// the project it is in, an actor (which carries its slug) by name.
    pub fn shows(&self, agent: &Value) -> bool {
        match self {
            Sharing::All => true,
            Sharing::Projects(p) => self.shows_in_project(agent) || agent.get("actor").and_then(Value::as_str).is_some_and(|slug| p.contains(&actor_key(slug))),
        }
    }

    /// Whether an agent another machine reports is shown by the project it
    /// says it is in. Its actors are the other machine's, never named by this
    /// machine's own sharing, so a slug that matches one shared here counts
    /// for nothing.
    pub fn shows_in_project(&self, agent: &Value) -> bool {
        match self {
            Sharing::All => true,
            Sharing::Projects(p) => agent.get("projectKey").and_then(Value::as_str).is_some_and(|k| k.starts_with("prj_") && p.contains(k)),
        }
    }

    /// Whether the actor `slug` is shown: named, or everything is.
    pub fn shows_actor(&self, slug: &str) -> bool {
        match self {
            Sharing::All => true,
            Sharing::Projects(p) => p.contains(&actor_key(slug)),
        }
    }

    /// Whether what's of project `project` (a `prj_…`, as a claim names
    /// it) is shown.
    pub fn shows_project(&self, project: &str) -> bool {
        match self {
            Sharing::All => true,
            Sharing::Projects(p) => project.starts_with("prj_") && p.contains(project),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Sharing::All => json!("all"),
            Sharing::Projects(p) => json!(p),
        }
    }

    pub fn parse(v: &Value) -> Option<Sharing> {
        match v {
            Value::String(s) if s == "all" => Some(Sharing::All),
            Value::Array(a) => a
                .iter()
                .map(|p| p.as_str().filter(|p| p.starts_with("prj_") || p.strip_prefix("actor:").is_some_and(xenonet_model::ids::is_actor_slug)).map(str::to_string))
                .collect::<Option<BTreeSet<_>>>()
                .map(Sharing::Projects),
            _ => None,
        }
    }
}

/// Whether any of `sharings` (the networks a peer shares with this
/// machine) shows `agent`. A network not shown everything is shown only the
/// sessions that run confined (the entry says so: `confined`, which the
/// service sets and which never leaves this machine) and the actors named,
/// so a guest can't tell an unconfined session by what its messages are
/// refused with.
pub fn shown(sharings: &[Sharing], agent: &Value) -> bool {
    let confined = agent.get("confined").and_then(Value::as_bool) == Some(true) || agent.get("actor").is_some_and(Value::is_string);
    sharings.iter().any(|s| match s {
        Sharing::All => true,
        Sharing::Projects(_) => confined && s.shows(agent),
    })
}

/// This machine's presence as a peer in `sharings` sees it, given `seen`,
/// the sessions that peer was shown so far, which this keeps up to date:
/// the agents none of the sharings shows are left out, and a delta lists
/// as removed only sessions the peer was shown, so one that moved out of
/// what is shared goes, and the id of one it never saw is never sent.
pub fn presence_for(body: &Value, sharings: &[Sharing], seen: &mut BTreeSet<String>) -> Value {
    let id = |a: &Value| a.get("id").and_then(Value::as_str).map(str::to_string);
    let full = body.get("full").and_then(Value::as_bool).unwrap_or(false);
    let agents = body.get("agents").and_then(Value::as_array).cloned().unwrap_or_default();
    let (mut visible, hidden): (Vec<Value>, Vec<Value>) = agents.into_iter().partition(|a| shown(sharings, a));
    for a in &mut visible {
        if let Some(o) = a.as_object_mut() {
            o.remove("confined");
        }
    }
    let mut out = body.clone();
    if full {
        *seen = visible.iter().filter_map(id).collect();
        out["agents"] = Value::Array(visible);
        return out;
    }
    let mut removed: Vec<Value> = Vec::new();
    for r in body.get("removed").and_then(Value::as_array).into_iter().flatten() {
        if let Some(r) = r.as_str().filter(|r| seen.remove(*r)) {
            removed.push(json!(r));
        }
    }
    for a in &hidden {
        if let Some(i) = id(a).filter(|i| seen.remove(i)) {
            removed.push(json!(i));
        }
    }
    seen.extend(visible.iter().filter_map(id));
    out["agents"] = Value::Array(visible);
    out["removed"] = Value::Array(removed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presence(full: bool) -> Value {
        json!({
            "schema": "network/presence/v1",
            "counter": 7,
            "full": full,
            "agents": [
                { "id": "claude:aaaaaaaa", "projectKey": "prj_web", "confined": true },
                { "id": "claude:bbbbbbbb", "projectKey": "prj_api", "confined": true },
                { "id": "claude:cccccccc" },
            ],
            "removed": ["claude:dddddddd"],
        })
    }

    /// `presence(full)` as a peer is sent it: the `confined` flag stays here.
    fn sent(full: bool) -> Value {
        let mut p = presence(full);
        for a in p["agents"].as_array_mut().unwrap() {
            a.as_object_mut().unwrap().remove("confined");
        }
        p
    }

    #[test]
    fn the_first_network_sees_everything_and_a_later_one_nothing_until_shared() {
        assert_eq!(Sharing::default_for(true), Sharing::All);
        assert_eq!(Sharing::default_for(false), Sharing::Projects(BTreeSet::new()));
        let mut shown = BTreeSet::from(["claude:dddddddd".to_string()]);
        assert_eq!(presence_for(&presence(false), &[Sharing::All], &mut shown), sent(false));
        let mut shown = BTreeSet::new();
        let none = presence_for(&presence(true), &[Sharing::default_for(false)], &mut shown);
        assert_eq!(none["agents"], json!([]));
        assert!(shown.is_empty());
        let delta = presence_for(&presence(false), &[Sharing::default_for(false)], &mut shown);
        assert_eq!(delta["removed"], json!([]), "a session never shown is never named, not even as removed");
    }

    #[test]
    fn a_network_sees_only_the_sessions_in_projects_shared_into_it() {
        let web = Sharing::Projects(["prj_web".to_string()].into());
        let api = Sharing::Projects(["prj_api".to_string()].into());
        // Shown everything, then shared down to prj_web: the others go as
        // removed, since the peer saw them.
        let mut shown = BTreeSet::new();
        presence_for(&presence(true), &[Sharing::All], &mut shown);
        let only_web = presence_for(&presence(false), std::slice::from_ref(&web), &mut shown);
        assert_eq!(only_web["agents"], json!([{ "id": "claude:aaaaaaaa", "projectKey": "prj_web" }]));
        assert_eq!(only_web["removed"], json!(["claude:bbbbbbbb", "claude:cccccccc"]));
        assert_eq!(shown, BTreeSet::from(["claude:aaaaaaaa".to_string()]));
        // A session in no confirmed checkout is shown only where all is.
        let mut shown = BTreeSet::new();
        let both = presence_for(&presence(true), &[web, api], &mut shown);
        assert_eq!(both["agents"].as_array().map(Vec::len), Some(2), "a peer in two networks sees the union");
    }

    #[test]
    fn sharing_reads_back() {
        for s in [Sharing::All, Sharing::Projects(BTreeSet::new()), Sharing::Projects(["prj_a".to_string(), "prj_b".to_string()].into())] {
            assert_eq!(Sharing::parse(&s.to_json()), Some(s));
        }
        assert_eq!(Sharing::parse(&json!(["web"])), None, "a project is a prj_ id");
        assert_eq!(Sharing::parse(&json!(["actor:Wren"])), None, "an actor is actor:<slug>");
        assert_eq!(Sharing::parse(&json!(["prj_a", "actor:wren"])), Some(Sharing::Projects(["prj_a".to_string(), "actor:wren".to_string()].into())));
        assert_eq!(Sharing::parse(&json!("some")), None);
        assert!(Sharing::All.shows_project("prj_x") && !Sharing::Projects(BTreeSet::new()).shows_project("prj_x"));
    }

    #[test]
    fn an_actor_is_shown_when_named_and_never_by_a_project() {
        let named = Sharing::Projects(["prj_web".to_string(), "actor:wren".to_string()].into());
        assert!(named.shows_actor("wren") && !named.shows_actor("heron"));
        assert!(Sharing::All.shows_actor("heron") && !Sharing::Projects(BTreeSet::new()).shows_actor("wren"));
        // A project key is never an actor, nor an actor a project.
        assert!(!Sharing::Projects(["prj_web".to_string()].into()).shows_actor("prj_web"));
        assert!(!named.shows_project("wren") && !named.shows_project("actor:wren"), "an actor is never a project, whatever a guest calls its project");
        // Presence: an actor's entry (it carries its slug, in no project) is
        // listed where the actor is named, and a session in no project is
        // still not.
        let wren = json!({ "id": "agt_wren", "actor": "wren" });
        let loose = json!({ "id": "claude:cccccccc" });
        assert!(named.shows(&wren) && !named.shows(&loose));
        // Another machine's actor of the same slug isn't named by this machine's sharing.
        assert!(!named.shows_in_project(&wren) && named.shows_in_project(&json!({ "projectKey": "prj_web" })));
        assert!(!Sharing::Projects(["prj_web".to_string()].into()).shows(&wren));
    }

    #[test]
    fn a_partly_shared_network_is_shown_only_confined_sessions_and_named_actors() {
        let web = Sharing::Projects(["prj_web".to_string(), "actor:wren".to_string()].into());
        let body = json!({
            "full": true,
            "agents": [
                { "id": "claude:aaaaaaaa", "projectKey": "prj_web", "confined": true },
                { "id": "claude:bbbbbbbb", "projectKey": "prj_web", "confined": false },
                { "id": "claude:cccccccc", "projectKey": "prj_web" },
                { "id": "agt_wren", "actor": "wren" },
            ],
        });
        let mut seen = BTreeSet::new();
        let out = presence_for(&body, std::slice::from_ref(&web), &mut seen);
        let ids: Vec<&str> = out["agents"].as_array().unwrap().iter().filter_map(|a| a["id"].as_str()).collect();
        assert_eq!(ids, ["claude:aaaaaaaa", "agt_wren"], "an unconfined session isn't listed, so refusing its messages tells nothing");
        assert!(out["agents"][0].get("confined").is_none(), "the flag stays on this machine");
        // Shown everything, all are, the flag still stripped.
        let all = presence_for(&body, &[Sharing::All], &mut BTreeSet::new());
        assert_eq!(all["agents"].as_array().map(Vec::len), Some(4));
        assert!(all["agents"].as_array().unwrap().iter().all(|a| a.get("confined").is_none()));
    }
}
