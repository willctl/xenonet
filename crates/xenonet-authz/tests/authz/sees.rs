//! A network reaches only what it is shown: a frame from another machine
//! that reaches a session, a project or a handoff's target is judged on
//! whether the network it came in is shown that project, whoever sent it.

use crate::common::*;
use xenonet_authz::*;

fn atlas() -> ProjectId {
    ProjectId::new("prj_atlas").unwrap()
}
fn ledger() -> ProjectId {
    ProjectId::new("prj_ledger").unwrap()
}
fn session(s: &str) -> SessionId {
    SessionId::new(s).unwrap()
}

/// m2, a plain member of n1, which is shown only atlas. This machine has a
/// session in atlas, one in ledger and one in no project, all confined (so
/// what is tested is what is shown; `a_partly_shared_network_reaches_only_a_confined_session`
/// is about confinement).
fn world() -> World {
    let mut w = fixture().world;
    w.shared = Some(vec![atlas()]);
    w.session_projects = [(session("s-atlas"), atlas()), (session("s-ledger"), ledger())].into();
    w.confined = [session("s-atlas"), session("s-ledger"), session("s-loose")].into();
    w
}

fn from_m2(w: &World, who: &str, resource: Resource, act: Act, reaching: &[Reaching]) -> Decision {
    let principal = match who {
        "agent" => Principal::Agent { id: AgentId::new("a2").unwrap(), machine: machine("m2"), attestation: Attestation::ProcessChecked },
        _ => Principal::Machine { id: machine("m2") },
    };
    let mut r = Request::new(principal, resource, act, Door::Network, NOW, Some(network()));
    for x in reaching {
        r = r.reaching(x.clone());
    }
    decide(None, &r, w, None)
}

fn message(w: &World, who: &str, session_id: &str) -> Decision {
    from_m2(w, who, Resource::Machine(machine("m1")), Act::Message, &[Reaching::Session(session(session_id))])
}

fn refused_as_unseen(d: &Decision) {
    let reason = d.reason().expect("refused");
    assert_eq!((reason.code(), reason.text()), ("shared", NOT_SEEN));
}

#[test]
fn a_message_reaches_a_session_only_in_a_project_the_network_is_shown() {
    let w = world();
    for who in ["machine", "agent"] {
        assert!(message(&w, who, "s-atlas").is_allow(), "{who}: into atlas");
        refused_as_unseen(&message(&w, who, "s-ledger"));
    }
    // A session in no confirmed project is placed nowhere: not shown to a
    // network that is shown projects, though one shown everything sees it.
    refused_as_unseen(&message(&w, "agent", "s-loose"));
    let mut all = world();
    all.shared = None;
    assert!(message(&all, "agent", "s-loose").is_allow() && message(&all, "agent", "s-ledger").is_allow());
}

#[test]
fn a_session_that_isnt_there_is_refused_in_the_same_words_as_one_that_isnt_shown() {
    let w = world();
    let missing = message(&w, "agent", "s-nowhere");
    let hidden = message(&w, "agent", "s-ledger");
    assert_eq!(missing.reason().map(|r| (r.code(), r.text())), hidden.reason().map(|r| (r.code(), r.text())));
    assert_eq!(hidden.reason().unwrap().text(), NOT_SEEN);
}

#[test]
fn a_wake_asks_the_same_question_whatever_the_wake_setting() {
    let mut w = world();
    w.settings = Settings { start: StartSetting::You, wake: WakeSetting::Network };
    let wake = |w: &World, s: &str| from_m2(w, "agent", Resource::Session(session(s)), Act::Wake, &[]);
    assert!(wake(&w, "s-atlas").is_allow());
    refused_as_unseen(&wake(&w, "s-ledger"));
    // Consent for the session doesn't open it either.
    w.settings = Settings::default();
    w.consent = Consent { here: true, actors: true };
    refused_as_unseen(&wake(&w, "s-ledger"));
    assert!(wake(&w, "s-atlas").is_allow());
}

#[test]
fn a_claim_is_judged_on_its_project() {
    let w = world();
    let claim = |p: &ProjectId| from_m2(&w, "agent", Resource::Project(p.clone()), Act::Claim { project: p.clone() }, &[]);
    assert!(claim(&atlas()).is_allow());
    refused_as_unseen(&claim(&ledger()));
}

#[test]
fn a_handoff_reaches_only_the_projects_it_names_that_the_network_is_shown() {
    let w = world();
    let handoff = |w: &World, reaching: &[Reaching]| from_m2(w, "agent", Resource::Machine(machine("m1")), Act::Handoff, reaching);
    assert!(handoff(&w, &[Reaching::Project(atlas())]).is_allow());
    assert!(handoff(&w, &[Reaching::Project(atlas()), Reaching::Session(session("s-atlas"))]).is_allow());
    refused_as_unseen(&handoff(&w, &[Reaching::Project(ledger())]));
    refused_as_unseen(&handoff(&w, &[Reaching::Session(session("s-ledger"))]));
    // One shown project doesn't carry a hidden one along.
    refused_as_unseen(&handoff(&w, &[Reaching::Project(atlas()), Reaching::Session(session("s-ledger"))]));
    // One that names no project is for whatever takes it: only a network
    // shown everything reaches that far.
    refused_as_unseen(&handoff(&w, &[Reaching::Unplaced]));
    let mut all = world();
    all.shared = None;
    assert!(handoff(&all, &[Reaching::Unplaced]).is_allow());
    // A handoff that says what it reaches nothing of is a machine's; one
    // that says nothing at all is placed nowhere, which is what a caller
    // that forgot to look gets.
    assert!(handoff(&w, &[Reaching::Nothing]).is_allow());
    refused_as_unseen(&handoff(&w, &[]));
    assert!(handoff(&all, &[]).is_allow());
}

#[test]
fn what_a_frame_doesnt_say_it_reaches_is_placed_nowhere_for_every_act_that_carries_content() {
    let w = world();
    let n = network();
    let m1 = Resource::Machine(machine("m1"));
    let mut carries = Vec::new();
    for action in Action::ALL {
        let silent = shown(&w, &n, action, &m1, &[]).is_err();
        let said = shown(&w, &n, action, &m1, &[Reaching::Nothing]).is_ok();
        assert!(said, "{action:?}: naming that it reaches nothing is always allowed");
        if silent {
            carries.push(action);
        }
    }
    // The acts that put a session's, a project's or a folder's content into
    // a network; the rest are the network's own business (who is in it,
    // what it publishes, what is read of it).
    assert_eq!(carries, [Action::Message, Action::Wake, Action::Start, Action::Claim, Action::Handoff, Action::Intend, Action::Report]);
    // (A claim or a wake names its project or session in its resource.)
    let mut all = world();
    all.shared = None;
    for action in carries {
        assert!(shown(&all, &n, action, &m1, &[]).is_ok(), "{action:?}: a network shown everything reaches the unplaced");
    }
}

#[test]
fn an_intent_reaches_its_project_and_only_a_network_shown_it_works_it() {
    let w = world();
    let intend = |project: ProjectId| {
        let act = Act::Intend {
            goal: [7; 32],
            project,
            app: AppId::new("claude").unwrap(),
            delegation: DelegationId::new("dlg_nova").unwrap(),
            until: NOW + HOUR,
            network: network(),
            nonce: [1; 16],
            arbiter: machine("m2"),
        };
        let resource = Resource::Intent { machine: machine("m1"), id: None };
        let person = as_person(&w, &weak_device(), &resource, &act);
        decide(None, &Request::new(person, resource, act, Door::Network, NOW, Some(network())), &w, None)
    };
    refused_as_unseen(&intend(ledger()));
    // Atlas is shown: the same act goes on to be judged on the rest.
    assert_ne!(intend(atlas()).reason().map(Reason::code), Some("shared"));
}

#[test]
fn a_network_shown_nothing_reaches_nothing() {
    let mut w = world();
    w.shared = Some(Vec::new());
    refused_as_unseen(&message(&w, "agent", "s-atlas"));
    refused_as_unseen(&from_m2(&w, "agent", Resource::Project(atlas()), Act::Claim { project: atlas() }, &[]));
}

#[test]
fn this_machines_own_door_reaches_what_the_network_isnt_shown() {
    let w = world();
    let own = Principal::Agent { id: AgentId::new("a1").unwrap(), machine: machine("m1"), attestation: Attestation::ProcessChecked };
    let local = Request::new(own, Resource::Session(session("s-ledger")), Act::Message, Door::Local, NOW, None);
    assert!(decide(None, &local, &w, None).is_allow(), "what is shown to a network limits that network, not this machine");
}

fn start_from_m2(w: &World, reaching: &[Reaching]) -> Decision {
    let app = AppId::new("claude").unwrap();
    let folder = Folder::new("/home/work/ledger").unwrap();
    let resource = Resource::Run { machine: machine("m1"), app: app.clone(), folder: folder.clone() };
    from_m2(w, "agent", resource, Act::Start { app, folder, mode: StartMode::Asks, confine: Some(Confine::Vendor { domains: vec![] }) }, reaching)
}

/// What a refused start says: words of its own, which don't claim a
/// session or an actor is missing and don't say whether the folder exists.
fn refused_as_unshown_folder(d: &Decision) {
    let reason = d.reason().expect("refused");
    assert_eq!((reason.code(), reason.text()), ("shared", NOT_SEEN_FOLDER));
}

#[test]
fn a_start_reaches_a_folder_only_in_a_project_the_network_is_shown() {
    let mut w = world();
    w.settings = Settings { start: StartSetting::Network, wake: WakeSetting::Consent };
    assert!(start_from_m2(&w, &[Reaching::Project(atlas())]).is_allow(), "into atlas");
    refused_as_unshown_folder(&start_from_m2(&w, &[Reaching::Project(ledger())]));
    // A folder in no confirmed project is placed nowhere, and a start that
    // names no place at all is judged as one in none.
    refused_as_unshown_folder(&start_from_m2(&w, &[Reaching::Unplaced]));
    refused_as_unshown_folder(&start_from_m2(&w, &[]));
    let mut all = w;
    all.shared = None;
    assert!(start_from_m2(&all, &[Reaching::Unplaced]).is_allow() && start_from_m2(&all, &[Reaching::Project(ledger())]).is_allow());
}

#[test]
fn a_refused_start_gives_the_same_words_for_a_folder_that_isnt_there() {
    // The receiver can't tell a folder that doesn't exist from a hidden one
    // and places both nowhere or in a hidden project: either way, these words.
    let mut w = world();
    w.settings = Settings { start: StartSetting::Network, wake: WakeSetting::Consent };
    assert_eq!(
        start_from_m2(&w, &[Reaching::Unplaced]).reason().map(|r| r.text().to_string()),
        start_from_m2(&w, &[Reaching::Project(ledger())]).reason().map(|r| r.text().to_string())
    );
    assert_ne!(NOT_SEEN_FOLDER, NOT_SEEN);
}

#[test]
fn an_actor_is_placed_nowhere_so_only_a_network_shown_everything_reaches_it() {
    let w = world();
    let to_actor = |w: &World| from_m2(w, "agent", Resource::Machine(machine("m1")), Act::Message, &[Reaching::Unplaced]);
    refused_as_unseen(&to_actor(&w));
    let mut all = world();
    all.shared = None;
    assert!(to_actor(&all).is_allow());
}

/// A network not shown everything reaches only a session that runs confined:
/// an unconfined one can read the whole disk, and a hostile message could
/// lead it to leak a project the network isn't shown.
#[test]
fn a_partly_shared_network_reaches_only_a_confined_session() {
    let mut w = world();
    w.settings = Settings { start: StartSetting::You, wake: WakeSetting::Network };
    // s-atlas is confined (world); s-open is in atlas too and is not.
    w.session_projects.insert(session("s-open"), atlas());
    let wake = |w: &World, s: &str| from_m2(w, "agent", Resource::Session(session(s)), Act::Wake, &[]);
    for who in ["machine", "agent"] {
        assert!(message(&w, who, "s-atlas").is_allow(), "{who}: confined, in atlas");
        refused_as_unseen(&message(&w, who, "s-open"));
    }
    assert!(wake(&w, "s-atlas").is_allow());
    refused_as_unseen(&wake(&w, "s-open"));
    // A handoff that reaches a session is held to it too. One that reaches
    // only the project names no session, so decide lets it be stored; the
    // service then serves it only to the project's confined sessions
    // (net_engine: a_handoff_from_a_partly_shared_network_is_served_only_to_confined_sessions).
    let handoff = |reaching: &[Reaching]| from_m2(&w, "agent", Resource::Machine(machine("m1")), Act::Handoff, reaching);
    assert!(handoff(&[Reaching::Project(atlas()), Reaching::Session(session("s-atlas"))]).is_allow());
    refused_as_unseen(&handoff(&[Reaching::Project(atlas()), Reaching::Session(session("s-open"))]));
    assert!(handoff(&[Reaching::Project(atlas())]).is_allow());
    // Confined doesn't widen what is shown: a confined session of a hidden
    // project is still refused.
    refused_as_unseen(&message(&w, "agent", "s-ledger"));
    // A session of no record of confinement fails closed, and its words are
    // those of a session that isn't there.
    assert_eq!(message(&w, "agent", "s-open").reason().map(Reason::text), message(&w, "agent", "s-nowhere").reason().map(Reason::text));
}

#[test]
fn a_network_shown_everything_reaches_a_session_confined_or_not() {
    let mut w = world();
    w.settings = Settings { start: StartSetting::You, wake: WakeSetting::Network };
    w.shared = None;
    w.session_projects.insert(session("s-open"), atlas());
    for s in ["s-atlas", "s-open", "s-loose"] {
        assert!(message(&w, "agent", s).is_allow(), "{s}");
        assert!(from_m2(&w, "agent", Resource::Session(session(s)), Act::Wake, &[]).is_allow(), "wake {s}");
    }
}

fn slug(s: &str) -> ActorSlug {
    ActorSlug::new(s).unwrap()
}

/// An actor sits in no project, so a partly shared network reaches it only
/// when the person shared that actor into it by name, and then reaches that
/// actor and no other.
#[test]
fn a_partly_shared_network_reaches_an_actor_shared_into_it_by_name() {
    let mut w = world();
    w.shared_actors = [slug("wren")].into();
    let to_actor = |w: &World, who: &str, name: &str| from_m2(w, who, Resource::Machine(machine("m1")), Act::Message, &[Reaching::Actor(slug(name))]);
    for who in ["machine", "agent"] {
        assert!(to_actor(&w, who, "wren").is_allow(), "{who}: shared");
        refused_as_unseen(&to_actor(&w, who, "heron"));
    }
    // Sharing the actor opens no session: a loose one is still placed nowhere.
    refused_as_unseen(&message(&w, "agent", "s-ledger"));
    refused_as_unseen(&from_m2(&w, "agent", Resource::Machine(machine("m1")), Act::Message, &[Reaching::Unplaced]));
    // Nothing shared by name: refused, and in the words for an actor that isn't there.
    w.shared_actors.clear();
    refused_as_unseen(&to_actor(&w, "agent", "wren"));
    // A network shown everything reaches every actor.
    let mut all = world();
    all.shared = None;
    assert!(to_actor(&all, "agent", "wren").is_allow() && to_actor(&all, "agent", "heron").is_allow());
    // A network this machine isn't in sees no actor.
    let mut other = world();
    other.shared_actors = [slug("wren")].into();
    other.roles.clear();
    assert!(!other.sees_actor(&network(), &slug("wren")));
}
